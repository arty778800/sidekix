//! Native fast-path for "scroll this page" / "pause scroll" on macOS.
//!
//! In SuperGrok CLI mode the CLI agent has no Sidekix window tools, so it scrolled pages by
//! running its own scripts. That worked on Safari, where "Allow JavaScript from Apple Events"
//! lets osascript run a requestAnimationFrame glide inside the page. Chrome web apps
//! (X.app, YouTube Music.app, ...) ship with JavaScript from Apple Events off, and the CLI's
//! own process is not allowed to post mouse/scroll events (AXIsProcessTrusted = false), so
//! "scroll this page" on the X Chrome web app did nothing.
//!
//! Sidekix itself is allowed to post events, so it now handles plain scroll requests itself:
//! a continuous pixel-unit scroll-wheel glide at the user's preferred speed (aboutMe:
//! "continuous smooth glide at 90 pixels per second"), aimed at the window the companion is
//! stuck to, until the user says pause/stop, presses Escape, moves the mouse, or the window goes
//! away.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollCommand {
    Start { down: bool },
    Stop,
}

/// Default glide speed (Alex's aboutMe preference).
pub const DEFAULT_PX_PER_SEC: f64 = 90.0;
/// Wheel ticks per second.
const TICKS_PER_SEC: f64 = 30.0;
/// Give up after this long even if nobody says stop.
const MAX_RUN: Duration = Duration::from_secs(30 * 60);
/// Pointer movement (physical px) that counts as the user taking the mouse.

const LEAD_INS: &[&str] = &[
    "hey grok", "hey sidekix", "ok grok", "okay grok", "grok", "sidekix", "please", "can you",
    "could you", "would you", "will you", "can u", "pls", "plz", "now", "ok", "okay",
];

const STOP_PHRASES: &[&str] = &[
    "pause scroll",
    "pause the scroll",
    "pause scrolling",
    "pause the scrolling",
    "pause auto scroll",
    "pause the auto scroll",
    "pause autoscroll",
    "pause the autoscroll",
    "pause auto scrolling",
    "pause the auto scrolling",
    "stop scroll",
    "stop the scroll",
    "stop scrolling",
    "stop the scrolling",
    "stop auto scroll",
    "stop the auto scroll",
    "stop autoscroll",
    "stop the autoscroll",
    "stop auto scrolling",
    "stop the auto scrolling",
    "pause",
    "stop",
];

const UP_PHRASES: &[&str] = &[
    "scroll up",
    "scroll this page up",
    "scroll the page up",
    "scroll up this page",
    "auto scroll up",
    "scroll this page upwards",
    "scroll upwards",
];

const DOWN_PHRASES: &[&str] = &[
    "scroll",
    "scroll down",
    "scroll this page",
    "scroll the page",
    "scroll this",
    "scroll page",
    "scroll this window",
    "scroll the window",
    "scroll this feed",
    "scroll the feed",
    "scroll my feed",
    "scroll through this page",
    "scroll through the page",
    "auto scroll",
    "autoscroll",
    "auto scroll this page",
    "auto scroll the page",
    "auto scroll this",
    "start scrolling",
    "start auto scroll",
    "start the auto scroll",
    "start auto scrolling",
    "keep scrolling",
    "scroll this page down",
    "scroll the page down",
    "scroll down this page",
    "scroll down the page",
    "scroll smoothly",
    "scroll this page smoothly",
    "smooth scroll",
    "smooth scroll this page",
    "resume scroll",
    "resume scrolling",
    "resume the scroll",
    "resume auto scroll",
    "continue scrolling",
    "scroll again",
];

