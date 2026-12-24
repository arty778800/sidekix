//! Native Rust Chrome DevTools Protocol (CDP) client for per-window melded browser control.
//!
//! Each Sidekix companion ("main", "buddy-1", "buddy-2", ...) can bind to its own Chrome window
//! via a flattened CDP session (Target.attachToTarget { flatten: true }), enabling parallel
//! web_look, web_click, web_drag, web_key_hold, web_type, and web_eval calls without
//! moving the physical OS cursor or fighting over window focus.

use crate::tools::ToolCtx;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU16, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;

// ---- Tool names & descriptions ----

pub const WEB_LOOK: &str = "web_look";
pub const WEB_CLICK: &str = "web_click";
pub const WEB_DRAG: &str = "web_drag";
pub const WEB_KEY_HOLD: &str = "web_key_hold";
pub const WEB_TYPE: &str = "web_type";
pub const WEB_EVAL: &str = "web_eval";

pub const WEB_LOOK_DESCRIPTION: &str = "Capture a fast JPEG screenshot and metadata (URL, title, CSS viewport width/height) of THIS sidekick's Web-linked Chrome window directly over Chrome DevTools Protocol, even while unfocused. Coordinates for web_click and web_drag are in the returned CSS viewport pixels (origin top-left).";

pub const WEB_CLICK_DESCRIPTION: &str = "Click inside THIS sidekick's Web-linked Chrome window at CSS viewport coordinates (x, y) using synthetic CDP mouse events. Works on both DOM and <canvas>/WebGL games simultaneously across multiple sidekicks without moving the user's real mouse.";

pub const WEB_DRAG_DESCRIPTION: &str = "Click-and-drag inside THIS sidekick's Web-linked Chrome window from (x1, y1) to (x2, y2) using smooth interpolated CDP mouse events without moving the user's real mouse.";

pub const WEB_KEY_HOLD_DESCRIPTION: &str = "Press and hold one or more keys simultaneously inside THIS sidekick's Web-linked Chrome window for duration_ms milliseconds, then release them. Supports chords (e.g. piano keys) and continuous game controls (e.g. [\"ArrowUp\", \"ArrowRight\"] or [\"w\", \"d\"]) without stealing OS focus.";

pub const WEB_TYPE_DESCRIPTION: &str = "Type text directly into the focused element of THIS sidekick's Web-linked Chrome window via CDP without stealing OS focus.";

pub const WEB_EVAL_DESCRIPTION: &str = "Evaluate a short JavaScript expression in THIS sidekick's Web-linked Chrome window via CDP Runtime.evaluate (returnByValue: true) to inspect DOM state, scores, or element coordinates.";

pub const WEB_LINKED_SKILL_NOTE: &str = "\nWeb-linked browser control (web_look, web_click, web_drag, web_key_hold, web_type, web_eval). \
When THIS sidekick is Web-linked to a Sidekix Chrome window, ALWAYS prefer web_look / web_click / web_drag / web_key_hold / web_type / web_eval \
over OS-level window_look / window_act. These CDP tools talk directly to THIS sidekick's own Chrome window in parallel without moving the user's real mouse or stealing focus from other sidekicks. \
Call web_look first to get the CSS viewport width and height, then send web_click / web_drag coordinates in those CSS pixels.";

pub fn web_look_parameters() -> Value {
    json!({
        "type": "object",
        "properties": {
            "quality": {
                "type": "integer",
                "description": "JPEG quality from 20 to 90 (default 50 for fast game loops)."
            }
        }
    })
}

pub fn web_click_parameters() -> Value {
    json!({
        "type": "object",
        "properties": {
            "x": { "type": "number", "description": "Horizontal CSS viewport pixel coordinate (origin top-left)." },
            "y": { "type": "number", "description": "Vertical CSS viewport pixel coordinate (origin top-left)." },
            "button": { "type": "string", "enum": ["left", "right", "middle"], "description": "Mouse button (default left)." },
            "double": { "type": "boolean", "description": "Send a double-click when true." }
        },
        "required": ["x", "y"]
    })
}

pub fn web_drag_parameters() -> Value {
    json!({
        "type": "object",
        "properties": {
            "x1": { "type": "number", "description": "Start X in CSS viewport pixels." },
            "y1": { "type": "number", "description": "Start Y in CSS viewport pixels." },
            "x2": { "type": "number", "description": "End X in CSS viewport pixels." },
            "y2": { "type": "number", "description": "End Y in CSS viewport pixels." },
            "steps": { "type": "integer", "description": "Interpolation steps (default 10, range 2..40)." },
            "duration_ms": { "type": "integer", "description": "Total drag duration in milliseconds (default 180, range 20..3000)." },
            "button": { "type": "string", "enum": ["left", "right"], "description": "Mouse button (default left)." }
        },
        "required": ["x1", "y1", "x2", "y2"]
    })
}

pub fn web_key_hold_parameters() -> Value {
    json!({
        "type": "object",
        "properties": {
            "keys": {
                "type": "array",
                "items": { "type": "string" },
                "description": "One or more keys to hold simultaneously (e.g. [\"ArrowUp\"], [\"w\", \"d\"], [\"c\", \"e\", \"g\"], [\"Space\"])."
            },
            "key": {
                "type": "string",
                "description": "Single key shortcut if you prefer passing one key instead of an array."
            },
            "duration_ms": {
                "type": "integer",
                "description": "How long to hold the key(s) in milliseconds (default 200, range 10..10000)."
            }
        }
    })
}

pub fn web_type_parameters() -> Value {
    json!({
        "type": "object",
        "properties": {
            "text": { "type": "string", "description": "Text to type into the page." },
            "press_enter": { "type": "boolean", "description": "Press Enter after typing when true." }
        },
        "required": ["text"]
    })
}

pub fn web_eval_parameters() -> Value {
    json!({
        "type": "object",
        "properties": {
            "expression": { "type": "string", "description": "Short JavaScript expression to evaluate in the page." }
        },
        "required": ["expression"]
    })
}

