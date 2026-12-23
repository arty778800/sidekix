//! v0.9.1 "Snap to window": drop a companion next to an app window and it suckers onto that
//! window's edge, follows it as it moves or resizes, and keeps the window as live context.
//! "Context chain": more windows can be added (Shift-drop or "+ Add window"); their text all
//! goes into the companion's context, oldest dropped first (the page trims the token budget).
//!
//! One thread polls the anchor window's frame (about 60 times a second, only while latched) and
//! moves the companion with it. It also watches every window in the chain: a closed window is
//! reported ("latch-gone", "latch-lost") and a title change ("latch-title") makes the page
//! re-read that window's content.
//!
//! Meld: once stuck, the companion melts into the window. A transparent, click-through overlay
//! window ("meld", MeldView.tsx) is laid exactly over the window's frame, kept just above it in
//! the z-order, and draws a goo rim in the companion's colours along the border. The companion
//! window itself shrinks to a small blob head with peeking eyes on the edge (still draggable:
//! pulling it out un-melds and lets go).
//!
//! v0.9.3 stacking: with a companion melded in, drag any other window (by its title bar) onto the
//! melded window and drop it. A WinEvent hook (EVENT_SYSTEM_MOVESIZESTART/END, plus
//! EVENT_OBJECT_LOCATIONCHANGE while that move is in progress) notices the drop; the window
//! joins the chain and snaps into a cascaded stack behind the anchor, the goo rim grows to wrap
//! the whole stack, and drag it back out to take it out of the chain.

use crate::{overlay, winctx};
use serde::{Deserialize, Serialize};
use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::thread;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

/// Must match companion.ts: the drawn companion's centre in the window (CSS px).
const CENTER_Y: f64 = 96.0;
/// The meld head sits this far (CSS px, before companion zoom) above the companion's foot.
const HEAD_UP: f64 = 38.0;
/// How far inside the window's border the head's centre rides (CSS px).
const HEAD_INSET: f64 = 14.0;
/// Room kept above and below the head along the edge (CSS px).
const HEAD_ROOM: f64 = 44.0;
/// How far (CSS px) from a window's left or right edge a drop still latches.
const REACH: f64 = 120.0;
/// Most text read from one window, in characters.
const MAX_TEXT: usize = 60_000;
/// Below this many characters of text, a picture of the window goes along too.
const PICTURE_BELOW: usize = 300;
/// Cascade step between stacked windows (CSS px).
const STACK_STEP: f64 = 30.0;
/// A dropped window joins the stack when this share of it overlaps the stack (or the cursor is
/// inside the stack at the drop).
const STACK_OVERLAP: f64 = 0.35;

/// Windows stacked behind the anchor, oldest first.
/// The window the user is moving right now (0: none) and whether it is over the stack.
static MOVING: AtomicIsize = AtomicIsize::new(0);
static GULPS: AtomicU64 = AtomicU64::new(0);
static APP: OnceLock<AppHandle> = OnceLock::new();
/// The anchor's outer rect when the stack was last laid out.
/// v0.9.5: window melding on or off (Settings). Off: dropping a companion next to a window does nothing.
pub static MELD_ON: AtomicBool = AtomicBool::new(true);

pub fn set_meld_enabled(on: bool) {
    MELD_ON.store(on, Ordering::SeqCst);
}

/// Can this system meld windows at all? Windows, macOS, or Linux on X11.
pub fn meld_supported() -> bool {
    #[cfg(any(windows, target_os = "macos"))]
    {
        true
    }
    #[cfg(target_os = "linux")]
    {
        crate::x11::available()
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        false
    }
}

fn meld_allowed() -> bool {
    MELD_ON.load(Ordering::SeqCst) && meld_supported()
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Left,
    Right,
}

struct Latch {
    anchor: isize,
    side: Side,
    /// Where along the edge (0 top, 1 bottom) the companion sits.
    frac: f64,
    /// The user is dragging the companion: don't follow.
    hold: bool,
    /// Every window in the chain with the title last seen.
    watch: Vec<(isize, String)>,
    preview: Option<overlay::Rect>,
}

static STARTED: AtomicBool = AtomicBool::new(false);
/// The meld overlay's HWND (0: not created yet), and a counter so a late hide never hides a
/// newer meld.
static MELD_SEQ: AtomicU64 = AtomicU64::new(0);

/// What the meld overlay draws.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeldState {
    side: Side,
    frac: f64,
    /// "in": flow into the border; "out": pull back into the head.
    phase: &'static str,
    /// Wait this long (ms) before flowing in, so the squish plays first.
    delay: u32,
    /// The companion's colours: body, highlight, glow (CSS colours).
    palette: serde_json::Value,
    seq: u64,
    /// v0.9.3: a window is being dragged over the stack (the rim lights up).
    hover: bool,
    /// v0.9.3: bumps each time a window joins the stack (the rim gulps).
    gulp: u64,
}

// ---------------------------------------------------------------------------
// Full parity: every companion ("main" and each spawned "buddy-N") melds independently.
// The meld state that used to be one global slot is kept per owner window label. The
// existing code keeps using STATE / STACK / MELD / ...; those names now resolve to the
// current owner (thread-local), so main's behaviour is unchanged and each buddy gets its
// own latch, stack, overlay ("meld" for main, "meld-buddy-N" for a buddy) and events.
// ---------------------------------------------------------------------------

struct OwnerMeld {
    latch: Latch,
    stack: Vec<isize>,
    meld: Option<MeldState>,
    ov_shown: bool,
    last_anchor: Option<(i32, i32, i32, i32)>,
    last_rect: Option<(i32, i32, i32, i32)>,
    meld_hwnd: isize,
    hover: bool,
}

impl OwnerMeld {
    fn new() -> Self {
        OwnerMeld {
            latch: Latch { anchor: 0, side: Side::Right, frac: 0.5, hold: false, watch: Vec::new(), preview: None },
            stack: Vec::new(),
            meld: None,
            ov_shown: false,
            last_anchor: None,
            last_rect: None,
            meld_hwnd: 0,
            hover: false,
        }
    }
}

static OWNERS: Mutex<std::collections::BTreeMap<String, OwnerMeld>> = Mutex::new(std::collections::BTreeMap::new());

std::thread_local! {
    static CURRENT_OWNER: std::cell::RefCell<String> = std::cell::RefCell::new(String::from("main"));
}

fn cur() -> String {
    CURRENT_OWNER.with(|o| o.borrow().clone())
}

fn set_cur(owner: &str) {
    CURRENT_OWNER.with(|o| *o.borrow_mut() = owner.to_string());
}

/// Run `f` as `owner`, then restore the previous owner.
fn with_owner<R>(owner: &str, f: impl FnOnce() -> R) -> R {
    let prev = cur();
    set_cur(owner);
    let out = f();
    set_cur(&prev);
    out
}

/// The companion that owns a calling window: a buddy or its chat map to the buddy, else main.
fn owner_of_window(label: &str) -> String {
    if crate::buddies::is_buddy(label) {
        label.to_string()
    } else if crate::buddies::is_buddy_chat(label) {
        format!("buddy-{}", label.trim_start_matches(crate::buddies::CHAT_PREFIX))
    } else {
        "main".to_string()
    }
}

/// The meld overlay window label for an owner.
fn overlay_label(owner: &str) -> String {
    if owner == "main" {
        "meld".to_string()
    } else {
        format!("meld-{owner}")
    }
}

/// Where an owner's latch events go: the companion window itself.
fn emit_owner<S: Serialize + Clone>(app: &AppHandle, event: &str, payload: S) {
    let owner = cur();
    let _ = app.emit_to(owner.as_str(), event, payload);
}

fn owner_labels() -> Vec<String> {
    let mut labels: Vec<String> = OWNERS.lock().map(|m| m.keys().cloned().collect()).unwrap_or_default();
    if !labels.iter().any(|l| l == "main") {
        labels.insert(0, "main".to_string());
    }
    labels
}