/// Lowercase, collapse whitespace, drop punctuation.
fn normalize(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            out.extend(ch.to_lowercase());
        } else {
            out.push(' ');
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The user's own words: stuck-window / screenshot prompts end with "My question: <words>".
fn user_words(text: &str) -> &str {
    let mut idx = None;
    for marker in ["My question about it:", "My question:"] {
        if let Some(i) = text.rfind(marker) {
            idx = Some(i + marker.len());
            break;
        }
    }
    let s = match idx {
        Some(i) => &text[i..],
        None => text,
    };
    // Screenshot prompts add a trailing instruction line.
    let s = s.trim();
    s.strip_suffix("Answer that, using what's on screen.").unwrap_or(s).trim()
}

fn strip_lead_ins(mut s: &str) -> &str {
    loop {
        let before = s;
        for lead in LEAD_INS {
            if let Some(rest) = s.strip_prefix(lead) {
                if rest.starts_with(' ') {
                    s = rest.trim_start();
                    break;
                }
            }
        }
        if s == before {
            return s;
        }
    }
}

/// Recognize a plain scroll / pause-scroll request. Anything else returns None and goes to the
/// model as before.
pub fn match_scroll(text: &str) -> Option<ScrollCommand> {
    let words = normalize(user_words(text));
    if words.is_empty() || words.len() > 80 {
        return None;
    }
    let core = strip_lead_ins(&words).trim();
    let core = core.strip_suffix(" please").unwrap_or(core).trim();
    let core = core.strip_suffix(" for me").unwrap_or(core).trim();
    if STOP_PHRASES.contains(&core) {
        return Some(ScrollCommand::Stop);
    }
    if UP_PHRASES.contains(&core) {
        return Some(ScrollCommand::Start { down: false });
    }
    if DOWN_PHRASES.contains(&core) {
        return Some(ScrollCommand::Start { down: true });
    }
    None
}

/// "stop"/"pause" alone only count while a glide is running.
pub fn is_bare_stop(text: &str) -> bool {
    let words = normalize(user_words(text));
    let core = strip_lead_ins(&words).trim();
    core == "stop" || core == "pause"
}

/// Speed from aboutMe, e.g. "continuous smooth glide at 90 pixels per second". Default 90.
pub fn speed_from_about_me(about: &str) -> f64 {
    let lower = about.to_lowercase();
    let mut from = 0;
    while let Some(rel) = lower[from..].find("pixel") {
        let at = from + rel;
        let head = lower[..at].trim_end();
        let num: String = head
            .chars()
            .rev()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        let tail = &lower[at..];
        let sentence = tail.split(['.', '\n']).next().unwrap_or(tail);
        if !num.is_empty()
            && (sentence.contains("per second") || sentence.contains("/s") || sentence.contains("a second"))
        {
            if let Ok(v) = num.parse::<f64>() {
                if v.is_finite() && (5.0..=2000.0).contains(&v) {
                    return v;
                }
            }
        }
        from = at + 5;
    }
    DEFAULT_PX_PER_SEC
}

// ---------------------------------------------------------------- running glide

static GENERATION: AtomicU64 = AtomicU64::new(0);
static RUNNING: Mutex<bool> = Mutex::new(false);

pub fn is_running() -> bool {
    *RUNNING.lock().unwrap_or_else(|p| p.into_inner())
}

/// Stop any running glide. Returns true if one was running.
pub fn stop() -> bool {
    let was = is_running();
    GENERATION.fetch_add(1, Ordering::SeqCst);
    *RUNNING.lock().unwrap_or_else(|p| p.into_inner()) = false;
    was
}

#[cfg(target_os = "macos")]
fn escape_down() -> bool {
    crate::macos_win::escape_down()
}

/// Start a continuous glide on the given window. Returns the window title, or an error.
#[cfg(target_os = "macos")]
pub fn start(hwnd: isize, down: bool, px_per_sec: f64) -> Result<String, String> {
    use crate::macos_win as mac;
    stop();
    let Some((l, t, r, b)) = mac::frame_rect(hwnd) else {
        return Err("I couldn't find that window on screen.".into());
    };
    if !mac::accessibility_trusted() {
        return Err("Sidekix needs Accessibility permission to scroll other apps.".into());
    }
    let cx = (l + r) / 2;
    // A bit below the middle, so the pointer lands on page content rather than a header.
    let cy = t + (b - t) * 55 / 100;
    let inside = |p: (i32, i32)| p.0 >= l && p.0 < r && p.1 >= t && p.1 < b;
    let cursor = mac::cursor().unwrap_or((cx, cy));
    let over_target = inside(cursor) && mac::window_at_point(cursor.0, cursor.1) == hwnd;
    if !over_target {
        // Scroll-wheel events go to the window under the pointer, so put it on the target.
        let candidates = [
            (cx, cy),
            (cx, t + (b - t) * 3 / 4),
            (cx, t + (b - t) / 3),
            (l + (r - l) * 3 / 4, cy),
            (l + (r - l) / 4, cy),
        ];
        let Some(p) = candidates.into_iter().find(|p| mac::window_at_point(p.0, p.1) == hwnd) else {
            return Err("That window is covered by another window, so I can't scroll it.".into());
        };
        mac::set_cursor(p.0, p.1);
        std::thread::sleep(Duration::from_millis(40));
    }
    let title = mac::title(hwnd);
    let generation = GENERATION.load(Ordering::SeqCst);
    *RUNNING.lock().unwrap_or_else(|p| p.into_inner()) = true;
    std::thread::spawn(move || glide(hwnd, down, px_per_sec, generation));
    Ok(title)
}

#[cfg(target_os = "macos")]
fn glide(hwnd: isize, down: bool, px_per_sec: f64, generation: u64) {
    use crate::macos_win as mac;
    let tick = Duration::from_secs_f64(1.0 / TICKS_PER_SEC);
    let started = Instant::now();
    let mut last = Instant::now();
    let mut carry = 0.0f64;
    let esc_was_down = escape_down();
    let finish = || {
        if GENERATION.load(Ordering::SeqCst) == generation {
            *RUNNING.lock().unwrap_or_else(|p| p.into_inner()) = false;
        }
    };
    loop {
        std::thread::sleep(tick);
        if GENERATION.load(Ordering::SeqCst) != generation {
            return;
        }
        if started.elapsed() > MAX_RUN || !mac::exists(hwnd) {
            return finish();
        }
        if escape_down() && !esc_was_down {
            return finish();
        }
        // Hands-free: moving the mouse does not stop the glide (same as the Safari JS glide).
        let now = Instant::now();
        let dt = now.duration_since(last).as_secs_f64();
        last = now;
        carry += px_per_sec * dt;
        let px = carry.floor() as i32;
        if px >= 1 {
            carry -= px as f64;
            mac::scroll_pixels_hid(if down { -px } else { px });
        }
    }
}


// ---------------------------------------------------------------- in-page JS glide

/// Where an in-page JS glide is running.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JsTarget {
    /// Sidekix Chrome page linked over CDP for this sidekick.
    Cdp { owner: String },
    /// A Google Chrome / Chrome web app window, by Chrome's AppleScript window id.
    Chrome { window_id: i64 },
    /// A Safari window, by Safari's AppleScript window id.
    Safari { window_id: i64 },
}

