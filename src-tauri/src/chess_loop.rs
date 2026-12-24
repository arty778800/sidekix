//! Deterministic local Stockfish + CDP Puzzle Storm demo loop.
//!
//! Reads the live Chessground (`cg-board`) DOM over Sidekix's existing CDP session,
//! builds a FEN, queries a local `stockfish` UCI binary over stdin/stdout, and plays
//! honest click-click CDP mouse events with zero per-move LLM waiting.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};
use tauri::AppHandle;

use crate::cdp::CdpSessionHandle;

pub const ISLAND_BUDDY_ID: &str = "stockfish-storm";
const ISLAND_BUDDY_NAME: &str = "Tama";
const ISLAND_BUDDY_SKIN: &str = "tama";
const ISLAND_BUDDY_COLOR: &str = "#a9d4f5";

const STOCKFISH_MOVETIME_MS: u64 = 120;
const POLL_IDLE_MS: u64 = 55;
const CLICK_GAP_MS: u64 = 25;
const SAME_FEN_RETRY_MS: u64 = 900;
const MAX_LOOP_DURATION_SECS: u64 = 300;
const MAX_NO_BOARD_SECS: u64 = 20;

static RUN_GEN: AtomicU64 = AtomicU64::new(0);
static RUNNING: AtomicBool = AtomicBool::new(false);
static ACTIVE_CHILD_PID: LazyLock<Mutex<Option<u32>>> = LazyLock::new(|| Mutex::new(None));

/// True while a deterministic Stockfish demo loop is active.
pub fn is_running() -> bool {
    RUNNING.load(Ordering::SeqCst)
}

/// Immediately cancel any active Stockfish loop and terminate its child process.
pub fn stop_active() -> bool {
    let was = RUNNING.swap(false, Ordering::SeqCst);
    RUN_GEN.fetch_add(1, Ordering::SeqCst);
    kill_tracked_child();
    was
}

/// Cancel the active loop and update the Dynamic Island status cleanly.
pub fn stop_with_app(app: &AppHandle) -> bool {
    let was = stop_active();
    if was {
        update_island(app, "done", "Stockfish demo stopped");
    }
    was
}

#[tauri::command]
pub fn stop_chess_loop(app: AppHandle) -> bool {
    stop_with_app(&app)
}

fn track_child_pid(pid: Option<u32>) {
    if let Ok(mut g) = ACTIVE_CHILD_PID.lock() {
        *g = pid;
    }
}

fn kill_tracked_child() {
    let pid = ACTIVE_CHILD_PID.lock().ok().and_then(|mut g| g.take());
    if let Some(pid) = pid {
        #[cfg(unix)]
        {
            let _ = Command::new("kill")
                .args(["-9", &pid.to_string()])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }
}

fn update_island(app: &AppHandle, phase: &str, text: &str) {
    crate::island::buddy_set_active_with_meta(
        app,
        ISLAND_BUDDY_ID,
        Some(ISLAND_BUDDY_NAME),
        Some(ISLAND_BUDDY_SKIN),
        Some(ISLAND_BUDDY_COLOR),
        phase,
        text,
    );
}

/// Locate a local `stockfish` executable without downloading anything.
pub fn find_stockfish_binary() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(home) = std::env::var_os("HOME") {
        let h = PathBuf::from(home);
        candidates.push(h.join(".local/bin/stockfish"));
        candidates.push(h.join("bin/stockfish"));
    }
    candidates.push(PathBuf::from("/opt/homebrew/bin/stockfish"));
    candidates.push(PathBuf::from("/usr/local/bin/stockfish"));
    candidates.push(PathBuf::from("/usr/bin/stockfish"));

    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let p = dir.join("stockfish");
            if !candidates.contains(&p) {
                candidates.push(p);
            }
        }
    }

    candidates.into_iter().find(|p| p.is_file())
}