/// Is `hwnd` the anchor or in the stack of a different companion?
fn claimed_by_other(owner: &str, hwnd: isize) -> bool {
    OWNERS
        .lock()
        .map(|m| {
            m.iter().any(|(k, o)| k != owner && (o.latch.anchor == hwnd || o.stack.contains(&hwnd)))
        })
        .unwrap_or(false)
}

fn with_slot<R>(f: impl FnOnce(&mut OwnerMeld) -> R) -> Option<R> {
    let key = cur();
    let mut map = OWNERS.lock().ok()?;
    Some(f(map.entry(key).or_insert_with(OwnerMeld::new)))
}

macro_rules! field_cell {
    ($cell:ident, $guard:ident, $field:ident, $ty:ty) => {
        struct $cell;
        struct $guard<'a> {
            map: std::sync::MutexGuard<'a, std::collections::BTreeMap<String, OwnerMeld>>,
            key: String,
        }
        impl std::ops::Deref for $guard<'_> {
            type Target = $ty;
            fn deref(&self) -> &$ty {
                &self.map.get(&self.key).expect("owner slot").$field
            }
        }
        impl std::ops::DerefMut for $guard<'_> {
            fn deref_mut(&mut self) -> &mut $ty {
                &mut self.map.get_mut(&self.key).expect("owner slot").$field
            }
        }
        impl $cell {
            fn lock(&self) -> Result<$guard<'static>, ()> {
                let key = cur();
                let mut map = OWNERS.lock().map_err(|_| ())?;
                map.entry(key.clone()).or_insert_with(OwnerMeld::new);
                // The guard holds the map lock; the key selects this owner's field.
                let guard = $guard { map, key };
                let guard: $guard<'static> = unsafe { std::mem::transmute(guard) };
                Ok(guard)
            }
        }
    };
}

field_cell!(LatchCell, LatchGuard, latch, Latch);
field_cell!(StackCell, StackGuard, stack, Vec<isize>);
field_cell!(MeldCell, MeldGuard, meld, Option<MeldState>);
field_cell!(LastAnchorCell, LastAnchorGuard, last_anchor, Option<(i32, i32, i32, i32)>);
field_cell!(LastRectCell, LastRectGuard, last_rect, Option<(i32, i32, i32, i32)>);

static STATE: LatchCell = LatchCell;
static STACK: StackCell = StackCell;
static MELD: MeldCell = MeldCell;
static LAST_ANCHOR: LastAnchorCell = LastAnchorCell;
static LAST_MELD_RECT: LastRectCell = LastRectCell;

macro_rules! flag_cell {
    ($cell:ident, $field:ident, $ty:ty) => {
        struct $cell;
        impl $cell {
            fn load(&self, _o: Ordering) -> $ty {
                with_slot(|s| s.$field).unwrap_or_default()
            }
            fn store(&self, v: $ty, _o: Ordering) {
                with_slot(|s| s.$field = v);
            }
            fn swap(&self, v: $ty, _o: Ordering) -> $ty {
                with_slot(|s| std::mem::replace(&mut s.$field, v)).unwrap_or_default()
            }
        }
    };
}
flag_cell!(ShownCell, ov_shown, bool);
flag_cell!(HoverCell, hover, bool);
flag_cell!(HwndCell, meld_hwnd, isize);
static OV_SHOWN: ShownCell = ShownCell;
static HOVER: HoverCell = HoverCell;
static MELD_HWND: HwndCell = HwndCell;

/// A spawned companion went away: un-meld it and close its meld overlay.
pub fn forget_owner(app: &AppHandle, owner: &str) {
    if owner == "main" {
        return;
    }
    with_owner(owner, || {
        if let Ok(mut st) = STATE.lock() {
            st.anchor = 0;
            st.hold = false;
            st.watch.clear();
        }
        if let Ok(mut stack) = STACK.lock() {
            stack.clear();
        }
        if let Ok(mut meld) = MELD.lock() {
            *meld = None;
        }
    });
    if let Some(overlay) = app.get_webview_window(&overlay_label(owner)) {
        let _ = overlay.destroy();
    }
    if let Ok(mut map) = OWNERS.lock() {
        map.remove(owner);
    }
    let app_cdp = app.clone();
    let owner_cdp = owner.to_string();
    tauri::async_runtime::spawn(async move {
        crate::cdp::unbind_owner(Some(&app_cdp), &owner_cdp).await;
    });
}

/// Where the head is drawn inside the companion window, CSS px.
#[derive(Clone, Serialize)]
pub struct HeadPoint {
    x: f64,
    y: f64,
}

fn head_point() -> (f64, f64) {
    let (fx, fy) = crate::layout::WindowMode::Orb.orb_center();
    (fx, fy - HEAD_UP * crate::layout::zoom())
}

fn set_meld_phase(app: &AppHandle, phase: &'static str, delay: u32) {
    let state = {
        let Ok(mut guard) = MELD.lock() else { return };
        let Some(state) = guard.as_mut() else { return };
        state.phase = phase;
        state.delay = delay;
        state.seq = MELD_SEQ.fetch_add(1, Ordering::SeqCst) + 1;
        state.clone()
    };
    let _ = app.emit_to(overlay_label(&cur()).as_str(), "meld-state", state);
}

/// Change the meld state without restarting the flow-in delay, and tell the overlay.
fn update_meld(app: &AppHandle, change: impl FnOnce(&mut MeldState)) {
    let state = {
        let Ok(mut guard) = MELD.lock() else { return };
        let Some(state) = guard.as_mut() else { return };
        change(state);
        state.delay = 0;
        state.seq = MELD_SEQ.fetch_add(1, Ordering::SeqCst) + 1;
        state.clone()
    };
    let _ = app.emit_to(overlay_label(&cur()).as_str(), "meld-state", state);
}

/// The meld overlay page asks for the state once it has loaded.
#[tauri::command]
pub fn meld_current(window: WebviewWindow) -> Option<MeldState> {
    let label = window.label().to_string();
    let owner = if label == "meld" { "main".to_string() } else { label.strip_prefix("meld-").unwrap_or("main").to_string() };
    set_cur(&owner);
    MELD.lock().ok().and_then(|guard| guard.clone())
}

/// Whether the companion is stuck to (melded with) a window.
/// Whether a given companion ("main" or "buddy-N") is melded to a window.
pub fn is_latched_owner(owner: &str) -> bool {
    with_owner(owner, is_latched)
}

pub fn is_latched() -> bool {
    STATE.lock().map(|st| st.anchor != 0).unwrap_or(false)
}

/// Windows in the active melded work area: anchor first (index 0), followed by stacked windows
/// behind it (indices 1..), filtered to windows that still exist. Empty when not melded.
pub fn anchor_for(owner: &str) -> isize {
    with_owner(owner, || STATE.lock().map(|st| st.anchor).unwrap_or(0))
}

pub fn meld_work_area_for(owner: &str) -> Vec<isize> {
    with_owner(owner, || {
        let (anchor, stack) = with_slot(|slot| (slot.latch.anchor, slot.stack.clone()))
            .unwrap_or((0, Vec::new()));
        if anchor == 0 || !winctx::exists(anchor) {
            return Vec::new();
        }
        let mut out = vec![anchor];
        for h in stack {
            if h != anchor && winctx::exists(h) && !out.contains(&h) {
                out.push(h);
            }
        }
        out
    })
}

pub fn meld_work_area() -> Vec<isize> {
    meld_work_area_for(&cur())
}

fn ensure_meld(app: &AppHandle) -> Result<(), String> {
    if app.get_webview_window(&overlay_label(&cur())).is_some() {
        return Ok(());
    }
    let window = WebviewWindowBuilder::new(app, &overlay_label(&cur()), WebviewUrl::default())
        .title("Sidekix meld")
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(false)
        .resizable(false)
        .skip_taskbar(true)
        .focused(false)
        .focusable(false)
        .visible(false)
        .inner_size(16.0, 16.0)
        .background_color(tauri::window::Color(0, 0, 0, 0))
        .build()
        .map_err(|err| format!("Could not open the meld overlay: {err}"))?;
    let _ = window.set_ignore_cursor_events(true);
    #[cfg(windows)]
    if let Ok(hwnd) = window.hwnd() {
        MELD_HWND.store(hwnd.0 as isize, Ordering::SeqCst);
    }
    #[cfg(target_os = "macos")]
    if let Ok(ns) = window.ns_window() {
        let ptr = ns as usize;
        let _ = window.run_on_main_thread(move || crate::macos_win::configure_meld_window(ptr));
    }
    Ok(())
}