static JS_ACTIVE: Mutex<Vec<JsTarget>> = Mutex::new(Vec::new());

fn js_active() -> std::sync::MutexGuard<'static, Vec<JsTarget>> {
    JS_ACTIVE.lock().unwrap_or_else(|p| p.into_inner())
}

/// True while the OS loop or any in-page JS glide started by Sidekix is active.
pub fn any_running() -> bool {
    is_running() || !js_active().is_empty()
}

/// JavaScript that starts (or restarts) a smooth requestAnimationFrame glide in the page.
/// Cleans up any earlier Sidekix glide first, uses a float accumulator (so sub-pixel steps are
/// not lost to integer scrollY rounding) and clamps dt so a background tab does not jump.
pub fn start_js(down: bool, px_per_sec: f64) -> String {
    let dir = if down { 1 } else { -1 };
    let speed = if px_per_sec.is_finite() && px_per_sec > 0.0 { px_per_sec } else { DEFAULT_PX_PER_SEC };
    format!(
        r#"(function(){{
  var prev = window.__sidekixAutoScroll;
  if (prev && typeof prev.stop === 'function') {{ try {{ prev.stop(); }} catch (e) {{}} }}
  if (typeof window.__sidekixAutoScrollStop === 'function') {{ try {{ window.__sidekixAutoScrollStop(); }} catch (e) {{}} }}
  if (window.__sidekixAutoScrollRaf) {{ cancelAnimationFrame(window.__sidekixAutoScrollRaf); window.__sidekixAutoScrollRaf = null; }}
  var speed = {speed:?}, dir = {dir};
  function scrollables() {{
    var out = [];
    var se = document.scrollingElement || document.documentElement;
    if (se) out.push(se);
    var all = document.querySelectorAll('body *');
    for (var i = 0; i < all.length && out.length < 40; i++) {{
      var el = all[i];
      if (el.scrollHeight - el.clientHeight < 40 || el.clientHeight < 150) continue;
      var st = getComputedStyle(el);
      if (/(auto|scroll)/.test(st.overflowY)) out.push(el);
    }}
    return out;
  }}
  function pick() {{
    var list = scrollables();
    var best = list[0] || document.documentElement, room = -1;
    for (var i = 0; i < list.length; i++) {{
      var el = list[i];
      var r = dir > 0 ? el.scrollHeight - el.clientHeight - el.scrollTop : el.scrollTop;
      var visible = el === document.scrollingElement || el === document.documentElement || el.getClientRects().length > 0;
      if (visible && r > room) {{ room = r; best = el; }}
    }}
    return best;
  }}
  var el = pick();
  var isRoot = el === document.scrollingElement || el === document.documentElement || el === document.body;
  var state = {{ el: el, raf: null, running: true, pos: el.scrollTop, last: performance.now(), startedAt: performance.now() }};
  state.stop = function() {{
    state.running = false;
    if (state.raf) {{ cancelAnimationFrame(state.raf); state.raf = null; }}
    if (window.__sidekixAutoScrollRaf) {{ cancelAnimationFrame(window.__sidekixAutoScrollRaf); window.__sidekixAutoScrollRaf = null; }}
  }};
  function maxTop() {{ return Math.max(0, el.scrollHeight - el.clientHeight); }}
  function tick(now) {{
    if (!state.running) return;
    if (now - state.startedAt > 30 * 60 * 1000) {{ state.stop(); return; }}
    var dt = Math.min((now - state.last) / 1000, 0.1);
    state.last = now;
    state.pos += dir * speed * dt;
    var max = maxTop();
    if (state.pos >= max) state.pos = max;
    if (state.pos <= 0) state.pos = 0;
    if (isRoot) {{ window.scrollTo(0, state.pos); }} else {{ el.scrollTop = state.pos; }}
    if ((dir > 0 && state.pos >= max) || (dir < 0 && state.pos <= 0)) {{
      var next = pick();
      if (next !== el && ((dir > 0 && next.scrollHeight - next.clientHeight - next.scrollTop > 2) || (dir < 0 && next.scrollTop > 2))) {{
        el = next; isRoot = el === document.scrollingElement || el === document.documentElement || el === document.body;
        state.el = el; state.pos = el.scrollTop;
      }} else if (dir > 0 && max > 0 && el.scrollHeight > el.clientHeight + 2 && !isRoot) {{
        // wait for infinite feeds to load more
      }} else if (dir < 0) {{ state.stop(); return; }}
    }}
    if (state.running) {{ state.raf = requestAnimationFrame(tick); window.__sidekixAutoScrollRaf = state.raf; }}
  }}
  window.__sidekixAutoScroll = state;
  window.__sidekixAutoScrollStop = state.stop;
  state.raf = requestAnimationFrame(tick);
  window.__sidekixAutoScrollRaf = state.raf;
  return JSON.stringify({{ started: true, y: el.scrollTop, tag: el.tagName, root: isRoot, href: location.href }});
}})()"#
    )
}