// ---- Pure board / FEN / coordinate / UCI helpers ----

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DomPiece {
    /// "white" or "black"
    pub color: String,
    /// "king", "queen", "rook", "bishop", "knight", "pawn"
    pub role: String,
    /// Visual column 0..7 left-to-right on screen
    pub col: i32,
    /// Visual row 0..7 top-to-bottom on screen
    pub row: i32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoardRect {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DomSquare {
    pub col: i32,
    pub row: i32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DomBoardSnapshot {
    pub has_board: bool,
    pub orientation_black: bool,
    pub animating: bool,
    pub rect: Option<BoardRect>,
    pub pieces: Vec<DomPiece>,
    pub last_move: Vec<DomSquare>,
    pub status_text: String,
    pub has_start_button: bool,
    pub has_end_screen: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunEndKind {
    Expired,
    Finished,
}

/// Detect whether the visible DOM shows an expired or ended Puzzle Storm run.
pub fn detect_run_end(status_text: &str, has_end_screen: bool) -> Option<RunEndKind> {
    let lower = status_text.to_ascii_lowercase();
    if lower.contains("this run has expired") || lower.contains("click to reload") {
        return Some(RunEndKind::Expired);
    }
    if has_end_screen
        || lower.contains("play again")
        || lower.contains("run ended")
        || lower.contains("storm finished")
        || lower.contains("game over")
    {
        return Some(RunEndKind::Finished);
    }
    None
}

/// Convert visual (col 0..7 left-to-right, row 0..7 top-to-bottom) to chess (file 0..7 a..h, rank 0..7 1..8).
pub fn col_row_to_file_rank(col: i32, row: i32, orientation_black: bool) -> Option<(usize, usize)> {
    if !(0..=7).contains(&col) || !(0..=7).contains(&row) {
        return None;
    }
    let file = if orientation_black { 7 - col } else { col } as usize;
    let rank = if orientation_black { row } else { 7 - row } as usize;
    Some((file, rank))
}

/// Convert chess (file 0..7 a..h, rank 0..7 1..8) to visual (col 0..7, row 0..7).
pub fn file_rank_to_col_row(file: usize, rank: usize, orientation_black: bool) -> Option<(i32, i32)> {
    if file > 7 || rank > 7 {
        return None;
    }
    let col = if orientation_black { 7 - file as i32 } else { file as i32 };
    let row = if orientation_black { rank as i32 } else { 7 - rank as i32 };
    Some((col, row))
}

/// Parse a CSS `transform: translate(Xpx, Ypx)` or `translate(X%, Y%)` into visual (col, row).
pub fn parse_transform_to_col_row(transform: &str, board_width: f64, board_height: f64) -> Option<(i32, i32)> {
    let start = transform.find('(')?;
    let end = transform[start + 1..].find(')')? + start + 1;
    let inner = &transform[start + 1..end];
    let mut parts = inner.split(',').map(str::trim);
    let raw_x = parts.next()?;
    let raw_y = parts.next()?;

    let col = if let Some(pct) = raw_x.strip_suffix('%') {
        (pct.trim().parse::<f64>().ok()? / 100.0).round() as i32
    } else {
        let px = raw_x.strip_suffix("px").unwrap_or(raw_x).trim().parse::<f64>().ok()?;
        if board_width <= 0.0 {
            return None;
        }
        (px / (board_width / 8.0)).round() as i32
    };

    let row = if let Some(pct) = raw_y.strip_suffix('%') {
        (pct.trim().parse::<f64>().ok()? / 100.0).round() as i32
    } else {
        let px = raw_y.strip_suffix("px").unwrap_or(raw_y).trim().parse::<f64>().ok()?;
        if board_height <= 0.0 {
            return None;
        }
        (px / (board_height / 8.0)).round() as i32
    };

    if (0..=7).contains(&col) && (0..=7).contains(&row) {
        Some((col, row))
    } else {
        None
    }
}

/// Parse a 2-char algebraic square like "e2" into (file 0..7, rank 0..7).
pub fn parse_square(sq: &str) -> Option<(usize, usize)> {
    let b = sq.as_bytes();
    if b.len() != 2 {
        return None;
    }
    let file = match b[0] {
        b'a'..=b'h' => (b[0] - b'a') as usize,
        _ => return None,
    };
    let rank = match b[1] {
        b'1'..=b'8' => (b[1] - b'1') as usize,
        _ => return None,
    };
    Some((file, rank))
}

/// Convert an algebraic square ("e2") to exact CSS viewport center coordinates for CDP mouse events.
pub fn square_to_viewport_xy(sq: &str, rect: &BoardRect, orientation_black: bool) -> Option<(f64, f64)> {
    if rect.width <= 0.0 || rect.height <= 0.0 {
        return None;
    }
    let (file, rank) = parse_square(sq)?;
    let (col, row) = file_rank_to_col_row(file, rank, orientation_black)?;
    let x = rect.left + (col as f64 + 0.5) * (rect.width / 8.0);
    let y = rect.top + (row as f64 + 0.5) * (rect.height / 8.0);
    Some((x, y))
}

fn piece_to_fen_char(color: &str, role: &str) -> Option<char> {
    let c = match role.to_ascii_lowercase().as_str() {
        "king" => 'k',
        "queen" => 'q',
        "rook" => 'r',
        "bishop" => 'b',
        "knight" => 'n',
        "pawn" => 'p',
        _ => return None,
    };
    match color.to_ascii_lowercase().as_str() {
        "white" => Some(c.to_ascii_uppercase()),
        "black" => Some(c),
        _ => None,
    }
}

/// Build a valid FEN from visible Chessground DOM pieces.
/// Returns `None` if either king is missing (e.g. board still mid-load).
pub fn build_fen_from_dom(
    pieces: &[DomPiece],
    orientation_black: bool,
    side_to_move_black: bool,
) -> Option<String> {
    let mut grid = [[None::<char>; 8]; 8]; // [rank 0..7 (1..8)][file 0..7 (a..h)]
    let mut has_white_king = false;
    let mut has_black_king = false;

    for p in pieces {
        let Some((file, rank)) = col_row_to_file_rank(p.col, p.row, orientation_black) else {
            continue;
        };
        let Some(ch) = piece_to_fen_char(&p.color, &p.role) else {
            continue;
        };
        if ch == 'K' {
            has_white_king = true;
        } else if ch == 'k' {
            has_black_king = true;
        }
        grid[rank][file] = Some(ch);
    }

    if !has_white_king || !has_black_king {
        return None;
    }

    let mut board_str = String::with_capacity(72);
    for rank in (0..8).rev() {
        let mut empty = 0u8;
        for file in 0..8 {
            match grid[rank][file] {
                Some(ch) => {
                    if empty > 0 {
                        board_str.push((b'0' + empty) as char);
                        empty = 0;
                    }
                    board_str.push(ch);
                }
                None => empty += 1,
            }
        }
        if empty > 0 {
            board_str.push((b'0' + empty) as char);
        }
        if rank > 0 {
            board_str.push('/');
        }
    }

    // Conservatively infer castling rights only when king & rook sit on home squares.
    let mut castling = String::new();
    if grid[0][4] == Some('K') {
        if grid[0][7] == Some('R') {
            castling.push('K');
        }
        if grid[0][0] == Some('R') {
            castling.push('Q');
        }
    }
    if grid[7][4] == Some('k') {
        if grid[7][7] == Some('r') {
            castling.push('k');
        }
        if grid[7][0] == Some('r') {
            castling.push('q');
        }
    }
    if castling.is_empty() {
        castling.push('-');
    }

    let active = if side_to_move_black { 'b' } else { 'w' };
    Some(format!("{board_str} {active} {castling} - 0 1"))
}

/// Determine whether it is currently the player's turn on Lichess Puzzle Storm.
/// - Board orientation is always the player's color.
/// - If a piece of the player's color sits on a `last-move` square (and no opponent piece sits on
///   a `last-move` square), we just moved and must wait for the opponent's reply / next puzzle.
pub fn is_players_turn(snap: &DomBoardSnapshot) -> bool {
    if !snap.has_board || snap.animating {
        return false;
    }
    let my_color = if snap.orientation_black { "black" } else { "white" };
    let opp_color = if snap.orientation_black { "white" } else { "black" };

    let mut my_on_last = false;
    let mut opp_on_last = false;
    for lm in &snap.last_move {
        for p in &snap.pieces {
            if p.col == lm.col && p.row == lm.row {
                if p.color.eq_ignore_ascii_case(my_color) {
                    my_on_last = true;
                } else if p.color.eq_ignore_ascii_case(opp_color) {
                    opp_on_last = true;
                }
            }
        }
    }

    if my_on_last && !opp_on_last {
        return false;
    }
    true
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UciMove {
    pub from: String,
    pub to: String,
    pub promotion: Option<char>,
}

/// Parse Stockfish's `bestmove <uci> [ponder ...]` output line.
/// Returns `None` for `bestmove (none)` or invalid moves.
pub fn parse_uci_bestmove(line: &str) -> Option<UciMove> {
    let mut parts = line.split_whitespace();
    if parts.next()? != "bestmove" {
        return None;
    }
    let raw = parts.next()?;
    if raw == "(none)" || raw == "0000" || raw.len() < 4 || raw.len() > 5 {
        return None;
    }
    let from = &raw[0..2];
    let to = &raw[2..4];
    parse_square(from)?;
    parse_square(to)?;
    let promotion = if raw.len() == 5 {
        let p = raw.as_bytes()[4].to_ascii_lowercase() as char;
        match p {
            'q' | 'r' | 'b' | 'n' => Some(p),
            _ => return None,
        }
    } else {
        None
    };
    Some(UciMove {
        from: from.to_string(),
        to: to.to_string(),
        promotion,
    })
}

/// Decide whether we should query Stockfish for this board FEN, avoiding duplicate moves
/// on the same position while still allowing a retry if a click did not register.
pub fn should_query_position(
    fen: &str,
    last_fen: Option<&str>,
    ms_since_last_move: u64,
) -> bool {
    match last_fen {
        None => true,
        Some(prev) if prev != fen => true,
        Some(_) => ms_since_last_move >= SAME_FEN_RETRY_MS,
    }
}

// ---- Local Stockfish UCI subprocess (RAII-killed on Drop) ----

struct StockfishEngine {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl StockfishEngine {
    fn spawn(bin: &PathBuf) -> Result<Self, String> {
        let mut child = Command::new(bin)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Could not start Stockfish at {}: {e}", bin.display()))?;
        track_child_pid(Some(child.id()));
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "Stockfish stdin unavailable.".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "Stockfish stdout unavailable.".to_string())?;
        let mut eng = Self {
            child,
            stdin,
            stdout: BufReader::new(stdout),
        };
        eng.send("uci")?;
        eng.wait_for_prefix("uciok")?;
        eng.send("setoption name Threads value 2")?;
        eng.send("setoption name Hash value 64")?;
        eng.send("isready")?;
        eng.wait_for_prefix("readyok")?;
        Ok(eng)
    }

    fn send(&mut self, cmd: &str) -> Result<(), String> {
        writeln!(self.stdin, "{cmd}").map_err(|e| format!("Stockfish write failed: {e}"))?;
        self.stdin
            .flush()
            .map_err(|e| format!("Stockfish flush failed: {e}"))
    }

    fn wait_for_prefix(&mut self, prefix: &str) -> Result<String, String> {
        let mut line = String::new();
        loop {
            line.clear();
            let n = self
                .stdout
                .read_line(&mut line)
                .map_err(|e| format!("Stockfish read failed: {e}"))?;
            if n == 0 {
                return Err("Stockfish process exited unexpectedly.".into());
            }
            let trimmed = line.trim();
            if trimmed.starts_with(prefix) {
                return Ok(trimmed.to_string());
            }
        }
    }

    fn bestmove(&mut self, fen: &str, movetime_ms: u64) -> Result<Option<UciMove>, String> {
        self.send(&format!("position fen {fen}"))?;
        self.send(&format!("go movetime {movetime_ms}"))?;
        let line = self.wait_for_prefix("bestmove")?;
        Ok(parse_uci_bestmove(&line))
    }
}

impl Drop for StockfishEngine {
    fn drop(&mut self) {
        let _ = writeln!(self.stdin, "quit");
        let _ = self.stdin.flush();
        let _ = self.child.kill();
        let _ = self.child.wait();
        track_child_pid(None);
    }
}

// ---- CDP DOM reader & honest click-click executor ----

const READ_BOARD_JS: &str = r#"(() => {
  const wrap = document.querySelector('.cg-wrap');
  const board = document.querySelector('cg-board');
  const endEl = document.querySelector('.storm--end, .storm__end, .puz-end');
  const startBtn = Array.from(document.querySelectorAll('button, a.button')).find((el) => {
    const t = (el.textContent || '').trim().toLowerCase();
    const r = el.getBoundingClientRect();
    return r.width > 10 && r.height > 10 && (t === 'start' || t === 'start storm');
  });
  const statusBits = [];
  for (const sel of ['.puz-side', '.storm--end', '.storm__end', '.storm--play__info', '.storm__msg', '.puz-msg', '.puz-clock', 'h1', 'h2']) {
    for (const el of document.querySelectorAll(sel)) {
      const txt = (el.textContent || '').trim();
      if (txt) statusBits.push(txt.slice(0, 140));
    }
  }
  const bodySnippet = (document.body && document.body.innerText ? document.body.innerText : '').slice(0, 600);
  const statusText = (statusBits.join(' | ') + ' | ' + bodySnippet).slice(0, 900);

  if (!board) {
    return {
      has_board: false,
      orientation_black: false,
      animating: false,
      rect: null,
      pieces: [],
      last_move: [],
      status_text: statusText,
      has_start_button: !!startBtn,
      has_end_screen: !!endEl
    };
  }
  const bRect = board.getBoundingClientRect();
  if (bRect.width < 40 || bRect.height < 40) {
    return {
      has_board: false,
      orientation_black: false,
      animating: false,
      rect: null,
      pieces: [],
      last_move: [],
      status_text: statusText,
      has_start_button: !!startBtn,
      has_end_screen: !!endEl
    };
  }
  const sqW = bRect.width / 8;
  const sqH = bRect.height / 8;
  const orientationBlack = !!(wrap && wrap.classList.contains('orientation-black'));
  let animating = false;
  const pieces = [];
  const roles = ['king', 'queen', 'rook', 'bishop', 'knight', 'pawn'];
  for (const el of board.querySelectorAll('piece')) {
    const cls = el.classList;
    if (cls.contains('ghost') || cls.contains('dragging')) continue;
    if (cls.contains('anim')) {
      animating = true;
    }
    const color = cls.contains('white') ? 'white' : cls.contains('black') ? 'black' : '';
    if (!color) continue;
    const role = roles.find((r) => cls.contains(r)) || '';
    if (!role) continue;
    const r = el.getBoundingClientRect();
    const col = Math.floor((r.left + r.width / 2 - bRect.left) / sqW);
    const row = Math.floor((r.top + r.height / 2 - bRect.top) / sqH);
    if (col >= 0 && col <= 7 && row >= 0 && row <= 7) {
      pieces.push({ color, role, col, row });
    }
  }
  const lastMove = [];
  for (const el of board.querySelectorAll('square.last-move')) {
    const r = el.getBoundingClientRect();
    const col = Math.floor((r.left + r.width / 2 - bRect.left) / sqW);
    const row = Math.floor((r.top + r.height / 2 - bRect.top) / sqH);
    if (col >= 0 && col <= 7 && row >= 0 && row <= 7) {
      lastMove.push({ col, row });
    }
  }
  return {
    has_board: true,
    orientation_black: orientationBlack,
    animating,
    rect: { left: bRect.left, top: bRect.top, width: bRect.width, height: bRect.height },
    pieces,
    last_move: lastMove,
    status_text: statusText,
    has_start_button: !!startBtn,
    has_end_screen: !!endEl
  };
})()"#;

async fn read_board_snapshot(handle: &CdpSessionHandle) -> Result<DomBoardSnapshot, String> {
    let res = crate::cdp::send_on_session(
        handle.port,
        &handle.session_id,
        "Runtime.evaluate",
        json!({
            "expression": READ_BOARD_JS,
            "returnByValue": true,
            "awaitPromise": false,
        }),
        Duration::from_secs(4),
    )
    .await?;
    let val = res
        .pointer("/result/value")
        .cloned()
        .ok_or_else(|| "Could not read cg-board from page.".to_string())?;
    serde_json::from_value(val).map_err(|e| format!("Invalid board snapshot: {e}"))
}

async fn cdp_click(handle: &CdpSessionHandle, x: f64, y: f64) -> Result<(), String> {
    crate::cdp::send_on_session(
        handle.port,
        &handle.session_id,
        "Input.dispatchMouseEvent",
        json!({ "type": "mouseMoved", "x": x, "y": y, "button": "none", "buttons": 0 }),
        Duration::from_secs(2),
    )
    .await?;
    crate::cdp::send_on_session(
        handle.port,
        &handle.session_id,
        "Input.dispatchMouseEvent",
        json!({ "type": "mousePressed", "x": x, "y": y, "button": "left", "buttons": 1, "clickCount": 1 }),
        Duration::from_secs(2),
    )
    .await?;
    crate::cdp::send_on_session(
        handle.port,
        &handle.session_id,
        "Input.dispatchMouseEvent",
        json!({ "type": "mouseReleased", "x": x, "y": y, "button": "left", "buttons": 0, "clickCount": 1 }),
        Duration::from_secs(2),
    )
    .await?;
    Ok(())
}

async fn click_promotion_choice(handle: &CdpSessionHandle, promo: char) -> Result<(), String> {
    let role = match promo {
        'q' => "queen",
        'r' => "rook",
        'b' => "bishop",
        'n' => "knight",
        _ => "queen",
    };
    let expr = format!(
        r#"(() => {{
  const el = document.querySelector('#promotion-choice piece.{role}, #promotion-choice square piece.{role}');
  if (!el) return null;
  const r = el.getBoundingClientRect();
  return {{ x: r.left + r.width / 2, y: r.top + r.height / 2 }};
}})()"#
    );
    let res = crate::cdp::send_on_session(
        handle.port,
        &handle.session_id,
        "Runtime.evaluate",
        json!({ "expression": expr, "returnByValue": true }),
        Duration::from_secs(2),
    )
    .await?;
    if let Some(val) = res.pointer("/result/value") {
        if let (Some(x), Some(y)) = (val.get("x").and_then(Value::as_f64), val.get("y").and_then(Value::as_f64)) {
            cdp_click(handle, x, y).await?;
        }
    }
    Ok(())
}