/// Lay the overlay exactly over the anchor's frame, just above it in the z-order (not topmost,
/// so windows in front of the anchor stay in front of the goo too). Hidden while minimized.

/// Show or hide the overlay through Tauri (so WebView2 knows it is visible), only on change.
fn overlay_visible(app: &AppHandle, show: bool) {
    if OV_SHOWN.swap(show, Ordering::SeqCst) == show {
        return;
    }
    if let Some(window) = app.get_webview_window(&overlay_label(&cur())) {
        if show {
            let _ = window.show();
            let _ = window.set_ignore_cursor_events(true);
            #[cfg(target_os = "macos")]
            if let Ok(ns) = window.ns_window() {
                let ptr = ns as usize;
                let _ = window.run_on_main_thread(move || crate::macos_win::configure_meld_window(ptr));
            }
        } else {
            let _ = window.hide();
        }
    }
}

#[cfg(windows)]
fn follow_overlay(app: &AppHandle, anchor: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        GW_HWNDPREV, GetWindow, GetWindowRect, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOOWNERZORDER, SetWindowPos,
    };
    let raw = MELD_HWND.load(Ordering::SeqCst);
    if raw == 0 {
        return;
    }
    let overlay = HWND(raw as *mut core::ffi::c_void);
    let target = HWND(anchor as *mut core::ffi::c_void);
    unsafe {
        if !winctx::alive(anchor) {
            overlay_visible(app, false);
            return;
        }
        let Some((l, t, r, b)) = stack_bounds(anchor) else { return };
        let mut now = windows::Win32::Foundation::RECT::default();
        let _ = GetWindowRect(overlay, &mut now);
        let moved = (now.left, now.top, now.right, now.bottom) != (l, t, r, b);
        let prev = GetWindow(target, GW_HWNDPREV).unwrap_or_default();
        let z_ok = prev == overlay;
        if !moved && z_ok {
            overlay_visible(app, true);
            return;
        }
        // Insert after the window above the anchor = directly above the anchor.
        let after = if prev.0.is_null() || prev == overlay { None } else { Some(prev) };
        let mut flags = SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS;
        let insert = match after {
            Some(window) => Some(window),
            None if z_ok => {
                flags |= windows::Win32::UI::WindowsAndMessaging::SWP_NOZORDER;
                None
            }
            None => Some(windows::Win32::UI::WindowsAndMessaging::HWND_TOP),
        };
        let _ = SetWindowPos(overlay, insert, l, t, r - l, b - t, flags);
        if moved {
            // The head stays on the anchor's edge: where that is along the (maybe taller) stack.
            let (anchor_frac, anchor_frame) = match (STATE.lock(), winctx::frame_rect(anchor)) {
                (Ok(st), Some(frame)) => (st.frac, frame),
                _ => return,
            };
            let cy = head_cy(anchor_frame, anchor_frac, main_scale(app));
            let ov = ((cy - t as f64) / (b - t).max(1) as f64).clamp(0.02, 0.98);
            let differs = MELD.lock().ok().and_then(|g| g.as_ref().map(|m| (m.frac - ov).abs() > 0.002)).unwrap_or(false);
            if differs {
                update_meld(app, |m| m.frac = ov);
            }
        }
    }
    overlay_visible(app, true);
}

#[cfg(target_os = "linux")]
fn follow_overlay(app: &AppHandle, anchor: isize) {
    if !winctx::alive(anchor) {
        overlay_visible(app, false);
        return;
    }
    let Some((l, t, r, b)) = stack_bounds(anchor) else { return };
    if let Some(window) = app.get_webview_window(&overlay_label(&cur())) {
        let now = window.outer_position().ok().zip(window.outer_size().ok());
        let same = now.map(|(p, s)| (p.x, p.y, s.width as i32, s.height as i32) == (l, t, r - l, b - t)).unwrap_or(false);
        if !same {
            let _ = window.set_position(PhysicalPosition::new(l, t));
            let _ = window.set_size(tauri::PhysicalSize::new((r - l).max(1) as u32, (b - t).max(1) as u32));
            let (anchor_frac, anchor_frame) = match (STATE.lock(), winctx::frame_rect(anchor)) {
                (Ok(st), Some(frame)) => (st.frac, frame),
                _ => return,
            };
            let cy = head_cy(anchor_frame, anchor_frac, main_scale(app));
            let ov = ((cy - t as f64) / (b - t).max(1) as f64).clamp(0.02, 0.98);
            let differs = MELD.lock().ok().and_then(|g| g.as_ref().map(|m| (m.frac - ov).abs() > 0.002)).unwrap_or(false);
            if differs {
                update_meld(app, |m| m.frac = ov);
            }
        }
    }
    crate::x11::overlay_above(anchor);
    overlay_visible(app, true);
}

#[cfg(target_os = "macos")]
fn follow_overlay(app: &AppHandle, anchor: isize) {
    if !winctx::alive(anchor) {
        overlay_visible(app, false);
        return;
    }
    let stack = STACK.lock().map(|s| s.clone()).unwrap_or_default();
    if crate::macos_win::moving() == 0 && crate::macos_win::is_occluded(anchor, &stack) {
        overlay_visible(app, false);
        return;
    }
    let Some((l, t, r, b)) = stack_bounds(anchor) else { return };
    if let Some(window) = app.get_webview_window(&overlay_label(&cur())) {
        let changed = LAST_MELD_RECT
            .lock()
            .map(|mut last| {
                if *last == Some((l, t, r, b)) {
                    false
                } else {
                    *last = Some((l, t, r, b));
                    true
                }
            })
            .unwrap_or(true);
        if changed {
            let scale = window.scale_factor().unwrap_or_else(|_| crate::macos_win::main_scale());
            if let Ok(ns) = window.ns_window() {
                let ptr = ns as usize;
                let _ = window.run_on_main_thread(move || {
                    crate::macos_win::set_meld_frame(ptr, l, t, r, b, scale);
                });
            } else {
                let _ = window.set_position(PhysicalPosition::new(l, t));
                let _ = window.set_size(tauri::PhysicalSize::new((r - l).max(1) as u32, (b - t).max(1) as u32));
            }
            let (anchor_frac, anchor_frame) = match (STATE.lock(), winctx::frame_rect(anchor)) {
                (Ok(st), Some(frame)) => (st.frac, frame),
                _ => return,
            };
            let cy = head_cy(anchor_frame, anchor_frac, main_scale(app));
            let ov = ((cy - t as f64) / (b - t).max(1) as f64).clamp(0.02, 0.98);
            let differs = MELD.lock().ok().and_then(|g| g.as_ref().map(|m| (m.frac - ov).abs() > 0.002)).unwrap_or(false);
            if differs {
                update_meld(app, |m| m.frac = ov);
            }
        }
    }
    overlay_visible(app, true);
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn follow_overlay(_app: &AppHandle, _anchor: isize) {}

fn hide_overlay_later(app: &AppHandle) {
    let seq = MELD_SEQ.load(Ordering::SeqCst);
    let owner = cur();
    let app = app.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(800));
        with_owner(&owner, || {
            let anchor = STATE.lock().map(|st| st.anchor).unwrap_or(0);
            if anchor == 0 && MELD_SEQ.load(Ordering::SeqCst) == seq {
                overlay_visible(&app, false);
            }
        });
    });
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Probe {
    hwnd: isize,
    side: Side,
    frac: f64,
    title: String,
    process: String,
    /// Shift or Ctrl was held at the drop: add to the chain instead of starting a new one.
    add: bool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowRead {
    hwnd: isize,
    title: String,
    process: String,
    url: Option<String>,
    text: String,
    image_data_url: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Target {
    hwnd: isize,
    title: String,
    process: String,
}

#[derive(Clone, Serialize)]
struct TitleChange {
    hwnd: isize,
    title: String,
}

fn modifier_held() -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_LSHIFT, VK_SHIFT};
        unsafe {
            GetAsyncKeyState(VK_LSHIFT.0 as i32) < 0
                || GetAsyncKeyState(VK_SHIFT.0 as i32) < 0
                || GetAsyncKeyState(VK_CONTROL.0 as i32) < 0
        }
    }
    #[cfg(target_os = "linux")]
    {
        crate::x11::shift_or_ctrl()
    }
    #[cfg(target_os = "macos")]
    {
        crate::macos_win::shift_or_ctrl()
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        false
    }
}