/// JavaScript that stops any Sidekix glide in the page. Returns JSON with stopped: true/false.
pub fn stop_js() -> String {
    r#"(function(){
  var had = false;
  var s = window.__sidekixAutoScroll;
  if (s && typeof s.stop === 'function') { try { s.stop(); had = true; } catch (e) {} }
  if (typeof window.__sidekixAutoScrollStop === 'function') { try { window.__sidekixAutoScrollStop(); } catch (e) {} had = true; }
  if (window.__sidekixAutoScrollRaf) { cancelAnimationFrame(window.__sidekixAutoScrollRaf); window.__sidekixAutoScrollRaf = null; had = true; }
  window.__sidekixAutoScroll = null;
  return JSON.stringify({ stopped: had, y: window.scrollY });
})()"#
        .to_string()
}

#[cfg(target_os = "macos")]
fn run_osascript(script: &str, args: &[&str]) -> Result<String, String> {
    let mut cmd = std::process::Command::new("osascript");
    cmd.arg("-e").arg(script);
    for a in args {
        cmd.arg(a);
    }
    let out = cmd.output().map_err(|e| format!("osascript failed: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// Chrome AppleScript window whose bounds match the OS window (logical points), as
/// "id<TAB>url". Chrome lists its installed web app windows (X, YouTube Music, ...) too.
#[cfg(target_os = "macos")]
const CHROME_FIND_SCRIPT: &str = r#"on run argv
set L to (item 1 of argv) as number
set T to (item 2 of argv) as number
set R to (item 3 of argv) as number
set BB to (item 4 of argv) as number
if application "Google Chrome" is not running then return "none"
tell application "Google Chrome"
repeat with w in windows
try
set b to bounds of w
if (my near(item 1 of b, L)) and (my near(item 2 of b, T)) and (my near(item 3 of b, R)) and (my near(item 4 of b, BB)) then
return (id of w) as text
end if
end try
end repeat
end tell
return "none"
end run
on near(a, b)
return ((a - b) < 4) and ((b - a) < 4)
end near"#;

#[cfg(target_os = "macos")]
const SAFARI_FIND_SCRIPT: &str = r#"on run argv
set L to (item 1 of argv) as number
set T to (item 2 of argv) as number
set R to (item 3 of argv) as number
set BB to (item 4 of argv) as number
if application "Safari" is not running then return "none"
tell application "Safari"
repeat with w in windows
try
set b to bounds of w
if (my near(item 1 of b, L)) and (my near(item 2 of b, T)) and (my near(item 3 of b, R)) and (my near(item 4 of b, BB)) then
return (id of w) as text
end if
end try
end repeat
end tell
return "none"
end run
on near(a, b)
return ((a - b) < 4) and ((b - a) < 4)
end near"#;

/// Run JS in a Chrome window id (passed as argv so the JS needs no escaping).
#[cfg(target_os = "macos")]
const CHROME_EXEC_SCRIPT: &str = r#"on run argv
set wid to (item 1 of argv) as integer
set js to item 2 of argv
tell application "Google Chrome"
return execute active tab of (window id wid) javascript js
end tell
end run"#;

#[cfg(target_os = "macos")]
const SAFARI_EXEC_SCRIPT: &str = r#"on run argv
set wid to (item 1 of argv) as integer
set js to item 2 of argv
tell application "Safari"
return do JavaScript js in current tab of (window id wid)
end tell
end run"#;

#[cfg(target_os = "macos")]
fn logical_bounds(hwnd: isize) -> Option<(i32, i32, i32, i32)> {
    let (l, t, r, b) = crate::macos_win::frame_rect(hwnd)?;
    let s = crate::macos_win::main_scale().max(1.0);
    Some((
        (l as f64 / s).round() as i32,
        (t as f64 / s).round() as i32,
        (r as f64 / s).round() as i32,
        (b as f64 / s).round() as i32,
    ))
}

#[cfg(target_os = "macos")]
fn find_chrome_window(hwnd: isize) -> Option<i64> {
    let (l, t, r, b) = logical_bounds(hwnd)?;
    let args = [l.to_string(), t.to_string(), r.to_string(), b.to_string()];
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = run_osascript(CHROME_FIND_SCRIPT, &refs).ok()?;
    if out == "none" || out.is_empty() {
        return None;
    }
    parse_window_id(&out)
}

/// Window id from a find script's output: "none" -> None, otherwise the leading integer
/// (tolerates a trailing separator/URL, e.g. "123<TAB>https://..." or "123tabhttps://...").
fn parse_window_id(out: &str) -> Option<i64> {
    let s = out.trim();
    if s.is_empty() || s == "none" {
        return None;
    }
    let digits: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse::<i64>().ok().filter(|id| *id > 0)
}

#[cfg(target_os = "macos")]
fn find_safari_window(hwnd: isize) -> Option<i64> {
    let (l, t, r, b) = logical_bounds(hwnd)?;
    let args = [l.to_string(), t.to_string(), r.to_string(), b.to_string()];
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = run_osascript(SAFARI_FIND_SCRIPT, &refs).ok()?;
    if out == "none" || out.is_empty() {
        return None;
    }
    out.trim().parse::<i64>().ok()
}

#[cfg(target_os = "macos")]
fn exec_js(target: &JsTarget, js: &str) -> Result<String, String> {
    match target {
        JsTarget::Chrome { window_id } => {
            let id = window_id.to_string();
            run_osascript(CHROME_EXEC_SCRIPT, &[&id, js])
        }
        JsTarget::Safari { window_id } => {
            let id = window_id.to_string();
            run_osascript(SAFARI_EXEC_SCRIPT, &[&id, js])
        }
        JsTarget::Cdp { .. } => Err("CDP target needs async eval".into()),
    }
}

#[cfg(target_os = "macos")]
async fn exec_js_target(target: &JsTarget, js: &str) -> Result<String, String> {
    match target {
        JsTarget::Cdp { owner } => {
            // Evaluate in whatever window this sidekick is linked to.
            let hwnd = crate::cdp::web_link_status(owner).hwnd;
            match crate::cdp::eval_for_linked_window(owner, hwnd, js).await {
                Some(r) => r,
                None => Err("Sidekix Chrome link is gone.".into()),
            }
        }
        other => {
            let other = other.clone();
            let js = js.to_string();
            tokio::task::spawn_blocking(move || exec_js(&other, &js))
                .await
                .map_err(|e| e.to_string())?
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartedVia {
    Cdp,
    ChromeJs,
    SafariJs,
    OsWheel,
}

/// Start a hands-free glide on the target window. Routing: Sidekix Chrome (CDP) -> Chrome /
/// Chrome web app JS via Apple Events -> Safari JS via Apple Events -> OS pixel-scroll loop.
#[cfg(target_os = "macos")]
pub async fn start_routed(owner: &str, hwnd: isize, down: bool, px_per_sec: f64) -> Result<(String, StartedVia), String> {
    // Starting again replaces any earlier glide so speed never doubles.
    let _ = stop_all(owner).await;
    let title = crate::macos_win::title(hwnd);
    let js = start_js(down, px_per_sec);

    // 1) Sidekix Chrome over CDP.
    if crate::cdp::web_link_status(owner).linked && crate::cdp::web_link_status(owner).hwnd == hwnd {
        let target = JsTarget::Cdp { owner: owner.to_string() };
        match exec_js_target(&target, &js).await {
            Ok(out) if out.contains("started") => {
                js_active().push(target);
                return Ok((title, StartedVia::Cdp));
            }
            _ => {}
        }
    }

    // 2) Google Chrome / Chrome web apps through Apple Events JavaScript.
    let (_, proc_name) = crate::winctx::describe(hwnd);
    let chrome_id = {
        let h = hwnd;
        tokio::task::spawn_blocking(move || find_chrome_window(h)).await.ok().flatten()
    };
    if let Some(window_id) = chrome_id {
        let target = JsTarget::Chrome { window_id };
        match exec_js_target(&target, &js).await {
            Ok(out) if out.contains("started") => {
                js_active().push(target);
                return Ok((title, StartedVia::ChromeJs));
            }
            Ok(_) => {}
            Err(_) => {}
        }
    }

    // Safari / Safari web apps.
    let is_safari = proc_name.to_ascii_lowercase().contains("safari") || chrome_id.is_none();
    if is_safari {
        let safari_id = {
            let h = hwnd;
            tokio::task::spawn_blocking(move || find_safari_window(h)).await.ok().flatten()
        };
        if let Some(window_id) = safari_id {
            let target = JsTarget::Safari { window_id };
            if let Ok(out) = exec_js_target(&target, &js).await {
                if out.contains("started") {
                    js_active().push(target);
                    return Ok((title, StartedVia::SafariJs));
                }
            }
        }
    }

    // 3) Fallback: OS pixel scroll-wheel loop.
    start(hwnd, down, px_per_sec).map(|t| (t, StartedVia::OsWheel))
}

/// Stop the OS loop and every in-page JS glide Sidekix started. Returns true if anything was
/// scrolling.
#[cfg(target_os = "macos")]
pub async fn stop_all(owner: &str) -> bool {
    let mut was = stop();
    let targets: Vec<JsTarget> = js_active().drain(..).collect();
    let js = stop_js();
    for t in &targets {
        if exec_js_target(t, &js).await.is_ok() {
            was = true;
        } else {
            was = true;
        }
    }
    // Also stop a glide in the linked / Chrome / Safari window the sidekick is on, even if
    // Sidekix lost track of it (e.g. after a relaunch).
    if targets.is_empty() {
        let st = crate::cdp::web_link_status(owner);
        if st.linked {
            let t = JsTarget::Cdp { owner: owner.to_string() };
            if let Ok(out) = exec_js_target(&t, &js).await {
                if out.contains("\"stopped\":true") {
                    was = true;
                }
            }
        }
    }
    was
}

#[cfg(target_os = "macos")]
pub async fn stop_routed(owner: &str, hwnd: isize) -> bool {
    let mut was = stop_all(owner).await;
    let js = stop_js();
    // Best effort: stop a glide in the current target window too.
    if let Some(window_id) = {
        let h = hwnd;
        tokio::task::spawn_blocking(move || find_chrome_window(h)).await.ok().flatten()
    } {
        if let Ok(out) = exec_js_target(&JsTarget::Chrome { window_id }, &js).await {
            if out.contains("\"stopped\":true") {
                was = true;
            }
        }
    } else if let Some(window_id) = {
        let h = hwnd;
        tokio::task::spawn_blocking(move || find_safari_window(h)).await.ok().flatten()
    } {
        if let Ok(out) = exec_js_target(&JsTarget::Safari { window_id }, &js).await {
            if out.contains("\"stopped\":true") {
                was = true;
            }
        }
    }
    was
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_plain_scroll_requests() {
        for s in [
            "scroll this page",
            "Scroll this page",
            "scroll this page.",
            "Can you scroll this page?",
            "please scroll down",
            "auto scroll",
            "auto-scroll",
            "start scrolling",
            "scroll",
        ] {
            assert_eq!(match_scroll(s), Some(ScrollCommand::Start { down: true }), "{s}");
        }
        assert_eq!(match_scroll("scroll up"), Some(ScrollCommand::Start { down: false }));
    }

    #[test]
    fn matches_stuck_window_prompts() {
        let p = "I've stuck you to a window on my screen. Here is its live content. Answer my question using it; if my question isn't about these windows, just answer normally.\n\n--- Window 1 of 1: \"X\" (X)\n[No readable text; the attached picture shows this window.]\n\nMy question: scroll this page";
        assert_eq!(match_scroll(p), Some(ScrollCommand::Start { down: true }));
        let p2 = "This is a screenshot of the window I'm using right now.\nWindow title: Grok Bot\nApp: Grok Bot\n\nMy question about it: scroll this page\nAnswer that, using what's on screen.";
        assert_eq!(match_scroll(p2), Some(ScrollCommand::Start { down: true }));
        let p3 = "I've stuck you to a window on my screen.\n\nMy question: pause scroll";
        assert_eq!(match_scroll(p3), Some(ScrollCommand::Stop));
    }

    #[test]
    fn matches_stop_requests() {
        for s in ["pause scroll", "pause the auto scroll", "stop scrolling", "Pause scroll."] {
            assert_eq!(match_scroll(s), Some(ScrollCommand::Stop), "{s}");
        }
        assert!(is_bare_stop("stop"));
        assert!(!is_bare_stop("stop scrolling"));
    }

    #[test]
    fn leaves_other_requests_alone() {
        for s in [
            "pull up x and auto scroll",
            "scroll to the bottom and click subscribe",
            "what does scroll mean",
            "play drake",
            "how do i scroll on my mac",
            "scroll down to the comments and read them",
        ] {
            assert_eq!(match_scroll(s), None, "{s}");
        }
    }

    #[test]
    fn start_js_has_smooth_glide_pieces() {
        let js = start_js(true, 90.0);
        assert!(js.contains("requestAnimationFrame"));
        assert!(js.contains("Math.min((now - state.last) / 1000, 0.1)"));
        assert!(js.contains("var speed = 90"));
        assert!(js.contains("dir = 1"));
        assert!(js.contains("prev.stop()"));
        assert!(js.contains("__sidekixAutoScroll"));
        let up = start_js(false, 120.0);
        assert!(up.contains("dir = -1"));
        assert!(up.contains("var speed = 120"));
    }

    #[test]
    fn stop_js_stops_existing_glide() {
        let js = stop_js();
        assert!(js.contains("s.stop()"));
        assert!(js.contains("__sidekixAutoScrollStop"));
    }

    #[test]
    fn chrome_find_script_does_not_use_tab_constant_inside_tell() {
        // "tab" inside tell application "Google Chrome" is Chrome's tab class and prints "tab".
        assert!(!CHROME_FIND_SCRIPT.contains("& tab &"));
        assert!(CHROME_FIND_SCRIPT.contains("return (id of w) as text"));
    }

    #[test]
    fn parses_chrome_find_output_window_id() {
        assert_eq!(parse_window_id("673058026"), Some(673058026));
        assert_eq!(parse_window_id("673058026\n"), Some(673058026));
        // What the old script actually printed from inside Chrome's tell block.
        assert_eq!(parse_window_id("673058026tabhttps://x.com/home"), Some(673058026));
        assert_eq!(parse_window_id("673058026\thttps://x.com/home"), Some(673058026));
        assert_eq!(parse_window_id("none"), None);
        assert_eq!(parse_window_id(""), None);
    }

    #[test]
    fn reads_speed_from_about_me() {
        let about = "When I ask to scroll a webpage, use a continuous smooth glide at 90 pixels per second. Do not jump and pause.";
        assert_eq!(speed_from_about_me(about), 90.0);
        assert_eq!(speed_from_about_me("scroll at 120 pixels per second"), 120.0);
        assert_eq!(speed_from_about_me("nothing here"), 90.0);
    }
}