// ---- Public status & launch types ----

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct WebLinkStatus {
    pub linked: bool,
    pub owner: String,
    pub hwnd: isize,
    pub port: u16,
    pub target_id: String,
    pub title: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChromeLaunchInfo {
    pub port: u16,
    pub url: String,
    pub already_running: bool,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct OsWindowInfo {
    pub hwnd: isize,
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub scale: f64,
    pub title: String,
    pub process: String,
    pub url: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CdpTargetCandidate {
    pub target_id: String,
    pub title: String,
    pub url: String,
    /// Logical screen points (left, top, width, height) from Browser.getWindowBounds.
    pub bounds: Option<(i32, i32, i32, i32)>,
}

#[derive(Debug, Clone)]
struct OwnerBinding {
    owner: String,
    hwnd: isize,
    port: u16,
    target_id: String,
    session_id: String,
    title: String,
    url: String,
    last_viewport: Option<(u32, u32)>,
}

// ---- Global CDP state ----

static ACTIVE_PORT: AtomicU16 = AtomicU16::new(0);
static PORT_FILE: LazyLock<Mutex<Option<PathBuf>>> = LazyLock::new(|| Mutex::new(None));
static BINDINGS: LazyLock<Mutex<HashMap<String, OwnerBinding>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
/// Last target each owner was Web-linked to (handoff or meld). Survives target loss so a dropped
/// link can be re-attached; cleared only by an explicit unbind (buddy dismissed, detach, rebind).
static LAST_BOUND: LazyLock<Mutex<HashMap<String, LastBoundTarget>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
/// Owners whose Web link was removed on purpose; they never auto-reattach.
static EXPLICIT_UNBOUND: LazyLock<Mutex<std::collections::HashSet<String>>> =
    LazyLock::new(|| Mutex::new(std::collections::HashSet::new()));
/// Targets handed out by create_and_attach_target but not yet bound to an owner.
static CLAIMED_TARGETS: LazyLock<Mutex<std::collections::HashSet<String>>> =
    LazyLock::new(|| Mutex::new(std::collections::HashSet::new()));
/// True right after Sidekix started its Chrome process, until the first target is handed out.
static FRESH_CHROME_LAUNCH: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[derive(Debug, Clone)]
struct LastBoundTarget {
    port: u16,
    target_id: String,
    title: String,
    url: String,
    hwnd: isize,
    lost_reason: Option<&'static str>,
}
static CLIENTS: LazyLock<Mutex<HashMap<u16, Arc<CdpClient>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static NEXT_CMD_ID: AtomicU64 = AtomicU64::new(1);

type PendingMap = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, String>>>>>;

struct CdpClient {
    port: u16,
    tx: mpsc::UnboundedSender<String>,
    pending: PendingMap,
    alive: Arc<std::sync::atomic::AtomicBool>,
}

impl CdpClient {
    async fn connect(port: u16) -> Result<Arc<Self>, String> {
        let ws_url = fetch_browser_ws_url(port).await?;
        let (ws_stream, _) = tokio::time::timeout(
            Duration::from_secs(4),
            tokio_tungstenite::connect_async(&ws_url),
        )
        .await
        .map_err(|_| format!("Timed out connecting to Chrome DevTools on port {port}."))?
        .map_err(|err| format!("Could not connect to Chrome DevTools on port {port}: {err}"))?;

        let (mut write, mut read) = ws_stream.split();
        let (tx, mut rx) = mpsc::unbounded_channel::<String>();
        let pending: PendingMap = Arc::new(Mutex::new(HashMap::new()));
        let alive = Arc::new(std::sync::atomic::AtomicBool::new(true));

        let alive_w = alive.clone();
        let pending_w = pending.clone();
        tokio::spawn(async move {
            while let Some(msg) = rx.recv().await {
                if write.send(Message::Text(msg.into())).await.is_err() {
                    break;
                }
            }
            alive_w.store(false, Ordering::SeqCst);
            fail_all_pending(&pending_w, "Chrome DevTools connection closed.");
        });

        let alive_r = alive.clone();
        let pending_r = pending.clone();
        tokio::spawn(async move {
            while let Some(frame) = read.next().await {
                let Ok(msg) = frame else { break };
                let text = match msg {
                    Message::Text(t) => t.to_string(),
                    Message::Close(_) => break,
                    _ => continue,
                };
                let Ok(val) = serde_json::from_str::<Value>(&text) else { continue };
                if let Some(id) = val.get("id").and_then(Value::as_u64) {
                    let waiter = pending_r.lock().ok().and_then(|mut map| map.remove(&id));
                    if let Some(reply) = waiter {
                        if let Some(err) = val.get("error") {
                            let msg = err
                                .get("message")
                                .and_then(Value::as_str)
                                .unwrap_or("CDP error")
                                .to_string();
                            let _ = reply.send(Err(msg));
                        } else {
                            let result = val.get("result").cloned().unwrap_or(Value::Null);
                            let _ = reply.send(Ok(result));
                        }
                    }
                } else if let Some(method) = val.get("method").and_then(Value::as_str) {
                    handle_cdp_event(method, val.get("params"));
                }
            }
            alive_r.store(false, Ordering::SeqCst);
            fail_all_pending(&pending_r, "Chrome DevTools connection closed.");
            if let Ok(mut clients) = CLIENTS.lock() {
                clients.remove(&port);
            }
        });

        let client = Arc::new(CdpClient { port, tx, pending, alive });
        // Without discovery Chrome never emits Target.targetDestroyed / detachedFromTarget.
        let _ = client
            .send(
                "Target.setDiscoverTargets",
                json!({ "discover": true }),
                None,
                Duration::from_secs(3),
            )
            .await;
        Ok(client)
    }

    fn is_alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    async fn send(&self, method: &str, params: Value, session_id: Option<&str>, timeout: Duration) -> Result<Value, String> {
        if !self.is_alive() {
            return Err(format!("Chrome DevTools connection on port {} is closed.", self.port));
        }
        let id = NEXT_CMD_ID.fetch_add(1, Ordering::SeqCst);
        let mut req = json!({
            "id": id,
            "method": method,
            "params": params,
        });
        if let Some(sid) = session_id {
            req["sessionId"] = Value::String(sid.to_string());
        }
        let (reply_tx, reply_rx) = oneshot::channel();
        {
            let mut map = self.pending.lock().map_err(|_| "CDP pending map unavailable.".to_string())?;
            map.insert(id, reply_tx);
        }
        if self.tx.send(req.to_string()).is_err() {
            if let Ok(mut map) = self.pending.lock() {
                map.remove(&id);
            }
            return Err("Failed to send CDP command to Chrome.".into());
        }
        match tokio::time::timeout(timeout, reply_rx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => Err("Chrome DevTools closed before replying.".into()),
            Err(_) => {
                if let Ok(mut map) = self.pending.lock() {
                    map.remove(&id);
                }
                Err(format!("Timed out waiting for CDP {method}."))
            }
        }
    }
}

fn fail_all_pending(pending: &PendingMap, reason: &str) {
    if let Ok(mut map) = pending.lock() {
        for (_, tx) in map.drain() {
            let _ = tx.send(Err(reason.to_string()));
        }
    }
}

fn short_id(id: &str) -> String {
    id.chars().take(8).collect()
}

/// Append a CDP link event to island.log (owner, short target id, reason). Never logs tokens.
fn log_cdp_link(event: &str, owner: &str, target_id: &str, reason: &str) {
    let line = format!(
        "cdp link {event} owner={owner} target={} reason={reason}",
        if target_id.is_empty() { "-".to_string() } else { short_id(target_id) }
    );
    let redacted = crate::redact::redact_str(&line);
    eprintln!("sidekix {redacted}");
    #[cfg(target_os = "macos")]
    if let Some(home) = std::env::var_os("HOME") {
        let path = PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("com.sidekix.app")
            .join("island.log");
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            use std::io::Write;
            let _ = writeln!(f, "[{now}] {redacted}");
        }
    }
}

fn mark_lost(matches: impl Fn(&OwnerBinding) -> bool, reason: &'static str) {
    let mut lost: Vec<(String, String)> = Vec::new();
    if let Ok(mut map) = BINDINGS.lock() {
        map.retain(|owner, b| {
            if matches(b) {
                lost.push((owner.clone(), b.target_id.clone()));
                false
            } else {
                true
            }
        });
    }
    for (owner, tid) in lost {
        if let Ok(mut last) = LAST_BOUND.lock() {
            if let Some(l) = last.get_mut(&owner) {
                l.lost_reason = Some(reason);
            }
        }
        log_cdp_link("unbind", &owner, &tid, reason);
    }
}

fn handle_cdp_event(method: &str, params: Option<&Value>) {
    match method {
        "Target.targetDestroyed" => {
            if let Some(tid) = params.and_then(|p| p.get("targetId")).and_then(Value::as_str) {
                mark_lost(|b| b.target_id == tid, "target_destroyed");
                if let Ok(mut claimed) = CLAIMED_TARGETS.lock() {
                    claimed.remove(tid);
                }
            }
        }
        "Target.detachedFromTarget" => {
            if let Some(sid) = params.and_then(|p| p.get("sessionId")).and_then(Value::as_str) {
                mark_lost(|b| b.session_id == sid, "detached");
            }
        }
        _ => {}
    }
}

async fn get_client(port: u16) -> Result<Arc<CdpClient>, String> {
    if let Some(existing) = CLIENTS.lock().ok().and_then(|m| m.get(&port).cloned()) {
        if existing.is_alive() {
            return Ok(existing);
        }
    }
    let client = CdpClient::connect(port).await?;
    if let Ok(mut map) = CLIENTS.lock() {
        map.insert(port, client.clone());
    }
    Ok(client)
}

async fn fetch_browser_ws_url(port: u16) -> Result<String, String> {
    let url = format!("http://127.0.0.1:{port}/json/version");
    let http = reqwest::Client::builder()
        .timeout(Duration::from_millis(900))
        .build()
        .map_err(|e| format!("HTTP client error: {e}"))?;
    let resp = http
        .get(&url)
        .send()
        .await
        .map_err(|e| format!("Chrome DevTools not reachable on port {port}: {e}"))?;
    let body: Value = resp
        .json()
        .await
        .map_err(|e| format!("Invalid Chrome DevTools response on port {port}: {e}"))?;
    body.get("webSocketDebuggerUrl")
        .and_then(Value::as_str)
        .map(|s| s.to_string())
        .ok_or_else(|| format!("Chrome DevTools on port {port} did not return a WebSocket URL."))
}

// ---- Managed Sidekix Chrome launcher ----

fn port_file_for(config_dir: &Path) -> PathBuf {
    config_dir.join("sidekix-chrome-port")
}

fn chrome_profile_dir(config_dir: &Path) -> PathBuf {
    config_dir.join("sidekix-chrome")
}

fn remember_port_file(config_dir: &Path) {
    if let Ok(mut pf) = PORT_FILE.lock() {
        *pf = Some(port_file_for(config_dir));
    }
}

fn read_saved_port(config_dir: Option<&Path>) -> Option<u16> {
    let path = match config_dir {
        Some(dir) => port_file_for(dir),
        None => PORT_FILE.lock().ok()?.clone()?,
    };
    let text = std::fs::read_to_string(path).ok()?;
    text.trim().parse::<u16>().ok().filter(|&p| p > 0)
}

fn save_port(config_dir: &Path, port: u16) {
    ACTIVE_PORT.store(port, Ordering::SeqCst);
    remember_port_file(config_dir);
    let _ = std::fs::create_dir_all(config_dir);
    let _ = std::fs::write(port_file_for(config_dir), port.to_string());
}

fn chrome_binary_path() -> Result<PathBuf, String> {
    #[cfg(target_os = "macos")]
    {
        let candidates = [
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            "/Applications/Google Chrome Canary.app/Contents/MacOS/Google Chrome Canary",
            "/Applications/Chromium.app/Contents/MacOS/Chromium",
        ];
        for c in candidates {
            let p = PathBuf::from(c);
            if p.exists() {
                return Ok(p);
            }
        }
        Err("Google Chrome wasn't found in /Applications. Install Google Chrome to use Sidekix Chrome.".into())
    }
    #[cfg(windows)]
    {
        let candidates = [
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
            r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
        ];
        for c in candidates {
            let p = PathBuf::from(c);
            if p.exists() {
                return Ok(p);
            }
        }
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            let p = PathBuf::from(local).join(r"Google\Chrome\Application\chrome.exe");
            if p.exists() {
                return Ok(p);
            }
        }
        Err("Google Chrome wasn't found on this PC.".into())
    }
    #[cfg(all(not(target_os = "macos"), not(windows)))]
    {
        for name in ["google-chrome", "chromium", "chromium-browser"] {
            if let Ok(out) = Command::new("which").arg(name).output() {
                if out.status.success() {
                    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    if !s.is_empty() {
                        return Ok(PathBuf::from(s));
                    }
                }
            }
        }
        Err("Google Chrome or Chromium wasn't found in PATH.".into())
    }
}

fn pick_free_port() -> Result<u16, String> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|e| format!("Could not pick a free local port for Sidekix Chrome: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("Could not inspect local port: {e}"))?
        .port();
    Ok(port)
}

async fn probe_port(port: u16) -> bool {
    port > 0 && fetch_browser_ws_url(port).await.is_ok()
}

/// Discover a reachable CDP port: active memory port, saved Sidekix Chrome port, or default 9222.
pub async fn discover_cdp_port(config_dir: Option<&Path>) -> Option<u16> {
    let mut candidates: Vec<u16> = Vec::new();
    let active = ACTIVE_PORT.load(Ordering::SeqCst);
    if active > 0 {
        candidates.push(active);
    }
    if let Some(saved) = read_saved_port(config_dir) {
        if !candidates.contains(&saved) {
            candidates.push(saved);
        }
    }
    if !candidates.contains(&9222) {
        candidates.push(9222);
    }
    for port in candidates {
        if probe_port(port).await {
            ACTIVE_PORT.store(port, Ordering::SeqCst);
            return Some(port);
        }
    }
    None
}

fn normalize_launch_url(url: Option<&str>) -> String {
    let raw = url.unwrap_or("").trim();
    if raw.is_empty() {
        return "https://www.google.com".to_string();
    }
    if raw.starts_with("http://") || raw.starts_with("https://") || raw == "about:blank" {
        raw.to_string()
    } else {
        format!("https://{raw}")
    }
}

pub async fn launch_sidekix_chrome_in(config_dir: &Path, url: Option<&str>, new_window: bool) -> Result<ChromeLaunchInfo, String> {
    remember_port_file(config_dir);
    let target_url = normalize_launch_url(url);

    let existing_port = {
        let active = ACTIVE_PORT.load(Ordering::SeqCst);
        let saved = read_saved_port(Some(config_dir));
        let mut found = None;
        for p in [active, saved.unwrap_or(0)] {
            if p > 0 && probe_port(p).await {
                found = Some(p);
                break;
            }
        }
        found
    };

    if let Some(port) = existing_port {
        save_port(config_dir, port);
        if new_window || url.is_some_and(|u| !u.trim().is_empty()) {
            if let Ok(client) = get_client(port).await {
                let res = client
                    .send(
                        "Target.createTarget",
                        json!({
                            "url": target_url,
                            "newWindow": true,
                        }),
                        None,
                        Duration::from_secs(4),
                    )
                    .await;
                if res.is_ok() {
                    return Ok(ChromeLaunchInfo {
                        port,
                        url: target_url.clone(),
                        already_running: true,
                        message: format!("Opened a new Sidekix Chrome window ({target_url})."),
                    });
                }
            }
            if let Ok(bin) = chrome_binary_path() {
                let profile = chrome_profile_dir(config_dir);
                let _ = Command::new(bin)
                    .arg(format!("--user-data-dir={}", profile.display()))
                    .arg("--new-window")
                    .arg(&target_url)
                    .spawn();
            }
        }
        return Ok(ChromeLaunchInfo {
            port,
            url: target_url,
            already_running: true,
            message: format!("Sidekix Chrome is running on CDP port {port}."),
        });
    }

    let bin = chrome_binary_path()?;
    let port = pick_free_port()?;
    let profile = chrome_profile_dir(config_dir);
    let _ = std::fs::create_dir_all(&profile);

    FRESH_CHROME_LAUNCH.store(true, Ordering::SeqCst);
    Command::new(&bin)
        .arg(format!("--remote-debugging-port={port}"))
        .arg(format!("--user-data-dir={}", profile.display()))
        .arg("--no-first-run")
        .arg("--no-default-browser-check")
        .arg("--new-window")
        .arg(&target_url)
        .spawn()
        .map_err(|e| format!("Could not launch Sidekix Chrome: {e}"))?;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
    while tokio::time::Instant::now() < deadline {
        if probe_port(port).await {
            save_port(config_dir, port);
            return Ok(ChromeLaunchInfo {
                port,
                url: target_url.clone(),
                already_running: false,
                message: format!("Launched Sidekix Chrome on CDP port {port} ({target_url})."),
            });
        }
        tokio::time::sleep(Duration::from_millis(180)).await;
    }

    Err(format!("Sidekix Chrome started, but DevTools on port {port} did not respond in time."))
}

// ---- Window-to-CDP target matching ----

pub fn is_chrome_like_process(process: &str) -> bool {
    let p = process.to_ascii_lowercase();
    p.contains("chrome") || p.contains("chromium") || p.contains("brave") || p.contains("edge") || p.contains("arc")
}

fn clean_window_title(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    for suffix in [" - Google Chrome", " \u{2014} Google Chrome", " - Chromium", " - Brave", " - Microsoft Edge"] {
        if let Some(stripped) = s.strip_suffix(suffix) {
            s = stripped.trim().to_string();
            break;
        }
    }
    s.to_ascii_lowercase()
}

fn normalize_url(u: &str) -> String {
    u.trim().trim_end_matches('/').to_ascii_lowercase()
}

fn url_host_path(u: &str) -> Option<(String, String)> {
    let stripped = u
        .trim()
        .strip_prefix("https://")
        .or_else(|| u.trim().strip_prefix("http://"))?;
    let (host, rest) = match stripped.split_once('/') {
        Some((h, r)) => (h, r),
        None => (stripped, ""),
    };
    let path = rest.split(['?', '#']).next().unwrap_or("").trim_end_matches('/');
    Some((host.to_ascii_lowercase(), path.to_ascii_lowercase()))
}

/// Match an OS window (physical pixel rect + scale + title + optional URL) against CDP page targets.
pub fn match_target(win: &OsWindowInfo, candidates: &[CdpTargetCandidate]) -> Option<String> {
    if candidates.is_empty() {
        return None;
    }
    let scale = if win.scale > 0.1 { win.scale } else { 1.0 };
    let lx = (win.left as f64 / scale).round() as i32;
    let ly = (win.top as f64 / scale).round() as i32;
    let lw = ((win.right - win.left).max(0) as f64 / scale).round() as i32;
    let lh = ((win.bottom - win.top).max(0) as f64 / scale).round() as i32;

    let win_title = clean_window_title(&win.title);
    let win_url_norm = win.url.as_deref().map(normalize_url).filter(|u| !u.is_empty());
    let win_url_hp = win.url.as_deref().and_then(url_host_path);

    let mut best: Option<(i32, &str)> = None;

    for cand in candidates {
        let mut score: i32 = 0;

        let cand_url_norm = normalize_url(&cand.url);
        if let Some(ref wu) = win_url_norm {
            if !cand_url_norm.is_empty() {
                if *wu == cand_url_norm {
                    score += 100;
                } else if let (Some(whp), Some(chp)) = (&win_url_hp, url_host_path(&cand.url)) {
                    if whp.0 == chp.0 {
                        score += if whp.1 == chp.1 { 75 } else { 45 };
                    }
                }
            }
        }

        if let Some((cl, ct, cw, ch)) = cand.bounds {
            let max_delta = (lx - cl)
                .abs()
                .max((ly - ct).abs())
                .max((lw - cw).abs())
                .max((lh - ch).abs());
            if max_delta <= 8 {
                score += 90;
            } else if max_delta <= 24 {
                score += 65;
            } else if max_delta <= 60 {
                score += 35;
            }
        }

        let cand_title = clean_window_title(&cand.title);
        if !win_title.is_empty() && !cand_title.is_empty() {
            if win_title == cand_title {
                score += 50;
            } else if win_title.contains(&cand_title) || cand_title.contains(&win_title) {
                score += 30;
            }
        }

        if score >= 30 && best.is_none_or(|(bs, _)| score > bs) {
            best = Some((score, cand.target_id.as_str()));
        }
    }

    best.map(|(_, id)| id.to_string())
}

// ---- Per-owner bind / unbind / status ----

fn overlay_label_for(owner: &str) -> String {
    if owner == "main" {
        "meld".to_string()
    } else {
        format!("meld-{owner}")
    }
}

fn emit_web_link(app: &AppHandle, status: &WebLinkStatus) {
    let _ = app.emit_to(status.owner.as_str(), "meld-web-link", status.clone());
    let _ = app.emit_to(overlay_label_for(&status.owner).as_str(), "meld-web-link", status.clone());
}

pub fn web_link_status(owner: &str) -> WebLinkStatus {
    if let Ok(map) = BINDINGS.lock() {
        if let Some(b) = map.get(owner) {
            return WebLinkStatus {
                linked: true,
                owner: b.owner.clone(),
                hwnd: b.hwnd,
                port: b.port,
                target_id: b.target_id.clone(),
                title: b.title.clone(),
                url: b.url.clone(),
            };
        }
    }
    WebLinkStatus {
        linked: false,
        owner: owner.to_string(),
        ..Default::default()
    }
}

pub fn prompt_status_note(owner: &str) -> String {
    let st = web_link_status(owner);
    if !st.linked {
        return String::new();
    }
    format!(
        "\n[Web-linked active] This sidekick ({}) is live Web-linked via CDP to \"{}\" ({}). Use your target-bound CDP tools (web_look, web_click, web_drag, web_key_hold, web_type, web_eval — exposed via the sidekix_web MCP server as mcp__sidekix_web__web_look, mcp__sidekix_web__web_click, mcp__sidekix_web__web_drag, mcp__sidekix_web__web_key_hold, mcp__sidekix_web__web_type, mcp__sidekix_web__web_eval) to operate this browser window directly without moving the user's mouse.",
        st.owner, st.title, st.url
    )
}

fn gather_os_window_info(hwnd: isize) -> Option<OsWindowInfo> {
    let (left, top, right, bottom) = crate::winctx::frame_rect(hwnd)?;
    let (title, process) = crate::winctx::describe(hwnd);
    let url = crate::winctx::browser_url_of(hwnd);
    #[cfg(target_os = "macos")]
    let scale = crate::macos_win::main_scale();
    #[cfg(not(target_os = "macos"))]
    let scale = 1.0;
    Some(OsWindowInfo {
        hwnd,
        left,
        top,
        right,
        bottom,
        scale,
        title,
        process,
        url,
    })
}

async fn query_page_candidates(client: &CdpClient) -> Result<Vec<CdpTargetCandidate>, String> {
    let res = client
        .send("Target.getTargets", json!({}), None, Duration::from_secs(4))
        .await?;
    let infos = res
        .get("targetInfos")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let mut out = Vec::new();
    for info in infos {
        if info.get("type").and_then(Value::as_str) != Some("page") {
            continue;
        }
        let Some(target_id) = info.get("targetId").and_then(Value::as_str) else { continue };
        let url = info.get("url").and_then(Value::as_str).unwrap_or("").to_string();
        if url.starts_with("devtools://") || url.starts_with("chrome-extension://") {
            continue;
        }
        let title = info.get("title").and_then(Value::as_str).unwrap_or("").to_string();

        let bounds = match client
            .send(
                "Browser.getWindowForTarget",
                json!({ "targetId": target_id }),
                None,
                Duration::from_secs(2),
            )
            .await
        {
            Ok(win_res) => {
                if let Some(wid) = win_res.get("windowId").and_then(Value::as_i64) {
                    match client
                        .send(
                            "Browser.getWindowBounds",
                            json!({ "windowId": wid }),
                            None,
                            Duration::from_secs(2),
                        )
                        .await
                    {
                        Ok(b_res) => b_res.get("bounds").and_then(|b| {
                            Some((
                                b.get("left")?.as_i64()? as i32,
                                b.get("top")?.as_i64()? as i32,
                                b.get("width")?.as_i64()? as i32,
                                b.get("height")?.as_i64()? as i32,
                            ))
                        }),
                        Err(_) => None,
                    }
                } else {
                    None
                }
            }
            Err(_) => None,
        };

        out.push(CdpTargetCandidate {
            target_id: target_id.to_string(),
            title,
            url,
            bounds,
        });
    }
    Ok(out)
}

/// Try to automatically bind owner to the CDP target matching hwnd when melded.
pub async fn try_bind_on_meld(app: Option<&AppHandle>, owner: &str, hwnd: isize) -> Option<WebLinkStatus> {
    let config_dir = app.and_then(|a| a.path().app_config_dir().ok());
    if let Some(ref dir) = config_dir {
        remember_port_file(dir);
    }

    let win = tokio::task::spawn_blocking(move || gather_os_window_info(hwnd))
        .await
        .ok()
        .flatten()?;

    if !is_chrome_like_process(&win.process) {
        unbind_owner(app, owner).await;
        return None;
    }

    let port = discover_cdp_port(config_dir.as_deref()).await?;
    let client = get_client(port).await.ok()?;
    let candidates = query_page_candidates(&client).await.ok()?;
    let matched_id = match_target(&win, &candidates)?;
    let matched = candidates.iter().find(|c| c.target_id == matched_id)?;

    let old_session = BINDINGS
        .lock()
        .ok()
        .and_then(|m| m.get(owner).map(|b| (b.port, b.session_id.clone())));
    if let Some((old_port, old_sid)) = old_session {
        if let Ok(old_client) = get_client(old_port).await {
            let _ = old_client
                .send(
                    "Target.detachFromTarget",
                    json!({ "sessionId": old_sid }),
                    None,
                    Duration::from_secs(2),
                )
                .await;
        }
    }

    let attach_res = client
        .send(
            "Target.attachToTarget",
            json!({ "targetId": matched.target_id, "flatten": true }),
            None,
            Duration::from_secs(4),
        )
        .await
        .ok()?;
    let session_id = attach_res.get("sessionId").and_then(Value::as_str)?.to_string();

    let _ = client.send("Page.enable", json!({}), Some(&session_id), Duration::from_secs(3)).await;
    let _ = client.send("Runtime.enable", json!({}), Some(&session_id), Duration::from_secs(3)).await;
    let _ = client
        .send(
            "Emulation.setFocusEmulationEnabled",
            json!({ "enabled": true }),
            Some(&session_id),
            Duration::from_secs(3),
        )
        .await;

    let binding = OwnerBinding {
        owner: owner.to_string(),
        hwnd,
        port,
        target_id: matched.target_id.clone(),
        session_id,
        title: matched.title.clone(),
        url: matched.url.clone(),
        last_viewport: None,
    };

    remember_bound(&binding, "meld");
    if let Ok(mut map) = BINDINGS.lock() {
        map.insert(owner.to_string(), binding);
    }

    let status = web_link_status(owner);
    if let Some(a) = app {
        emit_web_link(a, &status);
    }
    Some(status)
}

fn remember_bound(binding: &OwnerBinding, reason: &str) {
    if let Ok(mut last) = LAST_BOUND.lock() {
        last.insert(
            binding.owner.clone(),
            LastBoundTarget {
                port: binding.port,
                target_id: binding.target_id.clone(),
                title: binding.title.clone(),
                url: binding.url.clone(),
                hwnd: binding.hwnd,
                lost_reason: None,
            },
        );
    }
    if let Ok(mut explicit) = EXPLICIT_UNBOUND.lock() {
        explicit.remove(&binding.owner);
    }
    if let Ok(mut claimed) = CLAIMED_TARGETS.lock() {
        claimed.remove(&binding.target_id);
    }
    log_cdp_link("bind", &binding.owner, &binding.target_id, reason);
}

fn was_explicitly_unbound(owner: &str) -> bool {
    EXPLICIT_UNBOUND.lock().map(|s| s.contains(owner)).unwrap_or(false)
}

pub async fn unbind_owner(app: Option<&AppHandle>, owner: &str) {
    let removed = BINDINGS.lock().ok().and_then(|mut m| m.remove(owner));
    let had_last = LAST_BOUND.lock().ok().and_then(|mut m| m.remove(owner));
    if let Ok(mut explicit) = EXPLICIT_UNBOUND.lock() {
        explicit.insert(owner.to_string());
    }
    if removed.is_some() || had_last.is_some() {
        let tid = removed
            .as_ref()
            .map(|b| b.target_id.clone())
            .or_else(|| had_last.as_ref().map(|l| l.target_id.clone()))
            .unwrap_or_default();
        log_cdp_link("unbind", owner, &tid, "explicit_detach");
    }
    if let Some(binding) = removed {
        if let Ok(client) = get_client(binding.port).await {
            let _ = client
                .send(
                    "Target.detachFromTarget",
                    json!({ "sessionId": binding.session_id }),
                    None,
                    Duration::from_secs(2),
                )
                .await;
        }
    }
    if let Some(a) = app {
        emit_web_link(a, &web_link_status(owner));
    }
}

/// Active flattened CDP target session handle for deterministic macros and handoffs.
#[derive(Debug, Clone)]
pub struct CdpSessionHandle {
    pub port: u16,
    pub target_id: String,
    pub session_id: String,
}

/// Ensure Sidekix Chrome is running with DevTools enabled and return its CDP port.
pub async fn ensure_sidekix_chrome(config_dir: &Path, initial_url: Option<&str>) -> Result<u16, String> {
    if let Some(port) = discover_cdp_port(Some(config_dir)).await {
        return Ok(port);
    }
    let info = launch_sidekix_chrome_in(config_dir, initial_url, true).await?;
    Ok(info.port)
}

/// When Sidekix Chrome was just launched with a single unbound blank tab
/// (about:blank / chrome://newtab/), reuse that tab instead of opening a
/// second tab/window. Once any real tab exists or is bound, always create a fresh
/// target so parallel Web-linked sidekicks stay isolated.
pub fn pick_reusable_blank_target(
    targets: &[CdpTargetCandidate],
    bound_target_ids: &[String],
) -> Option<String> {
    if targets.len() != 1 {
        return None;
    }
    let only = &targets[0];
    if bound_target_ids.iter().any(|id| id == &only.target_id) {
        return None;
    }
    if is_blank_page_url(&only.url) {
        Some(only.target_id.clone())
    } else {
        None
    }
}

/// Blank / new-tab pages that a fresh Sidekix Chrome window may start on.
pub fn is_blank_page_url(url: &str) -> bool {
    let u = url.trim().to_ascii_lowercase();
    u.is_empty()
        || u == "about:blank"
        || u.starts_with("chrome://newtab")
        || u.starts_with("chrome://new-tab-page")
        || u.starts_with("edge://newtab")
}

/// Decide whether `create_and_attach_target` may reuse the single page Chrome already has open.
/// - A single unbound blank/new-tab page is always reused.
/// - Right after Sidekix cold-launched Chrome, its single unbound startup page is reused even if it
///   is not blank (startup redirect / restored start page), so no second window opens.
/// Once a real tab is bound or claimed, or more than one page exists, a fresh window is created so
/// parallel Web-linked sidekicks stay isolated.
pub fn pick_reusable_startup_target(
    targets: &[CdpTargetCandidate],
    unavailable_ids: &[String],
    fresh_launch: bool,
) -> Option<String> {
    if let Some(tid) = pick_reusable_blank_target(targets, unavailable_ids) {
        return Some(tid);
    }
    if !fresh_launch || targets.len() != 1 {
        return None;
    }
    let only = &targets[0];
    if unavailable_ids.iter().any(|id| id == &only.target_id) {
        return None;
    }
    Some(only.target_id.clone())
}

fn unavailable_target_ids() -> Vec<String> {
    let mut ids: Vec<String> = BINDINGS
        .lock()
        .map(|m| m.values().map(|b| b.target_id.clone()).collect())
        .unwrap_or_default();
    if let Ok(claimed) = CLAIMED_TARGETS.lock() {
        ids.extend(claimed.iter().cloned());
    }
    ids
}

/// Open a Chrome target (dedicated window by default) and attach a flattened CDP session.
/// Reuses a fresh single unbound about:blank tab on first launch so no duplicate tab opens.
pub async fn create_and_attach_target(
    port: u16,
    url: &str,
    new_window: bool,
) -> Result<CdpSessionHandle, String> {
    let client = get_client(port).await?;
    let fresh_launch = FRESH_CHROME_LAUNCH.load(Ordering::SeqCst);
    let mut reused_blank = None;
    // Right after a cold launch the startup page can take a moment to show up in Target.getTargets.
    let attempts = if fresh_launch { 12 } else { 1 };
    for attempt in 0..attempts {
        let unavailable = unavailable_target_ids();
        let cands = query_page_candidates(&client).await.unwrap_or_default();
        reused_blank = pick_reusable_startup_target(&cands, &unavailable, fresh_launch);
        if reused_blank.is_some() || !fresh_launch || !cands.is_empty() {
            break;
        }
        if attempt + 1 < attempts {
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    }
    FRESH_CHROME_LAUNCH.store(false, Ordering::SeqCst);
    if let Some(tid) = reused_blank.as_ref() {
        if let Ok(mut claimed) = CLAIMED_TARGETS.lock() {
            claimed.insert(tid.clone());
        }
        log_cdp_link("reuse", "-", tid, if fresh_launch { "fresh_launch_startup_tab" } else { "blank_tab" });
    }

    let (target_id, needs_navigate) = if let Some(tid) = reused_blank {
        (tid, true)
    } else {
        let created = client
            .send(
                "Target.createTarget",
                json!({
                    "url": url,
                    "newWindow": new_window,
                }),
                None,
                Duration::from_secs(5),
            )
            .await?;
        let tid = created
            .get("targetId")
            .and_then(Value::as_str)
            .map(String::from)
            .ok_or_else(|| "Chrome did not return a targetId for the new window.".to_string())?;
        (tid, false)
    };

    let attached = client
        .send(
            "Target.attachToTarget",
            json!({
                "targetId": target_id,
                "flatten": true,
            }),
            None,
            Duration::from_secs(4),
        )
        .await?;
    let session_id = attached
        .get("sessionId")
        .and_then(Value::as_str)
        .map(String::from)
        .ok_or_else(|| "Chrome did not return a sessionId for the new window.".to_string())?;

    let _ = client
        .send("Page.enable", json!({}), Some(&session_id), Duration::from_secs(2))
        .await;
    let _ = client
        .send("Runtime.enable", json!({}), Some(&session_id), Duration::from_secs(2))
        .await;

    if needs_navigate && !url.trim().is_empty() && url.trim() != "about:blank" {
        let _ = client
            .send(
                "Page.navigate",
                json!({ "url": url }),
                Some(&session_id),
                Duration::from_secs(8),
            )
            .await;
    }

    Ok(CdpSessionHandle {
        port,
        target_id,
        session_id,
    })
}

/// Send one CDP command on a specific flattened session.
pub async fn send_on_session(
    port: u16,
    session_id: &str,
    method: &str,
    params: Value,
    timeout: Duration,
) -> Result<Value, String> {
    let client = get_client(port).await?;
    client.send(method, params, Some(session_id), timeout).await
}

/// Bind a specific sidekick owner directly to a dedicated CDP target + flattened session.
pub fn bind_target_to_owner(
    app: Option<&AppHandle>,
    owner: &str,
    port: u16,
    target_id: &str,
    session_id: &str,
    url: &str,
    title: &str,
) -> Result<WebLinkStatus, String> {
    let binding = OwnerBinding {
        owner: owner.to_string(),
        hwnd: 0,
        port,
        target_id: target_id.to_string(),
        session_id: session_id.to_string(),
        title: title.to_string(),
        url: url.to_string(),
        last_viewport: None,
    };
    remember_bound(&binding, "handoff");
    {
        let mut map = BINDINGS
            .lock()
            .map_err(|_| "CDP bindings lock unavailable.".to_string())?;
        map.insert(owner.to_string(), binding);
    }
    let status = web_link_status(owner);
    if let Some(a) = app {
        emit_web_link(a, &status);
    }
    Ok(status)
}

#[cfg(test)]
mod multi_window_binding_tests {
    use super::*;

    #[test]
    fn four_parallel_sidekicks_keep_isolated_cdp_targets() {
        let specs = [
            ("test-buddy-1", 9222u16, "target-lichess-1", "sess-1", "https://lichess.org/#ai", "Lichess Bot"),
            ("test-buddy-2", 9222u16, "target-storm-2", "sess-2", "https://lichess.org/storm", "Puzzle Storm"),
            ("test-buddy-3", 9222u16, "target-ytm-3", "sess-3", "https://music.youtube.com/", "YT Music"),
            ("test-buddy-4", 9222u16, "target-game-4", "sess-4", "https://lichess.org/training", "Puzzles"),
        ];
        for (owner, port, tid, sid, url, title) in specs {
            let st = bind_target_to_owner(None, owner, port, tid, sid, url, title).unwrap();
            assert!(st.linked);
            assert_eq!(st.url, url);
        }
        {
            let map = BINDINGS.lock().unwrap();
            for (owner, _, tid, sid, url, _) in specs {
                let b = map.get(owner).expect("binding present");
                assert_eq!(b.target_id, tid);
                assert_eq!(b.session_id, sid);
                assert_eq!(b.url, url);
            }
        }
        // Clean up test keys from global map
        if let Ok(mut map) = BINDINGS.lock() {
            for (owner, ..) in specs {
                map.remove(owner);
            }
        }
    }
}

// ---- Tauri commands ----

fn owner_of_window(label: &str) -> String {
    if crate::buddies::is_buddy(label) {
        label.to_string()
    } else if crate::buddies::is_buddy_chat(label) {
        format!("buddy-{}", label.trim_start_matches(crate::buddies::CHAT_PREFIX))
    } else {
        "main".to_string()
    }
}

#[tauri::command]
pub async fn cdp_launch_chrome(
    app: AppHandle,
    url: Option<String>,
    new_window: Option<bool>,
) -> Result<ChromeLaunchInfo, String> {
    let config_dir = app
        .path()
        .app_config_dir()
        .map_err(|e| format!("Could not find Sidekix config folder: {e}"))?;
    launch_sidekix_chrome_in(&config_dir, url.as_deref(), new_window.unwrap_or(true)).await
}

#[tauri::command]
pub fn cdp_web_link_status(window: WebviewWindow) -> WebLinkStatus {
    let owner = owner_of_window(window.label());
    web_link_status(&owner)
}

#[tauri::command]
pub async fn cdp_rebind(app: AppHandle, window: WebviewWindow) -> WebLinkStatus {
    let owner = owner_of_window(window.label());
    let anchor = crate::latch::anchor_for(&owner);
    if anchor == 0 {
        unbind_owner(Some(&app), &owner).await;
        return web_link_status(&owner);
    }
    try_bind_on_meld(Some(&app), &owner, anchor)
        .await
        .unwrap_or_else(|| web_link_status(&owner))
}

// ---- Per-sidekick tool execution ----

fn closed_link_message(owner: &str) -> String {
    format!(
        "The Sidekix Chrome window for this sidekick ({owner}) was closed or disconnected. Re-run the action to open a fresh window (stop searching logs/files for it)."
    )
}

fn not_linked_message(owner: &str) -> String {
    format!(
        "This sidekick ({owner}) is not Web-linked to a Sidekix Chrome window yet. Open Sidekix Chrome (say \"open sidekix chrome\") and meld this sidekick onto that Chrome window."
    )
}

/// Pick the Chrome page a dropped owner link should re-attach to.
/// 1. The original target id, if it still exists.
/// 2. Otherwise a single unbound page whose URL matches the last bound URL (only when unambiguous).
pub fn pick_rebind_target(
    last_target_id: &str,
    last_url: &str,
    targets: &[(String, String)],
    unavailable_ids: &[String],
) -> Option<String> {
    if targets.iter().any(|(id, _)| id == last_target_id) {
        return Some(last_target_id.to_string());
    }
    let want = last_url.trim().trim_end_matches('/').to_ascii_lowercase();
    if want.is_empty() || is_blank_page_url(&want) {
        return None;
    }
    let matches: Vec<&(String, String)> = targets
        .iter()
        .filter(|(id, url)| {
            !unavailable_ids.iter().any(|u| u == id)
                && url.trim().trim_end_matches('/').eq_ignore_ascii_case(&want)
        })
        .collect();
    if matches.len() == 1 {
        Some(matches[0].0.clone())
    } else {
        None
    }
}

enum RebindOutcome {
    Rebound(OwnerBinding, Arc<CdpClient>),
    Gone,
}

async fn try_rebind_last(owner: &str, last: &LastBoundTarget) -> RebindOutcome {
    if !probe_port(last.port).await {
        log_cdp_link("rebind_failed", owner, &last.target_id, "chrome_not_running");
        return RebindOutcome::Gone;
    }
    let Ok(client) = get_client(last.port).await else {
        log_cdp_link("rebind_failed", owner, &last.target_id, "devtools_unreachable");
        return RebindOutcome::Gone;
    };
    let Ok(cands) = query_page_candidates(&client).await else {
        log_cdp_link("rebind_failed", owner, &last.target_id, "targets_unavailable");
        return RebindOutcome::Gone;
    };
    let targets: Vec<(String, String)> = cands.iter().map(|c| (c.target_id.clone(), c.url.clone())).collect();
    let unavailable: Vec<String> = unavailable_target_ids()
        .into_iter()
        .filter(|id| id != &last.target_id)
        .collect();
    let Some(tid) = pick_rebind_target(&last.target_id, &last.url, &targets, &unavailable) else {
        log_cdp_link("rebind_failed", owner, &last.target_id, "target_gone");
        return RebindOutcome::Gone;
    };
    let Ok(attached) = client
        .send(
            "Target.attachToTarget",
            json!({ "targetId": tid, "flatten": true }),
            None,
            Duration::from_secs(4),
        )
        .await
    else {
        log_cdp_link("rebind_failed", owner, &tid, "attach_failed");
        return RebindOutcome::Gone;
    };
    let Some(session_id) = attached.get("sessionId").and_then(Value::as_str).map(String::from) else {
        log_cdp_link("rebind_failed", owner, &tid, "no_session");
        return RebindOutcome::Gone;
    };
    let _ = client.send("Page.enable", json!({}), Some(&session_id), Duration::from_secs(3)).await;
    let _ = client.send("Runtime.enable", json!({}), Some(&session_id), Duration::from_secs(3)).await;
    let _ = client
        .send(
            "Emulation.setFocusEmulationEnabled",
            json!({ "enabled": true }),
            Some(&session_id),
            Duration::from_secs(3),
        )
        .await;
    let matched = cands.iter().find(|c| c.target_id == tid);
    let binding = OwnerBinding {
        owner: owner.to_string(),
        hwnd: last.hwnd,
        port: last.port,
        target_id: tid.clone(),
        session_id,
        title: matched.map(|c| c.title.clone()).unwrap_or_else(|| last.title.clone()),
        url: matched.map(|c| c.url.clone()).unwrap_or_else(|| last.url.clone()),
        last_viewport: None,
    };
    remember_bound(&binding, "rebind_ok");
    if let Ok(mut map) = BINDINGS.lock() {
        map.insert(owner.to_string(), binding.clone());
    }
    RebindOutcome::Rebound(binding, client)
}

/// True when the bound flattened session still answers (a transient drop can leave a stale session id).
async fn session_alive(client: &CdpClient, session_id: &str) -> bool {
    match client
        .send(
            "Runtime.evaluate",
            json!({ "expression": "1", "returnByValue": true }),
            Some(session_id),
            Duration::from_secs(3),
        )
        .await
    {
        Ok(_) => true,
        Err(err) => {
            let e = err.to_ascii_lowercase();
            !(e.contains("session") || e.contains("target") || e.contains("closed") || e.contains("not found"))
        }
    }
}

async fn resolve_owner_session_by_name(owner: &str) -> Result<(OwnerBinding, Arc<CdpClient>), String> {
    let current = BINDINGS.lock().ok().and_then(|m| m.get(owner).cloned());
    if let Some(binding) = current {
        if let Ok(client) = get_client(binding.port).await {
            if session_alive(&client, &binding.session_id).await {
                return Ok((binding, client));
            }
            // Stale session: drop it (keeping the last-bound record) and re-attach below.
            if let Ok(mut map) = BINDINGS.lock() {
                if map.get(owner).is_some_and(|b| b.session_id == binding.session_id) {
                    map.remove(owner);
                }
            }
            if let Ok(mut last) = LAST_BOUND.lock() {
                if let Some(l) = last.get_mut(owner) {
                    l.lost_reason = Some("session_stale");
                }
            }
            log_cdp_link("unbind", owner, &binding.target_id, "session_stale");
        } else {
            log_cdp_link("unbind", owner, &binding.target_id, "devtools_unreachable");
        }
    }

    let anchor = crate::latch::anchor_for(owner);
    if anchor != 0 {
        if try_bind_on_meld(None, owner, anchor).await.is_some() {
            if let Some(binding) = BINDINGS.lock().ok().and_then(|m| m.get(owner).cloned()) {
                if let Ok(client) = get_client(binding.port).await {
                    return Ok((binding, client));
                }
            }
        }
    }

    if was_explicitly_unbound(owner) {
        return Err(not_linked_message(owner));
    }

    let last = LAST_BOUND.lock().ok().and_then(|m| m.get(owner).cloned());
    if let Some(last) = last {
        return match try_rebind_last(owner, &last).await {
            RebindOutcome::Rebound(binding, client) => Ok((binding, client)),
            RebindOutcome::Gone => Err(closed_link_message(owner)),
        };
    }

    Err(not_linked_message(owner))
}

pub async fn web_look_for_owner(owner: &str, args: &Value) -> Result<(String, String), String> {
    let (binding, client) = resolve_owner_session_by_name(owner).await?;
    let quality = args.get("quality").and_then(Value::as_u64).unwrap_or(50).clamp(20, 90);

    let _ = client
        .send(
            "Emulation.setFocusEmulationEnabled",
            json!({ "enabled": true }),
            Some(&binding.session_id),
            Duration::from_secs(2),
        )
        .await;

    let shot = client
        .send(
            "Page.captureScreenshot",
            json!({
                "format": "jpeg",
                "quality": quality,
                "fromSurface": true,
            }),
            Some(&binding.session_id),
            Duration::from_secs(12),
        )
        .await?;

    let b64 = shot
        .get("data")
        .and_then(Value::as_str)
        .ok_or_else(|| "CDP Page.captureScreenshot returned no image data.".to_string())?
        .to_string();

    let meta = client
        .send(
            "Runtime.evaluate",
            json!({
                "expression": "({ url: location.href, title: document.title, width: window.innerWidth, height: window.innerHeight, dpr: window.devicePixelRatio || 1 })",
                "returnByValue": true
            }),
            Some(&binding.session_id),
            Duration::from_secs(4),
        )
        .await
        .ok()
        .and_then(|v| v.get("result").and_then(|r| r.get("value")).cloned())
        .unwrap_or(Value::Null);

    let url = meta.get("url").and_then(Value::as_str).unwrap_or(&binding.url).to_string();
    let title = meta.get("title").and_then(Value::as_str).unwrap_or(&binding.title).to_string();
    let width = meta.get("width").and_then(Value::as_u64).unwrap_or(0) as u32;
    let height = meta.get("height").and_then(Value::as_u64).unwrap_or(0) as u32;

    if let Ok(mut map) = BINDINGS.lock() {
        if let Some(entry) = map.get_mut(&binding.owner) {
            entry.url = url.clone();
            entry.title = title.clone();
            if width > 0 && height > 0 {
                entry.last_viewport = Some((width, height));
            }
        }
    }

    let summary = format!(
        "Web-linked page ({}): \"{}\" — {}. Viewport: {}x{} CSS px (use these exact CSS coordinates for web_click and web_drag).",
        binding.owner, title, url, width, height
    );
    Ok((summary, b64))
}

pub async fn web_look(ctx: &ToolCtx<'_>, args: &Value) -> Result<String, String> {
    let owner = crate::buddies::chat_for_request(ctx.host.request_id());
    remember_port_file(&ctx.host.config_dir());
    ctx.host.step("Looking at Web-linked page");
    let (summary, b64) = web_look_for_owner(&owner, args).await?;
    ctx.pictures.lock().unwrap().push(("image/jpeg".to_string(), b64));
    Ok(summary)
}

fn mouse_button_bits(button: &str) -> (&'static str, i64) {
    match button.to_ascii_lowercase().as_str() {
        "right" => ("right", 2),
        "middle" => ("middle", 4),
        _ => ("left", 1),
    }
}

pub async fn web_click(ctx: &ToolCtx<'_>, args: &Value) -> Result<String, String> {
    let owner = crate::buddies::chat_for_request(ctx.host.request_id());
    remember_port_file(&ctx.host.config_dir());
    let x = args.get("x").and_then(Value::as_f64).unwrap_or(0.0);
    let y = args.get("y").and_then(Value::as_f64).unwrap_or(0.0);
    ctx.host.step(&format!("Clicking ({x:.0}, {y:.0}) in Web-linked page"));
    web_click_for_owner(&owner, args).await
}

pub async fn web_click_for_owner(owner: &str, args: &Value) -> Result<String, String> {
    let (binding, client) = resolve_owner_session_by_name(owner).await?;
    let x = args.get("x").and_then(Value::as_f64).ok_or("web_click requires numeric x.")?;
    let y = args.get("y").and_then(Value::as_f64).ok_or("web_click requires numeric y.")?;
    let (button, buttons) = mouse_button_bits(args.get("button").and_then(Value::as_str).unwrap_or("left"));
    let double = args.get("double").and_then(Value::as_bool).unwrap_or(false);
    let sid = binding.session_id.as_str();

    client
        .send("Input.dispatchMouseEvent", json!({ "type": "mouseMoved", "x": x, "y": y }), Some(sid), Duration::from_secs(4))
        .await?;

    let clicks = if double { 2 } else { 1 };
    for c in 1..=clicks {
        client
            .send(
                "Input.dispatchMouseEvent",
                json!({
                    "type": "mousePressed",
                    "x": x,
                    "y": y,
                    "button": button,
                    "buttons": buttons,
                    "clickCount": c
                }),
                Some(sid),
                Duration::from_secs(4),
            )
            .await?;
        tokio::time::sleep(Duration::from_millis(25)).await;
        client
            .send(
                "Input.dispatchMouseEvent",
                json!({
                    "type": "mouseReleased",
                    "x": x,
                    "y": y,
                    "button": button,
                    "buttons": 0,
                    "clickCount": c
                }),
                Some(sid),
                Duration::from_secs(4),
            )
            .await?;
        if double && c == 1 {
            tokio::time::sleep(Duration::from_millis(45)).await;
        }
    }

    Ok(format!(
        "{}clicked ({x:.0}, {y:.0}) with {button} button in {}'s Web-linked window.",
        if double { "Double-" } else { "C" },
        binding.owner
    ))
}

pub async fn web_drag(ctx: &ToolCtx<'_>, args: &Value) -> Result<String, String> {
    let owner = crate::buddies::chat_for_request(ctx.host.request_id());
    remember_port_file(&ctx.host.config_dir());
    let x1 = args.get("x1").and_then(Value::as_f64).unwrap_or(0.0);
    let y1 = args.get("y1").and_then(Value::as_f64).unwrap_or(0.0);
    let x2 = args.get("x2").and_then(Value::as_f64).unwrap_or(0.0);
    let y2 = args.get("y2").and_then(Value::as_f64).unwrap_or(0.0);
    ctx.host.step(&format!("Dragging ({x1:.0},{y1:.0}) -> ({x2:.0},{y2:.0})"));
    web_drag_for_owner(&owner, args).await
}

pub async fn web_drag_for_owner(owner: &str, args: &Value) -> Result<String, String> {
    let (binding, client) = resolve_owner_session_by_name(owner).await?;
    let x1 = args.get("x1").and_then(Value::as_f64).ok_or("web_drag requires numeric x1.")?;
    let y1 = args.get("y1").and_then(Value::as_f64).ok_or("web_drag requires numeric y1.")?;
    let x2 = args.get("x2").and_then(Value::as_f64).ok_or("web_drag requires numeric x2.")?;
    let y2 = args.get("y2").and_then(Value::as_f64).ok_or("web_drag requires numeric y2.")?;
    let steps = args.get("steps").and_then(Value::as_u64).unwrap_or(10).clamp(2, 40) as usize;
    let duration_ms = args.get("duration_ms").and_then(Value::as_u64).unwrap_or(180).clamp(20, 3000);
    let (button, buttons) = mouse_button_bits(args.get("button").and_then(Value::as_str).unwrap_or("left"));
    let sid = binding.session_id.as_str();

    client
        .send("Input.dispatchMouseEvent", json!({ "type": "mouseMoved", "x": x1, "y": y1 }), Some(sid), Duration::from_secs(4))
        .await?;
    client
        .send(
            "Input.dispatchMouseEvent",
            json!({
                "type": "mousePressed",
                "x": x1,
                "y": y1,
                "button": button,
                "buttons": buttons,
                "clickCount": 1
            }),
            Some(sid),
            Duration::from_secs(4),
        )
        .await?;

    let step_delay = Duration::from_millis((duration_ms / steps as u64).max(8));
    for i in 1..=steps {
        let t = i as f64 / steps as f64;
        let cx = x1 + (x2 - x1) * t;
        let cy = y1 + (y2 - y1) * t;
        client
            .send(
                "Input.dispatchMouseEvent",
                json!({
                    "type": "mouseMoved",
                    "x": cx,
                    "y": cy,
                    "button": button,
                    "buttons": buttons
                }),
                Some(sid),
                Duration::from_secs(4),
            )
            .await?;
        tokio::time::sleep(step_delay).await;
    }

    client
        .send(
            "Input.dispatchMouseEvent",
            json!({
                "type": "mouseReleased",
                "x": x2,
                "y": y2,
                "button": button,
                "buttons": 0,
                "clickCount": 1
            }),
            Some(sid),
            Duration::from_secs(4),
        )
        .await?;

    Ok(format!("Dragged ({x1:.0}, {y1:.0}) -> ({x2:.0}, {y2:.0}) in {}'s Web-linked window.", binding.owner))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyDesc {
    pub key: String,
    pub code: String,
    pub vk: i64,
    pub text: Option<String>,
}

pub fn key_descriptor(raw: &str) -> KeyDesc {
    let trimmed = raw.trim();
    match trimmed.to_ascii_lowercase().as_str() {
        "arrowup" | "up" => KeyDesc { key: "ArrowUp".into(), code: "ArrowUp".into(), vk: 38, text: None },
        "arrowdown" | "down" => KeyDesc { key: "ArrowDown".into(), code: "ArrowDown".into(), vk: 40, text: None },
        "arrowleft" | "left" => KeyDesc { key: "ArrowLeft".into(), code: "ArrowLeft".into(), vk: 37, text: None },
        "arrowright" | "right" => KeyDesc { key: "ArrowRight".into(), code: "ArrowRight".into(), vk: 39, text: None },
        "space" | " " | "spacebar" => KeyDesc { key: " ".into(), code: "Space".into(), vk: 32, text: Some(" ".into()) },
        "enter" | "return" => KeyDesc { key: "Enter".into(), code: "Enter".into(), vk: 13, text: Some("\r".into()) },
        "tab" => KeyDesc { key: "Tab".into(), code: "Tab".into(), vk: 9, text: None },
        "escape" | "esc" => KeyDesc { key: "Escape".into(), code: "Escape".into(), vk: 27, text: None },
        "backspace" => KeyDesc { key: "Backspace".into(), code: "Backspace".into(), vk: 8, text: None },
        "shift" => KeyDesc { key: "Shift".into(), code: "ShiftLeft".into(), vk: 16, text: None },
        "control" | "ctrl" => KeyDesc { key: "Control".into(), code: "ControlLeft".into(), vk: 17, text: None },
        "alt" | "option" => KeyDesc { key: "Alt".into(), code: "AltLeft".into(), vk: 18, text: None },
        _ => {
            let mut chars = trimmed.chars();
            if let (Some(ch), None) = (chars.next(), chars.next()) {
                if ch.is_ascii_alphabetic() {
                    let upper = ch.to_ascii_uppercase();
                    KeyDesc {
                        key: ch.to_string(),
                        code: format!("Key{upper}"),
                        vk: upper as i64,
                        text: Some(ch.to_string()),
                    }
                } else if ch.is_ascii_digit() {
                    KeyDesc {
                        key: ch.to_string(),
                        code: format!("Digit{ch}"),
                        vk: ch as i64,
                        text: Some(ch.to_string()),
                    }
                } else {
                    KeyDesc {
                        key: ch.to_string(),
                        code: String::new(),
                        vk: ch as i64,
                        text: Some(ch.to_string()),
                    }
                }
            } else {
                KeyDesc {
                    key: trimmed.to_string(),
                    code: trimmed.to_string(),
                    vk: 0,
                    text: None,
                }
            }
        }
    }
}

pub async fn web_key_hold(ctx: &ToolCtx<'_>, args: &Value) -> Result<String, String> {
    let owner = crate::buddies::chat_for_request(ctx.host.request_id());
    remember_port_file(&ctx.host.config_dir());
    ctx.host.step("Holding key in Web-linked page");
    web_key_hold_for_owner(&owner, args).await
}

pub async fn web_key_hold_for_owner(owner: &str, args: &Value) -> Result<String, String> {
    let (binding, client) = resolve_owner_session_by_name(owner).await?;
    let mut keys: Vec<String> = args
        .get("keys")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    if keys.is_empty() {
        if let Some(single) = args.get("key").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
            keys.push(single.to_string());
        }
    }
    if keys.is_empty() {
        return Err("web_key_hold requires at least one key in keys or key.".into());
    }
    let duration_ms = args.get("duration_ms").and_then(Value::as_u64).unwrap_or(200).clamp(10, 10_000);
    let sid = binding.session_id.as_str();
    let descs: Vec<KeyDesc> = keys.iter().map(|k| key_descriptor(k)).collect();

    for d in &descs {
        let mut params = json!({
            "type": if d.text.is_some() { "keyDown" } else { "rawKeyDown" },
            "key": d.key,
            "code": d.code,
            "windowsVirtualKeyCode": d.vk,
            "nativeVirtualKeyCode": d.vk,
        });
        if let Some(ref t) = d.text {
            params["text"] = Value::String(t.clone());
            params["unmodifiedText"] = Value::String(t.clone());
        }
        client.send("Input.dispatchKeyEvent", params, Some(sid), Duration::from_secs(4)).await?;
    }

    tokio::time::sleep(Duration::from_millis(duration_ms)).await;

    for d in descs.iter().rev() {
        let params = json!({
            "type": "keyUp",
            "key": d.key,
            "code": d.code,
            "windowsVirtualKeyCode": d.vk,
            "nativeVirtualKeyCode": d.vk,
        });
        let _ = client.send("Input.dispatchKeyEvent", params, Some(sid), Duration::from_secs(4)).await;
    }

    Ok(format!("Held [{}] for {duration_ms}ms in {}'s Web-linked window.", keys.join(", "), binding.owner))
}

pub async fn web_type(ctx: &ToolCtx<'_>, args: &Value) -> Result<String, String> {
    let owner = crate::buddies::chat_for_request(ctx.host.request_id());
    remember_port_file(&ctx.host.config_dir());
    ctx.host.step("Typing in Web-linked page");
    web_type_for_owner(&owner, args).await
}

pub async fn web_type_for_owner(owner: &str, args: &Value) -> Result<String, String> {
    let (binding, client) = resolve_owner_session_by_name(owner).await?;
    let text = args.get("text").and_then(Value::as_str).unwrap_or("");
    let press_enter = args.get("press_enter").and_then(Value::as_bool).unwrap_or(false);
    let sid = binding.session_id.as_str();

    if !text.is_empty() {
        client
            .send("Input.insertText", json!({ "text": text }), Some(sid), Duration::from_secs(4))
            .await?;
    }
    if press_enter {
        let enter = key_descriptor("Enter");
        client
            .send(
                "Input.dispatchKeyEvent",
                json!({
                    "type": "keyDown",
                    "key": enter.key,
                    "code": enter.code,
                    "windowsVirtualKeyCode": enter.vk,
                    "nativeVirtualKeyCode": enter.vk,
                    "text": "\r",
                }),
                Some(sid),
                Duration::from_secs(4),
            )
            .await?;
        client
            .send(
                "Input.dispatchKeyEvent",
                json!({
                    "type": "keyUp",
                    "key": enter.key,
                    "code": enter.code,
                    "windowsVirtualKeyCode": enter.vk,
                    "nativeVirtualKeyCode": enter.vk,
                }),
                Some(sid),
                Duration::from_secs(4),
            )
            .await?;
    }

    Ok(format!("Typed {} character(s) in {}'s Web-linked window.", text.chars().count(), binding.owner))
}

pub async fn web_eval(ctx: &ToolCtx<'_>, args: &Value) -> Result<String, String> {
    let owner = crate::buddies::chat_for_request(ctx.host.request_id());
    remember_port_file(&ctx.host.config_dir());
    ctx.host.step("Evaluating JS in Web-linked page");
    web_eval_for_owner(&owner, args).await
}

pub async fn web_eval_for_owner(owner: &str, args: &Value) -> Result<String, String> {
    let (binding, client) = resolve_owner_session_by_name(owner).await?;
    let expression = args
        .get("expression")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or("web_eval requires a non-empty expression.")?;
    let sid = binding.session_id.as_str();

    let res = client
        .send(
            "Runtime.evaluate",
            json!({
                "expression": expression,
                "returnByValue": true,
                "awaitPromise": true,
            }),
            Some(sid),
            Duration::from_secs(8),
        )
        .await?;

    if let Some(exc) = res.get("exceptionDetails") {
        let msg = exc
            .get("exception")
            .and_then(|e| e.get("description"))
            .and_then(Value::as_str)
            .or_else(|| exc.get("text").and_then(Value::as_str))
            .unwrap_or("JavaScript exception");
        return Err(format!("JS error: {msg}"));
    }

    let val = res.get("result").and_then(|r| r.get("value")).cloned().unwrap_or(Value::Null);
    let mut rendered = match val {
        Value::String(s) => s,
        other => other.to_string(),
    };
    if rendered.len() > 8000 {
        rendered.truncate(8000);
        rendered.push_str("\u{2026} [truncated]");
    }
    Ok(rendered)
}

// ---- Unit tests ----

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn match_target_converts_retina_physical_bounds_to_logical_points() {
        let win = OsWindowInfo {
            hwnd: 42,
            left: 200,
            top: 100,
            right: 1800,
            bottom: 1300,
            scale: 2.0,
            title: "GeoGuessr - Google Chrome".into(),
            process: "Google Chrome".into(),
            url: None,
        };
        let candidates = vec![
            CdpTargetCandidate {
                target_id: "t-piano".into(),
                title: "Virtual Piano".into(),
                url: "https://virtualpiano.net".into(),
                bounds: Some((920, 50, 800, 600)),
            },
            CdpTargetCandidate {
                target_id: "t-geo".into(),
                title: "GeoGuessr".into(),
                url: "https://www.geoguessr.com/game/123".into(),
                bounds: Some((100, 50, 800, 600)),
            },
        ];
        assert_eq!(match_target(&win, &candidates).as_deref(), Some("t-geo"));
    }

    #[test]
    fn match_target_prefers_exact_url_even_when_bounds_missing() {
        let win = OsWindowInfo {
            hwnd: 99,
            left: 0,
            top: 0,
            right: 1000,
            bottom: 800,
            scale: 1.0,
            title: "Play - Google Chrome".into(),
            process: "Google Chrome".into(),
            url: Some("https://virtualpiano.net/".into()),
        };
        let candidates = vec![
            CdpTargetCandidate {
                target_id: "t-1".into(),
                title: "Other".into(),
                url: "https://example.com".into(),
                bounds: None,
            },
            CdpTargetCandidate {
                target_id: "t-2".into(),
                title: "Virtual Piano".into(),
                url: "https://virtualpiano.net".into(),
                bounds: None,
            },
        ];
        assert_eq!(match_target(&win, &candidates).as_deref(), Some("t-2"));
    }

    #[test]
    fn pick_reusable_blank_target_avoids_duplicate_tab() {
        let blank = vec![CdpTargetCandidate {
            target_id: "T-BLANK".into(),
            title: "".into(),
            bounds: None, url: "about:blank".into(),
        }];
        assert_eq!(
            pick_reusable_blank_target(&blank, &[]),
            Some("T-BLANK".into())
        );
        assert_eq!(
            pick_reusable_blank_target(&blank, &["T-BLANK".into()]),
            None
        );
        let lichess = vec![CdpTargetCandidate {
            target_id: "T-STORM".into(),
            title: "Puzzle Storm".into(),
            bounds: None, url: "https://lichess.org/storm".into(),
        }];
        assert_eq!(pick_reusable_blank_target(&lichess, &[]), None);
        let multi = vec![
            CdpTargetCandidate {
                target_id: "T-1".into(),
                title: "".into(),
                bounds: None, url: "about:blank".into(),
            },
            CdpTargetCandidate {
                target_id: "T-2".into(),
                title: "Lichess".into(),
                bounds: None, url: "https://lichess.org/".into(),
            },
        ];
        assert_eq!(pick_reusable_blank_target(&multi, &[]), None);
    }

    #[test]
    fn per_owner_bindings_stay_isolated() {
        {
            let mut map = BINDINGS.lock().unwrap();
            map.insert(
                "test-main".into(),
                OwnerBinding {
                    owner: "test-main".into(),
                    hwnd: 101,
                    port: 9333,
                    target_id: "t-a".into(),
                    session_id: "s-a".into(),
                    title: "Game A".into(),
                    url: "https://a.test".into(),
                    last_viewport: Some((800, 600)),
                },
            );
            map.insert(
                "test-buddy-1".into(),
                OwnerBinding {
                    owner: "test-buddy-1".into(),
                    hwnd: 102,
                    port: 9333,
                    target_id: "t-b".into(),
                    session_id: "s-b".into(),
                    title: "Game B".into(),
                    url: "https://b.test".into(),
                    last_viewport: Some((800, 600)),
                },
            );
        }
        let s1 = web_link_status("test-main");
        let s2 = web_link_status("test-buddy-1");
        assert!(s1.linked && s1.target_id == "t-a" && s1.hwnd == 101);
        assert!(s2.linked && s2.target_id == "t-b" && s2.hwnd == 102);
        {
            let mut map = BINDINGS.lock().unwrap();
            map.remove("test-main");
            map.remove("test-buddy-1");
        }
    }

    fn cand(id: &str, url: &str) -> CdpTargetCandidate {
        CdpTargetCandidate { target_id: id.into(), title: String::new(), url: url.into(), bounds: None }
    }

    #[test]
    fn fresh_launch_on_about_blank_reuses_single_tab_for_storm() {
        // Cold launch with --new-window about:blank: exactly one blank page, nothing bound.
        assert_eq!(normalize_launch_url(Some("about:blank")), "about:blank");
        let startup = vec![cand("T-START", "about:blank")];
        assert_eq!(
            pick_reusable_startup_target(&startup, &[], true),
            Some("T-START".into())
        );
        // Startup redirect / restored start page on a cold launch is reused too.
        let redirected = vec![cand("T-START", "https://www.google.com/")];
        assert_eq!(
            pick_reusable_startup_target(&redirected, &[], true),
            Some("T-START".into())
        );
        // Not a fresh launch: a real page is never taken over.
        assert_eq!(pick_reusable_startup_target(&redirected, &[], false), None);
    }

    #[test]
    fn startup_reuse_keeps_parallel_sidekicks_isolated() {
        // Once the startup tab was claimed/bound, the next sidekick gets a fresh window.
        let startup = vec![cand("T-START", "about:blank")];
        assert_eq!(pick_reusable_startup_target(&startup, &["T-START".into()], true), None);
        let redirected = vec![cand("T-START", "https://www.google.com/")];
        assert_eq!(pick_reusable_startup_target(&redirected, &["T-START".into()], true), None);
        // More than one page: never reuse.
        let multi = vec![cand("T-1", "about:blank"), cand("T-2", "https://lichess.org/storm")];
        assert_eq!(pick_reusable_startup_target(&multi, &[], true), None);
        // No page yet: nothing to reuse.
        assert_eq!(pick_reusable_startup_target(&[], &[], true), None);
    }

    #[test]
    fn blank_page_urls_cover_chrome_and_edge_new_tabs() {
        for u in ["", "about:blank", "chrome://newtab/", "chrome://new-tab-page/", "chrome://new-tab-page-third-party/", "edge://newtab/"] {
            assert!(is_blank_page_url(u), "{u}");
        }
        for u in ["https://www.google.com", "https://lichess.org/storm", "chrome://settings"] {
            assert!(!is_blank_page_url(u), "{u}");
        }
        let ntp = vec![cand("T-NTP", "chrome://new-tab-page/")];
        assert_eq!(pick_reusable_blank_target(&ntp, &[]), Some("T-NTP".into()));
    }

    #[test]
    fn open_google_still_defaults_to_google() {
        assert_eq!(normalize_launch_url(None), "https://www.google.com");
        assert_eq!(normalize_launch_url(Some("")), "https://www.google.com");
        assert_eq!(normalize_launch_url(Some("google.com")), "https://google.com");
    }

    #[test]
    fn rebind_uses_surviving_handoff_target() {
        let targets = vec![
            ("T-GOOGLE".to_string(), "https://www.google.com/".to_string()),
            ("T-STORM".to_string(), "https://lichess.org/storm".to_string()),
        ];
        assert_eq!(
            pick_rebind_target("T-STORM", "https://lichess.org/storm", &targets, &[]),
            Some("T-STORM".into())
        );
        // Original id gone, but exactly one unbound page still shows the last URL.
        let moved = vec![
            ("T-GOOGLE".to_string(), "https://www.google.com/".to_string()),
            ("T-NEW".to_string(), "https://lichess.org/storm/".to_string()),
        ];
        assert_eq!(
            pick_rebind_target("T-STORM", "https://lichess.org/storm", &moved, &[]),
            Some("T-NEW".into())
        );
    }

    #[test]
    fn rebind_reports_gone_when_target_vanished_or_ambiguous() {
        assert_eq!(pick_rebind_target("T-STORM", "https://lichess.org/storm", &[], &[]), None);
        let other = vec![("T-GOOGLE".to_string(), "https://www.google.com/".to_string())];
        assert_eq!(pick_rebind_target("T-STORM", "https://lichess.org/storm", &other, &[]), None);
        // Two pages on the same URL: ambiguous, do not guess.
        let dup = vec![
            ("T-A".to_string(), "https://lichess.org/storm".to_string()),
            ("T-B".to_string(), "https://lichess.org/storm".to_string()),
        ];
        assert_eq!(pick_rebind_target("T-STORM", "https://lichess.org/storm", &dup, &[]), None);
        // URL match owned by another sidekick is not stolen.
        let owned = vec![("T-NEW".to_string(), "https://lichess.org/storm".to_string())];
        assert_eq!(
            pick_rebind_target("T-STORM", "https://lichess.org/storm", &owned, &["T-NEW".into()]),
            None
        );
        let msg = closed_link_message("buddy-1");
        assert!(msg.contains("closed or disconnected"));
        assert!(msg.contains("buddy-1"));
        assert!(!not_linked_message("buddy-1").contains("closed or disconnected"));
    }

    #[test]
    fn explicit_detach_does_not_rebind() {
        let owner = "test-explicit-buddy";
        let binding = OwnerBinding {
            owner: owner.into(),
            hwnd: 0,
            port: 9,
            target_id: "T-EXPL".into(),
            session_id: "S-EXPL".into(),
            title: "Puzzle Storm".into(),
            url: "https://lichess.org/storm".into(),
            last_viewport: None,
        };
        remember_bound(&binding, "test");
        BINDINGS.lock().unwrap().insert(owner.into(), binding);
        assert!(LAST_BOUND.lock().unwrap().contains_key(owner));
        assert!(!was_explicitly_unbound(owner));
        tauri::async_runtime::block_on(unbind_owner(None, owner));
        assert!(!web_link_status(owner).linked);
        assert!(!LAST_BOUND.lock().unwrap().contains_key(owner));
        assert!(was_explicitly_unbound(owner));
        let err = tauri::async_runtime::block_on(resolve_owner_session_by_name(owner)).err().expect("explicitly unbound owner must not resolve");
        assert!(err.contains("not Web-linked"), "{err}");
        assert!(!web_link_status(owner).linked);
        EXPLICIT_UNBOUND.lock().unwrap().remove(owner);
    }

    #[test]
    fn lost_target_keeps_last_bound_for_rebind() {
        let owner = "test-lost-buddy";
        let binding = OwnerBinding {
            owner: owner.into(),
            hwnd: 0,
            port: 9,
            target_id: "T-LOST".into(),
            session_id: "S-LOST".into(),
            title: "Puzzle Storm".into(),
            url: "https://lichess.org/storm".into(),
            last_viewport: None,
        };
        remember_bound(&binding, "test");
        BINDINGS.lock().unwrap().insert(owner.into(), binding);
        handle_cdp_event("Target.detachedFromTarget", Some(&json!({ "sessionId": "S-LOST" })));
        assert!(!web_link_status(owner).linked);
        let last = LAST_BOUND.lock().unwrap().get(owner).cloned().expect("last bound kept");
        assert_eq!(last.target_id, "T-LOST");
        assert_eq!(last.lost_reason, Some("detached"));
        assert!(!was_explicitly_unbound(owner));
        LAST_BOUND.lock().unwrap().remove(owner);
    }

    #[test]
    fn key_descriptor_maps_arrows_space_and_letters() {
        let up = key_descriptor("ArrowUp");
        assert_eq!(up.code, "ArrowUp");
        assert_eq!(up.vk, 38);

        let w = key_descriptor("w");
        assert_eq!(w.code, "KeyW");
        assert_eq!(w.vk, 'W' as i64);

        let sp = key_descriptor("Space");
        assert_eq!(sp.code, "Space");
        assert_eq!(sp.vk, 32);
    }
}

/// Run JavaScript in the page this sidekick (owner) is Web-linked to, but only if that link is
/// for the given window. Returns None when the owner is not Web-linked to that window.
pub async fn eval_for_linked_window(owner: &str, hwnd: isize, expression: &str) -> Option<Result<String, String>> {
    let binding = BINDINGS.lock().ok().and_then(|m| m.get(owner).cloned())?;
    if binding.hwnd != hwnd {
        return None;
    }
    let client = match get_client(binding.port).await {
        Ok(c) => c,
        Err(e) => return Some(Err(e)),
    };
    let res = match client
        .send(
            "Runtime.evaluate",
            json!({
                "expression": expression,
                "returnByValue": true,
                "awaitPromise": true,
            }),
            Some(binding.session_id.as_str()),
            Duration::from_secs(8),
        )
        .await
    {
        Ok(v) => v,
        Err(e) => return Some(Err(e)),
    };
    if let Some(exc) = res.get("exceptionDetails") {
        let msg = exc
            .get("exception")
            .and_then(|e| e.get("description"))
            .and_then(Value::as_str)
            .or_else(|| exc.get("text").and_then(Value::as_str))
            .unwrap_or("JavaScript exception");
        return Some(Err(format!("JS error: {msg}")));
    }
    let val = res.get("result").and_then(|r| r.get("value")).cloned().unwrap_or(Value::Null);
    Some(Ok(match val {
        Value::String(s) => s,
        other => other.to_string(),
    }))
}