/// The companion's centre on screen, physical pixels, and the DPI scale.
fn companion_center(window: &WebviewWindow) -> Option<(i32, i32, f64)> {
    let pos = window.outer_position().ok()?;
    let size = window.outer_size().ok()?;
    let scale = window.scale_factor().ok()?;
    Some((pos.x + size.width as i32 / 2, pos.y + (CENTER_Y * scale) as i32, scale))
}

/// The window whose left or right edge the companion is near, front-most first. A window the
/// companion sits in the middle of hides anything behind it.
fn find(window: &WebviewWindow) -> Option<(isize, overlay::Rect, Side, f64)> {
    let (cx, cy, s) = companion_center(window)?;
    let reach = (REACH * s) as i32;
    let pad = (24.0 * s) as i32;
    let owner = cur();
    for (hwnd, rect) in winctx::app_windows() {
        // Another companion is already melded to this window: leave it alone.
        if claimed_by_other(&owner, hwnd) {
            continue;
        }
        let (l, t, r, b) = rect;
        if cy < t - pad || cy > b + pad {
            continue;
        }
        let dl = (cx - l).abs();
        let dr = (cx - r).abs();
        if dl.min(dr) <= reach && cx > l - reach && cx < r + reach {
            let side = if dl < dr { Side::Left } else { Side::Right };
            let frac = ((cy - t) as f64 / (b - t).max(1) as f64).clamp(0.06, 0.94);
            return Some((hwnd, rect, side, frac));
        }
        if cx > l && cx < r {
            return None;
        }
    }
    None
}

/// Which window a drop here would latch onto. With preview, outline it (drag hover).
#[tauri::command]
pub fn latch_probe(window: WebviewWindow, preview: bool) -> Option<Probe> {
    set_cur(&owner_of_window(window.label()));
    if !meld_allowed() {
        preview_off();
        return None;
    }
    let hit = find(&window);
    if preview {
        let mut st = STATE.lock().ok()?;
        match &hit {
            Some((_, rect, _, _)) => {
                if st.preview != Some(*rect) {
                    overlay::outline_show(*rect);
                    st.preview = Some(*rect);
                }
            }
            None => {
                if st.preview.take().is_some() {
                    overlay::outline_hide();
                }
            }
        }
    }
    let (hwnd, _, side, frac) = hit?;
    let (title, process) = winctx::describe(hwnd);
    Some(Probe { hwnd, side, frac, title, process, add: modifier_held() })
}

/// Drop the hover outline.
#[tauri::command]
pub fn latch_preview_off(window: WebviewWindow) {
    set_cur(&owner_of_window(window.label()));
    preview_off();
}

fn preview_off() {
    if let Ok(mut st) = STATE.lock() {
        if st.preview.take().is_some() {
            overlay::outline_hide();
        }
    }
}

/// Sucker onto a window's edge, melt into its border, and follow it from now on. Async so that
/// creating the overlay window never blocks the main thread.
#[tauri::command]
pub async fn latch_attach(
    app: AppHandle,
    hwnd: isize,
    side: Side,
    frac: f64,
    palette: Option<serde_json::Value>,
    window: WebviewWindow,
) -> Result<HeadPoint, String> {
    let owner = owner_of_window(window.label());
    set_cur(&owner);
    if claimed_by_other(&owner, hwnd) {
        return Err("Another companion is already melded to that window.".into());
    }
    if !meld_allowed() {
        return Err("Window melding is turned off or not supported on this system.".into());
    }
    if !winctx::alive(hwnd) {
        return Err("That window is gone.".into());
    }
    let frac = frac.clamp(0.06, 0.94);
    let win_title = winctx::title(hwnd);
    let had_preview = attach_slot_state(&owner, hwnd, side, frac, win_title, palette)
        .ok_or_else(|| "Meld state is unavailable.".to_string())?;
    if had_preview {
        overlay::outline_hide();
    }
    ensure_meld(&app)?;
    ensure_thread(&app);
    place(&app);
    follow_overlay(&app, hwnd);
    set_meld_phase(&app, "in", 320);
    let app_cdp = app.clone();
    let owner_cdp = owner.clone();
    tauri::async_runtime::spawn(async move {
        crate::cdp::try_bind_on_meld(Some(&app_cdp), &owner_cdp, hwnd).await;
    });
    let (x, y) = head_point();
    Ok(HeadPoint { x, y })
}

/// Let go of every window.
#[tauri::command]
pub fn latch_detach(app: AppHandle, window: WebviewWindow) {
    let owner = owner_of_window(window.label());
    set_cur(&owner);
    set_meld_phase(&app, "out", 0);
    hide_overlay_later(&app);
    if detach_slot_state(&owner) {
        overlay::outline_hide();
    }
    let app_cdp = app.clone();
    tauri::async_runtime::spawn(async move {
        crate::cdp::unbind_owner(Some(&app_cdp), &owner).await;
    });
}

/// While the user drags the companion, stop following.
#[tauri::command]
pub fn latch_hold(app: AppHandle, window: WebviewWindow, hold: bool) {
    set_cur(&owner_of_window(window.label()));
    let was = STATE.lock().map(|mut st| std::mem::replace(&mut st.hold, hold)).unwrap_or(false);
    if hold && !was {
        // Pulled out: the goo flows back into the companion.
        set_meld_phase(&app, "out", 0);
    }
}

/// The windows in the chain, so closes and title changes get reported.
fn attach_slot_state(
    owner: &str,
    hwnd: isize,
    side: Side,
    frac: f64,
    win_title: String,
    palette: Option<serde_json::Value>,
) -> Option<bool> {
    with_owner(owner, || {
        with_slot(|slot| {
            if slot.latch.anchor != hwnd {
                slot.stack.clear();
            }
            slot.latch.anchor = hwnd;
            slot.latch.side = side;
            slot.latch.frac = frac;
            slot.latch.hold = false;
            if !slot.latch.watch.iter().any(|(h, _)| *h == hwnd) {
                slot.latch.watch.push((hwnd, win_title));
            }
            let had_preview = slot.latch.preview.take().is_some();
            let palette = palette
                .or_else(|| slot.meld.as_ref().map(|state| state.palette.clone()))
                .unwrap_or(serde_json::Value::Null);
            slot.meld = Some(MeldState {
                side,
                frac,
                phase: "in",
                delay: 0,
                palette,
                seq: 0,
                hover: false,
                gulp: GULPS.load(Ordering::SeqCst),
            });
            had_preview
        })
    })
}

fn detach_slot_state(owner: &str) -> bool {
    with_owner(owner, || {
        with_slot(|slot| {
            slot.latch.anchor = 0;
            slot.latch.hold = false;
            slot.latch.watch.clear();
            slot.stack.clear();
            slot.latch.preview.take().is_some()
        })
        .unwrap_or(false)
    })
}

fn watch_slot_state(owner: &str, entries: Vec<(isize, String)>) {
    with_owner(owner, || {
        with_slot(|slot| {
            let keep: Vec<isize> = entries.iter().map(|(h, _)| *h).collect();
            slot.latch.watch = entries;
            slot.stack.retain(|h| keep.contains(h));
        });
    });
}

#[tauri::command]
pub fn latch_watch(app: AppHandle, window: WebviewWindow, hwnds: Vec<isize>) {
    let owner = owner_of_window(window.label());
    set_cur(&owner);
    let existing: Vec<(isize, String)> = with_slot(|slot| slot.latch.watch.clone()).unwrap_or_default();
    let entries: Vec<(isize, String)> = hwnds
        .into_iter()
        .map(|h| {
            let title = existing
                .iter()
                .find(|(o, _)| *o == h)
                .map(|(_, t)| t.clone())
                .unwrap_or_else(|| winctx::title(h));
            (h, title)
        })
        .collect();
    watch_slot_state(&owner, entries);
    ensure_thread(&app);
}