async fn click_start_button_if_present(handle: &CdpSessionHandle) -> Result<bool, String> {
    let expr = r#"(() => {
  const btn = Array.from(document.querySelectorAll('button, a.button')).find((el) => {
    const t = (el.textContent || '').trim().toLowerCase();
    const r = el.getBoundingClientRect();
    return r.width > 10 && r.height > 10 && (t === 'start' || t === 'start storm');
  });
  if (!btn) return null;
  const r = btn.getBoundingClientRect();
  return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
})()"#;
    let res = crate::cdp::send_on_session(
        handle.port,
        &handle.session_id,
        "Runtime.evaluate",
        json!({ "expression": expr, "returnByValue": true }),
        Duration::from_secs(2),
    )
    .await?;
    if let Some(val) = res.pointer("/result/value") {
        if let (Some(x), Some(y)) = (val.get("x").and_then(Value::as_f64), val.get("y").and_then(Value::as_f64)) {
            cdp_click(handle, x, y).await?;
            return Ok(true);
        }
    }
    Ok(false)
}

/// Start the deterministic local Stockfish + CDP Puzzle Storm loop on an already-opened CDP target.
/// Cancels any previous run cleanly before starting.
pub fn start_storm_loop(
    app: AppHandle,
    handle: CdpSessionHandle,
    _url: String,
    _goal_summary: String,
) -> Result<String, String> {
    let bin = find_stockfish_binary().ok_or_else(|| {
        "Local stockfish binary not found in ~/.local/bin, /opt/homebrew/bin, /usr/local/bin, or PATH.".to_string()
    })?;

    // Cancel any previous run cleanly first.
    stop_active();
    let my_gen = RUN_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    RUNNING.store(true, Ordering::SeqCst);

    update_island(&app, "working", "Stockfish demo · Starting…");

    tauri::async_runtime::spawn(async move {
        let engine_res = tokio::task::spawn_blocking(move || StockfishEngine::spawn(&bin)).await;
        let engine = match engine_res {
            Ok(Ok(e)) => Arc::new(Mutex::new(e)),
            Ok(Err(err)) => {
                if RUN_GEN.load(Ordering::SeqCst) == my_gen {
                    RUNNING.store(false, Ordering::SeqCst);
                    update_island(&app, "error", &format!("Stockfish error: {err}"));
                }
                return;
            }
            Err(err) => {
                if RUN_GEN.load(Ordering::SeqCst) == my_gen {
                    RUNNING.store(false, Ordering::SeqCst);
                    update_island(&app, "error", &format!("Stockfish spawn failed: {err}"));
                }
                return;
            }
        };

        let loop_started = Instant::now();
        let mut last_board_seen = Instant::now();
        let mut last_fen: Option<String> = None;
        let mut last_move_at = Instant::now();
        let mut move_count: u32 = 0;
        let mut clicked_start = false;

        update_island(&app, "working", "Stockfish demo · Waiting for board…");

        loop {
            if !RUNNING.load(Ordering::SeqCst) || RUN_GEN.load(Ordering::SeqCst) != my_gen {
                break;
            }
            if loop_started.elapsed() > Duration::from_secs(MAX_LOOP_DURATION_SECS) {
                update_island(&app, "done", &format!("Stockfish demo · Stopped after {move_count} moves"));
                break;
            }

            let snap = match read_board_snapshot(&handle).await {
                Ok(s) => s,
                Err(_) => {
                    update_island(&app, "done", &format!("Stockfish demo · Tab closed ({move_count} moves)"));
                    break;
                }
            };

            if let Some(end_kind) = detect_run_end(&snap.status_text, snap.has_end_screen) {
                let msg = match end_kind {
                    RunEndKind::Expired => "Stockfish demo · Run expired (click reload)".to_string(),
                    RunEndKind::Finished => format!("Stockfish demo · Run finished ({move_count} moves)"),
                };
                update_island(&app, "done", &msg);
                break;
            }

            if !snap.has_board {
                if snap.has_start_button && !clicked_start {
                    clicked_start = true;
                    let _ = click_start_button_if_present(&handle).await;
                }
                if last_board_seen.elapsed() > Duration::from_secs(MAX_NO_BOARD_SECS) {
                    update_island(&app, "done", "Stockfish demo · No board found");
                    break;
                }
                tokio::time::sleep(Duration::from_millis(120)).await;
                continue;
            }
            last_board_seen = Instant::now();

            if !is_players_turn(&snap) {
                tokio::time::sleep(Duration::from_millis(POLL_IDLE_MS)).await;
                continue;
            }

            let Some(rect) = snap.rect.as_ref() else {
                tokio::time::sleep(Duration::from_millis(POLL_IDLE_MS)).await;
                continue;
            };

            let Some(fen) = build_fen_from_dom(&snap.pieces, snap.orientation_black, snap.orientation_black) else {
                tokio::time::sleep(Duration::from_millis(POLL_IDLE_MS)).await;
                continue;
            };

            let ms_since_move = last_move_at.elapsed().as_millis() as u64;
            if !should_query_position(&fen, last_fen.as_deref(), ms_since_move) {
                tokio::time::sleep(Duration::from_millis(POLL_IDLE_MS)).await;
                continue;
            }

            let fen_for_sf = fen.clone();
            let eng_clone = engine.clone();
            let best = tokio::task::spawn_blocking(move || {
                let mut guard = eng_clone
                    .lock()
                    .map_err(|_| "Stockfish engine lock poisoned.".to_string())?;
                guard.bestmove(&fen_for_sf, STOCKFISH_MOVETIME_MS)
            })
            .await;

            if !RUNNING.load(Ordering::SeqCst) || RUN_GEN.load(Ordering::SeqCst) != my_gen {
                break;
            }

            let mv = match best {
                Ok(Ok(Some(m))) => m,
                Ok(Ok(None)) => {
                    // bestmove (none) — position is terminal or mid-transition; wait briefly.
                    tokio::time::sleep(Duration::from_millis(120)).await;
                    continue;
                }
                Ok(Err(err)) => {
                    update_island(&app, "error", &format!("Stockfish stopped: {err}"));
                    break;
                }
                Err(_) => break,
            };

            let (Some((x1, y1)), Some((x2, y2))) = (
                square_to_viewport_xy(&mv.from, rect, snap.orientation_black),
                square_to_viewport_xy(&mv.to, rect, snap.orientation_black),
            ) else {
                tokio::time::sleep(Duration::from_millis(POLL_IDLE_MS)).await;
                continue;
            };

            if cdp_click(&handle, x1, y1).await.is_err() {
                update_island(&app, "done", &format!("Stockfish demo · Disconnected ({move_count} moves)"));
                break;
            }
            tokio::time::sleep(Duration::from_millis(CLICK_GAP_MS)).await;
            if cdp_click(&handle, x2, y2).await.is_err() {
                update_island(&app, "done", &format!("Stockfish demo · Disconnected ({move_count} moves)"));
                break;
            }
            if let Some(promo) = mv.promotion {
                tokio::time::sleep(Duration::from_millis(65)).await;
                let _ = click_promotion_choice(&handle, promo).await;
            }

            move_count += 1;
            last_fen = Some(fen);
            last_move_at = Instant::now();
            update_island(
                &app,
                "working",
                &format!("Stockfish demo · Move {move_count} · {}→{}", mv.from, mv.to),
            );
            tokio::time::sleep(Duration::from_millis(80)).await;
        }

        // Explicitly drop engine before clearing RUNNING so Stockfish is guaranteed terminated.
        drop(engine);
        if RUN_GEN.load(Ordering::SeqCst) == my_gen {
            RUNNING.store(false, Ordering::SeqCst);
        }
    });

    Ok("Started deterministic Stockfish Puzzle Storm demo over CDP (~120 ms/move). Say 'stop' or click the Island card to halt.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn white_and_black_orientation_square_mapping_roundtrips() {
        let rect = BoardRect { left: 100.0, top: 200.0, width: 400.0, height: 400.0 };
        // White orientation: a1 = bottom-left (col 0, row 7), h8 = top-right (col 7, row 0)
        assert_eq!(col_row_to_file_rank(0, 7, false), Some((0, 0)));
        assert_eq!(col_row_to_file_rank(7, 0, false), Some((7, 7)));
        let (x_a1, y_a1) = square_to_viewport_xy("a1", &rect, false).unwrap();
        assert!((x_a1 - 125.0).abs() < 1e-6 && (y_a1 - 575.0).abs() < 1e-6);
        let (x_e2, y_e2) = square_to_viewport_xy("e2", &rect, false).unwrap();
        assert!((x_e2 - 325.0).abs() < 1e-6 && (y_e2 - 525.0).abs() < 1e-6);

        // Black orientation: a1 = top-right (col 7, row 0), h8 = bottom-left (col 0, row 7)
        assert_eq!(col_row_to_file_rank(7, 0, true), Some((0, 0)));
        assert_eq!(col_row_to_file_rank(0, 7, true), Some((7, 7)));
        let (bx_a1, by_a1) = square_to_viewport_xy("a1", &rect, true).unwrap();
        assert!((bx_a1 - 475.0).abs() < 1e-6 && (by_a1 - 225.0).abs() < 1e-6);
        let (bx_e7, by_e7) = square_to_viewport_xy("e7", &rect, true).unwrap();
        assert!((bx_e7 - 275.0).abs() < 1e-6 && (by_e7 - 525.0).abs() < 1e-6);
    }

    #[test]
    fn parse_transform_handles_px_and_percent() {
        assert_eq!(parse_transform_to_col_row("translate(200px, 300px)", 400.0, 400.0), Some((4, 6)));
        assert_eq!(parse_transform_to_col_row("translate3d(300%, 700%, 0)", 400.0, 400.0), Some((3, 7)));
        assert_eq!(parse_transform_to_col_row("translate(0px, 0px)", 400.0, 400.0), Some((0, 0)));
        assert_eq!(parse_transform_to_col_row("translate(900%, 0%)", 400.0, 400.0), None);
    }

    #[test]
    fn dom_to_fen_builds_valid_fen_and_infers_castling() {
        // White orientation: White K e1 (col 4, row 7), R h1 (col 7, row 7), P e2 (col 4, row 6)
        // Black k e8 (col 4, row 0), r a8 (col 0, row 0)
        let pieces = vec![
            DomPiece { color: "white".into(), role: "king".into(), col: 4, row: 7 },
            DomPiece { color: "white".into(), role: "rook".into(), col: 7, row: 7 },
            DomPiece { color: "white".into(), role: "pawn".into(), col: 4, row: 6 },
            DomPiece { color: "black".into(), role: "king".into(), col: 4, row: 0 },
            DomPiece { color: "black".into(), role: "rook".into(), col: 0, row: 0 },
        ];
        let fen = build_fen_from_dom(&pieces, false, false).unwrap();
        assert_eq!(fen, "r3k3/8/8/8/8/8/4P3/4K2R w Kq - 0 1");

        // Missing black king -> None
        let no_bk = vec![DomPiece { color: "white".into(), role: "king".into(), col: 4, row: 7 }];
        assert!(build_fen_from_dom(&no_bk, false, false).is_none());

        // Black orientation: same pieces mirrored
        let black_pieces = vec![
            DomPiece { color: "black".into(), role: "king".into(), col: 3, row: 7 },
            DomPiece { color: "white".into(), role: "king".into(), col: 3, row: 0 },
        ];
        let bfen = build_fen_from_dom(&black_pieces, true, true).unwrap();
        assert_eq!(bfen, "4k3/8/8/8/8/8/8/4K3 b - - 0 1");
    }

    #[test]
    fn uci_bestmove_parses_normal_promotion_and_none() {
        assert_eq!(
            parse_uci_bestmove("bestmove e2e4 ponder e7e5"),
            Some(UciMove { from: "e2".into(), to: "e4".into(), promotion: None })
        );
        assert_eq!(
            parse_uci_bestmove("bestmove e7e8q"),
            Some(UciMove { from: "e7".into(), to: "e8".into(), promotion: Some('q') })
        );
        assert_eq!(parse_uci_bestmove("bestmove (none)"), None);
        assert_eq!(parse_uci_bestmove("info depth 10 pv e2e4"), None);
    }

    #[test]
    fn move_change_dedupe_and_turn_detection() {
        let fen_a = "4k3/8/8/8/8/8/4P3/4K3 w - - 0 1";
        let fen_b = "4k3/8/8/8/4P3/8/8/4K3 w - - 0 1";
        assert!(should_query_position(fen_a, None, 0));
        assert!(!should_query_position(fen_a, Some(fen_a), 200));
        assert!(should_query_position(fen_a, Some(fen_a), 950));
        assert!(should_query_position(fen_b, Some(fen_a), 10));

        // Player (white) just moved onto (4, 4) -> wait for opponent
        let snap_wait = DomBoardSnapshot {
            has_board: true,
            orientation_black: false,
            animating: false,
            rect: None,
            pieces: vec![DomPiece { color: "white".into(), role: "pawn".into(), col: 4, row: 4 }],
            last_move: vec![DomSquare { col: 4, row: 6 }, DomSquare { col: 4, row: 4 }],
            status_text: String::new(),
            has_start_button: false,
            has_end_screen: false,
        };
        assert!(!is_players_turn(&snap_wait));

        // Opponent (black) just moved onto (4, 3) -> player's turn!
        let snap_go = DomBoardSnapshot {
            pieces: vec![DomPiece { color: "black".into(), role: "pawn".into(), col: 4, row: 3 }],
            last_move: vec![DomSquare { col: 4, row: 1 }, DomSquare { col: 4, row: 3 }],
            ..snap_wait
        };
        assert!(is_players_turn(&snap_go));
    }

    #[test]
    fn end_of_run_detection_handles_expired_and_finished() {
        assert_eq!(detect_run_end("This run has expired! CLICK TO RELOAD", false), Some(RunEndKind::Expired));
        assert_eq!(detect_run_end("Score: 24 | Play again", false), Some(RunEndKind::Finished));
        assert_eq!(detect_run_end("Move to start", true), Some(RunEndKind::Finished));
        assert_eq!(detect_run_end("Move to start | 3:00", false), None);
    }
}