/// "+ Add window": the last window the user was in, or else the front-most app window, that is
/// not in the chain yet.
#[tauri::command]
pub fn latch_next_target(exclude: Vec<isize>) -> Option<Target> {
    let pick = winctx::last_target()
        .filter(|h| winctx::alive(*h) && !exclude.contains(h))
        .or_else(|| winctx::app_windows().into_iter().map(|(h, _)| h).find(|h| !exclude.contains(h)))?;
    let (title, process) = winctx::describe(pick);
    Some(Target { hwnd: pick, title, process })
}

/// Read a window for the chain: its text through UI Automation, and a picture when there is
/// little or no text (and window analysis is allowed in Settings).
#[tauri::command]
pub async fn latch_read(app: AppHandle, hwnd: isize) -> Result<WindowRead, String> {
    let allow_picture = crate::settings::load(&app).unwrap_or_default().allow_window_analysis;
    tauri::async_runtime::spawn_blocking(move || {
        if !winctx::exists(hwnd) {
            return Err("That window is gone.".to_string());
        }
        let (title, process) = winctx::describe(hwnd);
        let mut text = winctx::window_text(hwnd, MAX_TEXT).unwrap_or_default();
        if text.len() < PICTURE_BELOW {
            // Chromium builds its accessibility tree on the first UI Automation query: give it a
            // moment and read again before falling back to a picture.
            thread::sleep(Duration::from_millis(900));
            let again = winctx::window_text(hwnd, MAX_TEXT).unwrap_or_default();
            if again.len() > text.len() {
                text = again;
            }
        }
        let url = winctx::browser_url_of(hwnd);
        // v0.9.4: a PDF or Office window with little readable text: convert the file behind it
        // with MarkItDown instead (best effort).
        if text.len() < 800 {
            if let Some(doc) = crate::markitdown::doc_behind_window(&title, &process, url.as_deref()) {
                if let Ok(markdown) = crate::markitdown::convert(&doc) {
                    if markdown.len() > text.len() {
                        text = crate::markitdown::capped(markdown, MAX_TEXT).0;
                    }
                }
            }
        }
        let mut image_data_url = None;
        if text.len() < PICTURE_BELOW && allow_picture && winctx::alive(hwnd) {
            if let Ok(shot) = winctx::shoot(hwnd) {
                image_data_url = Some(shot.data_url);
            }
        }
        if text.is_empty() && image_data_url.is_none() {
            return Err(if allow_picture {
                "I couldn't read that window.".to_string()
            } else {
                "I couldn't read text from that window. Turn on \"Allow window analysis\" in Settings to send a picture instead.".to_string()
            });
        }
        Ok(WindowRead { hwnd, title, process, url, text, image_data_url })
    })
    .await
    .map_err(|err| format!("Reading the window stopped: {err}"))?
}

/// Screen y of the head's centre on the anchor's edge.
fn head_cy((_, t, _, b): (i32, i32, i32, i32), frac: f64, s: f64) -> f64 {
    let (tf, bf) = (t as f64, b as f64);
    let room = HEAD_ROOM * s;
    if bf - tf > room * 2.0 { (tf + frac * (bf - tf)).clamp(tf + room, bf - room) } else { (tf + bf) / 2.0 }
}

fn main_scale(app: &AppHandle) -> f64 {
    app.get_webview_window("main").and_then(|w| w.scale_factor().ok()).unwrap_or(1.0)
}

/// The anchor's frame grown to cover every stacked window: what the goo rim wraps.
fn stack_bounds(anchor: isize) -> Option<(i32, i32, i32, i32)> {
    let (mut l, mut t, mut r, mut b) = winctx::frame_rect(anchor)?;
    let stack = STACK.lock().map(|s| s.clone()).unwrap_or_default();
    for hwnd in stack {
        if !winctx::alive(hwnd) {
            continue;
        }
        if let Some((l2, t2, r2, b2)) = winctx::frame_rect(hwnd) {
            l = l.min(l2);
            t = t.min(t2);
            r = r.max(r2);
            b = b.max(b2);
        }
    }
    Some((l, t, r, b))
}

fn in_orb_mode_for(app: &AppHandle, owner: &str) -> bool {
    crate::buddies::window_mode(app, owner) == crate::layout::WindowMode::Orb
}

#[allow(dead_code)]
fn in_orb_mode(app: &AppHandle) -> bool {
    app.state::<crate::AppState>()
        .inner
        .lock()
        .map(|runtime| matches!(runtime.mode, crate::layout::WindowMode::Orb))
        .unwrap_or(false)
}

/// Put the companion on the anchor's edge. Only in orb mode (the chat and menu own the window).
fn place(app: &AppHandle) {
    let (anchor, side, frac, hold) = match STATE.lock() {
        Ok(st) => (st.anchor, st.side, st.frac, st.hold),
        Err(_) => return,
    };
    let owner = cur();
    // A companion only follows while collapsed (its chat and menu own the window when open).
    if anchor == 0 || hold || !in_orb_mode_for(app, &owner) || !winctx::alive(anchor) {
        return;
    }
    let Some(window) = app.get_webview_window(&owner) else { return };
    let Some((l, t, r, b)) = winctx::frame_rect(anchor) else { return };
    let (Ok(s), Ok(now)) = (window.scale_factor(), window.outer_position()) else { return };
    let (lf, rf) = (l as f64, r as f64);
    let cy = head_cy((l, t, r, b), frac, s);
    // The head rides just inside the border, melted into it.
    let cx = match side {
        Side::Right => rf - HEAD_INSET * s,
        Side::Left => lf + HEAD_INSET * s,
    };
    let (hx, hy) = head_point();
    let x = (cx - hx * s).round() as i32;
    let y = (cy - hy * s).round() as i32;
    if now.x != x || now.y != y {
        let _ = window.set_position(PhysicalPosition::new(x, y));
    }
}

fn ensure_thread(app: &AppHandle) {
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = APP.set(app.clone());
    #[cfg(windows)]
    stacking::start();
    let app = app.clone();
    thread::spawn(move || {
        let mut tick: u32 = 0;
        loop {
            let owners = owner_labels();
            let any_active = owners.iter().any(|o| {
                with_owner(o, || STATE.lock().map(|st| st.anchor != 0 || !st.watch.is_empty()).unwrap_or(false))
            });
            if !any_active {
                thread::sleep(Duration::from_millis(250));
                continue;
            }
            tick = tick.wrapping_add(1);
            // Window stacking moves are polled once per loop, then offered to every melded companion.
            #[cfg(target_os = "macos")]
            let mac_events = macstack::poll(tick);
            #[cfg(target_os = "linux")]
            let _ = tick;
            for owner in owners {
                with_owner(&owner, || owner_tick(&app, tick));
                #[cfg(target_os = "macos")]
                with_owner(&owner, || macstack::handle(&mac_events));
            }
            thread::sleep(Duration::from_millis(16));
        }
    });
}

/// One follow step for the current owner.
fn owner_tick(app: &AppHandle, tick: u32) {
            let (anchor, watch) = match STATE.lock() {
                Ok(st) => (st.anchor, st.watch.clone()),
                Err(_) => return,
            };
            if anchor == 0 && watch.is_empty() {
                return;
            }
            #[cfg(target_os = "linux")]
            xstack::tick(anchor, tick);
            if anchor != 0 && !MELD_ON.load(Ordering::SeqCst) {
                // Turned off in Settings: let go.
                if let Ok(mut st) = STATE.lock() {
                    st.anchor = 0;
                    st.watch.clear();
                }
                if let Ok(mut stack) = STACK.lock() {
                    stack.clear();
                }
                set_meld_phase(&app, "out", 0);
                hide_overlay_later(&app);
                let _ = emit_owner(app, "latch-lost", anchor);
                return;
            }
            if anchor != 0 && !winctx::exists(anchor) {
                if let Ok(mut st) = STATE.lock() {
                    if st.anchor == anchor {
                        st.anchor = 0;
                    }
                    st.watch.retain(|(h, _)| *h != anchor);
                }
                set_meld_phase(&app, "out", 0);
                hide_overlay_later(&app);
                let _ = emit_owner(app, "latch-lost", anchor);
                return;
            }
            place(&app);
            if anchor != 0 {
                #[cfg(windows)]
                stacking::keep_stacked(anchor, false);
                #[cfg(target_os = "linux")]
                xstack::keep_stacked(anchor, false);
                #[cfg(target_os = "macos")]
                macstack::keep_stacked(anchor, false);
                follow_overlay(&app, anchor);
            }
            // Titles and closes, about four times a second.
            if tick % 15 == 0 {
                for (hwnd, title) in watch {
                    if hwnd == anchor {
                        // checked above
                    } else if !winctx::exists(hwnd) {
                        if let Ok(mut st) = STATE.lock() {
                            st.watch.retain(|(h, _)| *h != hwnd);
                        }
                        if let Ok(mut stack) = STACK.lock() {
                            stack.retain(|h| *h != hwnd);
                        }
                        let _ = emit_owner(app, "latch-gone", hwnd);
                        return;
                    }
                    let now = winctx::title(hwnd);
                    if now != title && !now.is_empty() {
                        if let Ok(mut st) = STATE.lock() {
                            if let Some(entry) = st.watch.iter_mut().find(|(h, _)| *h == hwnd) {
                                entry.1 = now.clone();
                            }
                        }
                        let _ = emit_owner(app, "latch-title", TitleChange { hwnd, title: now });
                    }
                }
            }
}

/// v0.9.3: drag a window onto the melded window to stack it into the chain.
#[cfg(windows)]
mod stacking {
    use super::*;
    use windows::Win32::Foundation::{HWND, POINT, RECT};
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
    use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
    use windows::Win32::UI::WindowsAndMessaging::{
        EVENT_OBJECT_LOCATIONCHANGE, EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZESTART, GetCursorPos, GetMessageW,
        GetWindowRect, IsZoomed, MSG, SW_RESTORE, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOOWNERZORDER, SetWindowPos,
        ShowWindow, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
    };

    fn hwnd(raw: isize) -> HWND {
        HWND(raw as *mut core::ffi::c_void)
    }

    fn outer(raw: isize) -> Option<(i32, i32, i32, i32)> {
        let mut r = RECT::default();
        unsafe { GetWindowRect(hwnd(raw), &mut r).ok()? };
        Some((r.left, r.top, r.right, r.bottom))
    }

    /// One thread with a message loop for the two hooks.
    pub fn start() {
        thread::spawn(|| unsafe {
            let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
            let a = SetWinEventHook(EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZEEND, None, Some(on_movesize), 0, 0, flags);
            let b = SetWinEventHook(EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE, None, Some(on_location), 0, 0, flags);
            if a.0.is_null() || b.0.is_null() {
                eprintln!("Sidekix: window stacking hook failed.");
            }
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {}
        });
    }

    fn anchor() -> isize {
        STATE.lock().map(|st| if st.hold { 0 } else { st.anchor }).unwrap_or(0)
    }

    unsafe extern "system" fn on_movesize(
        _hook: HWINEVENTHOOK,
        event: u32,
        window: HWND,
        object: i32,
        _child: i32,
        _thread: u32,
        _time: u32,
    ) {
        if object != 0 || window.0.is_null() {
            return;
        }
        let raw = window.0 as isize;
        let anchor = anchor();
        if event == EVENT_SYSTEM_MOVESIZESTART {
            if anchor != 0 && raw != anchor && winctx::usable_target(raw) {
                MOVING.store(raw, Ordering::SeqCst);
            }
        } else if event == EVENT_SYSTEM_MOVESIZEEND && MOVING.swap(0, Ordering::SeqCst) == raw {
            set_hover(false);
            if anchor != 0 && raw != anchor {
                dropped(anchor, raw);
            }
        }
    }

    unsafe extern "system" fn on_location(
        _hook: HWINEVENTHOOK,
        _event: u32,
        window: HWND,
        object: i32,
        _child: i32,
        _thread: u32,
        _time: u32,
    ) {
        if object != 0 || window.0.is_null() {
            return;
        }
        let raw = window.0 as isize;
        if raw == 0 || MOVING.load(Ordering::SeqCst) != raw {
            return;
        }
        let anchor = anchor();
        if anchor != 0 {
            set_hover(over_stack(anchor, raw));
        }
    }

    fn set_hover(on: bool) {
        if HOVER.swap(on, Ordering::SeqCst) == on {
            return;
        }
        if let Some(app) = APP.get() {
            update_meld(app, |m| m.hover = on);
        }
    }

    /// The anchor plus every stacked window except `moving` (frames).
    fn zone(anchor: isize, moving: isize) -> Option<(i32, i32, i32, i32)> {
        let (mut l, mut t, mut r, mut b) = winctx::frame_rect(anchor)?;
        for h in STACK.lock().map(|s| s.clone()).unwrap_or_default() {
            if h == moving || !winctx::alive(h) {
                continue;
            }
            if let Some((l2, t2, r2, b2)) = winctx::frame_rect(h) {
                l = l.min(l2);
                t = t.min(t2);
                r = r.max(r2);
                b = b.max(b2);
            }
        }
        Some((l, t, r, b))
    }

    /// Is the moving window over the stack: the cursor inside it, or enough of the window on it.
    fn over_stack(anchor: isize, moving: isize) -> bool {
        let Some((l, t, r, b)) = zone(anchor, moving) else { return false };
        let mut p = POINT::default();
        if unsafe { GetCursorPos(&mut p) }.is_ok() && p.x >= l && p.x < r && p.y >= t && p.y < b {
            return true;
        }
        let Some((ml, mt, mr, mb)) = winctx::frame_rect(moving) else { return false };
        let iw = (mr.min(r) - ml.max(l)).max(0) as f64;
        let ih = (mb.min(b) - mt.max(t)).max(0) as f64;
        let area = ((mr - ml).max(1) as f64) * ((mb - mt).max(1) as f64);
        iw * ih / area >= STACK_OVERLAP
    }

    fn dropped(anchor: isize, raw: isize) {
        let Some(app) = APP.get() else { return };
        let stacked = STACK.lock().map(|s| s.contains(&raw)).unwrap_or(false);
        if claimed_by_other(&cur(), raw) {
            return;
        }
        if over_stack(anchor, raw) {
            if !stacked {
                if let Ok(mut stack) = STACK.lock() {
                    stack.push(raw);
                }
                // Into the chain (the page reads it and counts it), and a gulp on the rim.
                let (title, process) = winctx::describe(raw);
                let _ = emit_owner(app, "latch-stack-add", Target { hwnd: raw, title, process });
                let gulp = GULPS.fetch_add(1, Ordering::SeqCst) + 1;
                update_meld(app, |m| m.gulp = gulp);
            }
            // Let the move loop finish, then snap it into its slot.
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(60));
                keep_stacked(anchor, true);
            });
        } else if stacked {
            if let Ok(mut stack) = STACK.lock() {
                stack.retain(|h| *h != raw);
            }
            let _ = emit_owner(app, "latch-stack-remove", raw);
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(60));
                keep_stacked(anchor, true);
            });
        }
    }

    /// Lay the stacked windows out as a cascade behind the anchor, away from the companion's
    /// side and upward (downward near the top of the screen). Only when the anchor moved, or
    /// when `force`.
    pub fn keep_stacked(anchor: isize, force: bool) {
        let stack = STACK.lock().map(|s| s.clone()).unwrap_or_default();
        if stack.is_empty() {
            if let Ok(mut last) = LAST_ANCHOR.lock() {
                *last = None;
            }
            return;
        }
        let Some((l, t, r, b)) = outer(anchor) else { return };
        if !force {
            if let Ok(last) = LAST_ANCHOR.lock() {
                if *last == Some((l, t, r, b)) {
                    return;
                }
            }
        }
        if let Ok(mut last) = LAST_ANCHOR.lock() {
            *last = Some((l, t, r, b));
        }
        let side = STATE.lock().map(|st| st.side).unwrap_or(Side::Right);
        let s = APP.get().map(main_scale).unwrap_or(1.0);
        let step = (STACK_STEP * s).round() as i32;
        let n = stack.len() as i32;
        let dx = if side == Side::Right { -step } else { step };
        let top = unsafe {
            let monitor = MonitorFromWindow(hwnd(anchor), MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            if GetMonitorInfoW(monitor, &mut info).as_bool() { info.rcWork.top } else { 0 }
        };
        let dy = if t - step * n >= top - 8 { -step } else { step };
        let moving = MOVING.load(Ordering::SeqCst);
        let mut after = anchor;
        for (i, h) in stack.iter().enumerate() {
            let k = i as i32 + 1;
            if *h != moving && winctx::exists(*h) {
                unsafe {
                    if IsZoomed(hwnd(*h)).as_bool() {
                        let _ = ShowWindow(hwnd(*h), SW_RESTORE);
                    }
                    let _ = SetWindowPos(
                        hwnd(*h),
                        Some(hwnd(after)),
                        l + dx * k,
                        t + dy * k,
                        r - l,
                        b - t,
                        SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS,
                    );
                }
            }
            after = *h;
        }
    }
}

/// v0.9.5 Linux (X11): the same stacking as Windows, driven by polling window moves.
#[cfg(target_os = "linux")]
mod xstack {
    use super::*;
    use crate::x11;

    /// Find our meld overlay's X11 window (same process, titled "Sidekix meld").
    fn locate_overlay() {
        if MELD_HWND.load(Ordering::SeqCst) != 0 {
            return;
        }
        let pid = std::process::id();
        if let Some(id) = x11::find_own_window(pid, "Sidekix meld") {
            MELD_HWND.store(id, Ordering::SeqCst);
            x11::set_overlay(id as u32);
        }
    }

    fn anchor_now() -> isize {
        if !MELD_ON.load(Ordering::SeqCst) {
            return 0;
        }
        STATE.lock().map(|st| if st.hold { 0 } else { st.anchor }).unwrap_or(0)
    }

    fn set_hover(on: bool) {
        if HOVER.swap(on, Ordering::SeqCst) == on {
            return;
        }
        if let Some(app) = APP.get() {
            update_meld(app, |m| m.hover = on);
        }
    }

    fn zone(anchor: isize, moving: isize) -> Option<(i32, i32, i32, i32)> {
        let (mut l, mut t, mut r, mut b) = winctx::frame_rect(anchor)?;
        for h in STACK.lock().map(|s| s.clone()).unwrap_or_default() {
            if h == moving || !winctx::alive(h) {
                continue;
            }
            if let Some((l2, t2, r2, b2)) = winctx::frame_rect(h) {
                l = l.min(l2);
                t = t.min(t2);
                r = r.max(r2);
                b = b.max(b2);
            }
        }
        Some((l, t, r, b))
    }

    fn over_stack(anchor: isize, moving: isize) -> bool {
        let Some((l, t, r, b)) = zone(anchor, moving) else { return false };
        if let Some((cx, cy)) = x11::cursor() {
            if cx >= l && cx < r && cy >= t && cy < b {
                return true;
            }
        }
        let Some((ml, mt, mr, mb)) = winctx::frame_rect(moving) else { return false };
        let iw = (mr.min(r) - ml.max(l)).max(0) as f64;
        let ih = (mb.min(b) - mt.max(t)).max(0) as f64;
        let area = ((mr - ml).max(1) as f64) * ((mb - mt).max(1) as f64);
        iw * ih / area >= STACK_OVERLAP
    }

    fn dropped(anchor: isize, raw: isize) {
        let Some(app) = APP.get() else { return };
        let stacked = STACK.lock().map(|s| s.contains(&raw)).unwrap_or(false);
        if claimed_by_other(&cur(), raw) {
            return;
        }
        if over_stack(anchor, raw) {
            if !stacked {
                if let Ok(mut stack) = STACK.lock() {
                    stack.push(raw);
                }
                let (title, process) = winctx::describe(raw);
                let _ = emit_owner(app, "latch-stack-add", Target { hwnd: raw, title, process });
                let gulp = GULPS.fetch_add(1, Ordering::SeqCst) + 1;
                update_meld(app, |m| m.gulp = gulp);
            }
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(60));
                keep_stacked(anchor, true);
            });
        } else if stacked {
            if let Ok(mut stack) = STACK.lock() {
                stack.retain(|h| *h != raw);
            }
            let _ = emit_owner(app, "latch-stack-remove", raw);
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(60));
                keep_stacked(anchor, true);
            });
        }
    }

    pub fn keep_stacked(anchor: isize, force: bool) {
        let stack = STACK.lock().map(|s| s.clone()).unwrap_or_default();
        x11::set_stacked(stack.clone());
        if stack.is_empty() {
            if let Ok(mut last) = LAST_ANCHOR.lock() {
                *last = None;
            }
            return;
        }
        let Some((l, t, r, b)) = x11::frame_rect(anchor) else { return };
        if !force {
            if let Ok(last) = LAST_ANCHOR.lock() {
                if *last == Some((l, t, r, b)) {
                    return;
                }
            }
        }
        if let Ok(mut last) = LAST_ANCHOR.lock() {
            *last = Some((l, t, r, b));
        }
        let side = STATE.lock().map(|st| st.side).unwrap_or(Side::Right);
        let s = APP.get().map(main_scale).unwrap_or(1.0);
        let step = (STACK_STEP * s).round() as i32;
        let n = stack.len() as i32;
        let dx = if side == Side::Right { -step } else { step };
        let top = x11::work_area_top();
        let dy = if t - step * n >= top - 8 { -step } else { step };
        let moving = x11::moving();
        let mut after = anchor;
        for (i, h) in stack.iter().enumerate() {
            let k = i as i32 + 1;
            if *h != moving && winctx::exists(*h) {
                x11::place_window(*h, after, l + dx * k, t + dy * k, r + dx * k, b + dy * k);
            }
            after = *h;
        }
    }

    /// Called from the follow thread; polls moves every third tick.
    pub fn tick(anchor: isize, n: u32) {
        if n % 3 != 0 {
            return;
        }
        locate_overlay();
        let a = if anchor != 0 { anchor_now() } else { 0 };
        for event in x11::poll_moves(a) {
            match event {
                x11::MoveEvent::Moving(raw) => {
                    if a != 0 {
                        set_hover(over_stack(a, raw));
                    }
                }
                x11::MoveEvent::Ended(raw) => {
                    set_hover(false);
                    if a != 0 && raw != a {
                        dropped(a, raw);
                    }
                }
            }
        }
    }
}


/// macOS stacking: polls CGWindowList + mouse button state while melded to detect dragging
/// another window onto (or off) the melded anchor, then cascades and raises back-to-front via AX.
#[cfg(target_os = "macos")]
mod macstack {
    use super::*;
    use crate::macos_win;

    fn anchor_now() -> isize {
        if !MELD_ON.load(Ordering::SeqCst) {
            return 0;
        }
        STATE.lock().map(|st| if st.hold { 0 } else { st.anchor }).unwrap_or(0)
    }

    fn set_hover(on: bool) {
        if HOVER.swap(on, Ordering::SeqCst) == on {
            return;
        }
        if let Some(app) = APP.get() {
            update_meld(app, |m| m.hover = on);
        }
    }

    fn zone(anchor: isize, moving: isize) -> Option<(i32, i32, i32, i32)> {
        let (mut l, mut t, mut r, mut b) = winctx::frame_rect(anchor)?;
        for h in STACK.lock().map(|s| s.clone()).unwrap_or_default() {
            if h == moving || !winctx::alive(h) {
                continue;
            }
            if let Some((l2, t2, r2, b2)) = winctx::frame_rect(h) {
                l = l.min(l2);
                t = t.min(t2);
                r = r.max(r2);
                b = b.max(b2);
            }
        }
        Some((l, t, r, b))
    }

    fn over_stack(anchor: isize, moving: isize) -> bool {
        let Some((l, t, r, b)) = zone(anchor, moving) else { return false };
        if let Some((cx, cy)) = macos_win::cursor() {
            if cx >= l && cx < r && cy >= t && cy < b {
                return true;
            }
        }
        let Some((ml, mt, mr, mb)) = winctx::frame_rect(moving) else { return false };
        let iw = (mr.min(r) - ml.max(l)).max(0) as f64;
        let ih = (mb.min(b) - mt.max(t)).max(0) as f64;
        let area = ((mr - ml).max(1) as f64) * ((mb - mt).max(1) as f64);
        iw * ih / area >= STACK_OVERLAP
    }

    fn dropped(anchor: isize, raw: isize) {
        let Some(app) = APP.get() else { return };
        let stacked = STACK.lock().map(|s| s.contains(&raw)).unwrap_or(false);
        if claimed_by_other(&cur(), raw) {
            return;
        }
        if over_stack(anchor, raw) {
            if !stacked {
                if let Ok(mut stack) = STACK.lock() {
                    stack.push(raw);
                }
                let (title, process) = winctx::describe(raw);
                let _ = emit_owner(app, "latch-stack-add", Target { hwnd: raw, title, process });
                let gulp = GULPS.fetch_add(1, Ordering::SeqCst) + 1;
                update_meld(app, |m| m.gulp = gulp);
            }
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(60));
                keep_stacked(anchor, true);
            });
        } else if stacked {
            if let Ok(mut stack) = STACK.lock() {
                stack.retain(|h| *h != raw);
            }
            let _ = emit_owner(app, "latch-stack-remove", raw);
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(60));
                keep_stacked(anchor, true);
            });
        }
    }

    pub fn keep_stacked(anchor: isize, force: bool) {
        let stack = STACK.lock().map(|s| s.clone()).unwrap_or_default();
        macos_win::set_stacked(stack.clone());
        if stack.is_empty() {
            if let Ok(mut last) = LAST_ANCHOR.lock() {
                *last = None;
            }
            return;
        }
        let Some((l, t, r, b)) = winctx::frame_rect(anchor) else { return };
        if !force {
            if let Ok(last) = LAST_ANCHOR.lock() {
                if *last == Some((l, t, r, b)) {
                    return;
                }
            }
        }
        if let Ok(mut last) = LAST_ANCHOR.lock() {
            *last = Some((l, t, r, b));
        }
        let side = STATE.lock().map(|st| st.side).unwrap_or(Side::Right);
        let s = APP.get().map(main_scale).unwrap_or_else(macos_win::main_scale);
        let step = (STACK_STEP * s).round() as i32;
        let n = stack.len() as i32;
        let dx = if side == Side::Right { -step } else { step };
        let top = macos_win::work_area_top();
        let dy = if t - step * n >= top - 8 { -step } else { step };
        let moving = macos_win::moving();

        // Position each stacked window in cascade order, then raise back-to-front so anchor stays on top.
        for (i, h) in stack.iter().enumerate() {
            let k = i as i32 + 1;
            if *h != moving && winctx::exists(*h) {
                macos_win::place_window(*h, l + dx * k, t + dy * k, r + dx * k, b + dy * k);
            }
        }
        if force {
            for h in stack.iter().rev() {
                if *h != moving && winctx::exists(*h) {
                    macos_win::raise_window(*h);
                }
            }
            if winctx::exists(anchor) {
                macos_win::raise_window(anchor);
            }
        }
    }

    /// Poll once per loop (the watcher is global), while any companion is melded.
    pub fn poll(n: u32) -> Vec<macos_win::MoveEvent> {
        if n % 3 != 0 {
            return Vec::new();
        }
        let any = owner_labels().iter().any(|o| with_owner(o, anchor_now) != 0);
        macos_win::poll_moves(if any { 1 } else { 0 })
    }

    /// Offer the polled moves to the current owner.
    pub fn handle(events: &[macos_win::MoveEvent]) {
        let a = anchor_now();
        for event in events.iter().cloned() {
            match event {
                macos_win::MoveEvent::Moving(raw) => {
                    if a != 0 {
                        set_hover(over_stack(a, raw));
                    }
                }
                macos_win::MoveEvent::Ended(raw) => {
                    set_hover(false);
                    if a != 0 && raw != a {
                        dropped(a, raw);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod owner_tests {
    use super::*;

    fn set_anchor(owner: &str, anchor: isize) {
        with_owner(owner, || {
            STATE.lock().unwrap().anchor = anchor;
            STACK.lock().unwrap().push(anchor + 1);
        });
    }

    #[test]
    fn meld_state_is_isolated_per_companion() {
        set_anchor("main", 10);
        set_anchor("buddy-91", 20);
        set_anchor("buddy-92", 30);
        with_owner("main", || assert_eq!(STATE.lock().unwrap().anchor, 10));
        with_owner("buddy-91", || assert_eq!(STATE.lock().unwrap().anchor, 20));
        with_owner("buddy-92", || assert_eq!(STACK.lock().unwrap().clone(), vec![31]));
        // A window melded by one companion is claimed against the others only.
        assert!(claimed_by_other("main", 20));
        assert!(claimed_by_other("buddy-92", 21));
        assert!(!claimed_by_other("buddy-91", 20));
        assert!(!claimed_by_other("buddy-91", 21));
        for o in ["main", "buddy-91", "buddy-92"] {
            with_owner(o, || {
                STATE.lock().unwrap().anchor = 0;
                STACK.lock().unwrap().clear();
            });
        }
    }

    #[test]
    fn owners_and_overlay_labels_follow_window_labels() {
        assert_eq!(owner_of_window("main"), "main");
        assert_eq!(owner_of_window("buddy-3"), "buddy-3");
        assert_eq!(owner_of_window("buddychat-3"), "buddy-3");
        assert_eq!(overlay_label("main"), "meld");
        assert_eq!(overlay_label("buddy-3"), "meld-buddy-3");
    }

    #[test]
    fn forgetting_a_buddy_clears_only_its_meld() {
        set_anchor("main", 40);
        set_anchor("buddy-93", 50);
        if let Ok(mut map) = OWNERS.lock() {
            map.remove("buddy-93");
        }
        with_owner("main", || assert_eq!(STATE.lock().unwrap().anchor, 40));
        with_owner("buddy-93", || assert_eq!(STATE.lock().unwrap().anchor, 0));
        with_owner("main", || {
            STATE.lock().unwrap().anchor = 0;
            STACK.lock().unwrap().clear();
        });
    }

    #[test]
    fn attach_watch_detach_do_not_deadlock_on_owners_mutex() {
        let owner = "test-lock-owner";
        let had_prev = attach_slot_state(owner, 501, Side::Right, 0.5, "YT Music".into(), None);
        assert_eq!(had_prev, Some(false));
        assert_eq!(anchor_for(owner), 501);

        // Attach to a different window (the exact path that previously self-deadlocked on STATE + STACK).
        with_owner(owner, || STACK.lock().unwrap().push(502));
        let had_prev2 = attach_slot_state(owner, 503, Side::Left, 0.4, "Chrome".into(), None);
        assert_eq!(had_prev2, Some(false));
        assert_eq!(anchor_for(owner), 503);
        with_owner(owner, || assert!(STACK.lock().unwrap().is_empty()));

        // Watch update with stack retain (previously self-deadlocked on STATE + STACK).
        with_owner(owner, || {
            let mut st = STACK.lock().unwrap();
            st.push(504);
            st.push(505);
        });
        watch_slot_state(owner, vec![(503, "Chrome".into()), (504, "Tab 2".into())]);
        with_owner(owner, || assert_eq!(STACK.lock().unwrap().clone(), vec![504]));

        // Detach (previously self-deadlocked on STATE + STACK).
        assert!(!detach_slot_state(owner));
        assert_eq!(anchor_for(owner), 0);
        with_owner(owner, || assert!(STACK.lock().unwrap().is_empty()));

        if let Ok(mut map) = OWNERS.lock() {
            map.remove(owner);
        }
    }
}
