//! Where the window sits, and how it grows when the chat opens.
//!
//! The orb is always the top-center of the window. Opening chat makes the
//! window wider and taller *downward*, then shifts it left by half of the
//! extra width so the orb stays under the cursor.

use std::sync::atomic::{AtomicU32, Ordering};
use tauri::{Emitter, LogicalSize, PhysicalPosition, WebviewWindow};

/// Collapsed window. The orb sits in the middle of this square.
pub const ORB: f64 = crate::arrange::AURA_W;
/// Open chat window = panel + the room the orb needs. v0.8.3: the panel is
/// 520x680 by default (was 404x520 in a 420x700 window) and can be resized by
/// dragging a panel corner; the size lives in Settings (panelWidth/panelHeight).
pub const PANEL_PAD_X: f64 = 16.0;
pub const PANEL_PAD_Y: f64 = 180.0;
pub const MIN_PANEL_W: f64 = 420.0;
pub const MIN_PANEL_H: f64 = 520.0;

static PANEL_W: AtomicU32 = AtomicU32::new(520);
static PANEL_H: AtomicU32 = AtomicU32::new(680);

/// Remember the panel size (logical px). Returns the size actually stored.
pub fn set_panel_size(w: f64, h: f64) -> (f64, f64) {
    let w = w.round().clamp(MIN_PANEL_W, 4000.0);
    let h = h.round().clamp(MIN_PANEL_H, 4000.0);
    PANEL_W.store(w as u32, Ordering::Relaxed);
    PANEL_H.store(h as u32, Ordering::Relaxed);
    (w, h)
}

/// The chat and settings panel size (logical px).
pub fn panel_size() -> (f64, f64) {
    (
        PANEL_W.load(Ordering::Relaxed) as f64,
        PANEL_H.load(Ordering::Relaxed) as f64,
    )
}

/// v0.8.5 companion geometry inside the orb slot (CSS px at 100%), matching styles.css.
/// The slot is 180 tall; its scale origin (the companion's foot) is 152 below the slot top,
/// 6 below the window top when the slot sits at top 6. Below the foot the slot ends 28 lower.
pub const SLOT_ABOVE_FOOT: f64 = 152.0;
pub const SLOT_BELOW_FOOT: f64 = 28.0;
pub const FOOT_FROM_TOP: f64 = 158.0;
pub const FOOT_FROM_BOTTOM: f64 = 34.0;
/// Idle bob (3.5), sideways drift (2.5) and the outline glow, unscaled.
pub const MOTION_PAD: f64 = 6.0;

/// How far the top-anchored slot is pushed down so the scaled companion's top stays inside.
pub fn slot_drop() -> f64 {
    slot_drop_for(zoom())
}

pub fn slot_drop_for(z: f64) -> f64 {
    ((SLOT_ABOVE_FOOT + MOTION_PAD) * z - FOOT_FROM_TOP).max(0.0)
}

/// How far the bottom-anchored slot is lifted so the scaled companion's bottom stays inside.
pub fn slot_bottom_extra() -> f64 {
    slot_bottom_extra_for(zoom())
}

pub fn slot_bottom_extra_for(z: f64) -> f64 {
    ((SLOT_BELOW_FOOT + MOTION_PAD) * z - FOOT_FROM_BOTTOM).max(0.0)
}

/// Companion foot position from the window top (top-anchored slot).
pub fn foot_from_top() -> f64 {
    FOOT_FROM_TOP + slot_drop()
}

/// Companion foot position from the window bottom (bottom-anchored slot, panel above).
pub fn foot_from_bottom() -> f64 {
    FOOT_FROM_BOTTOM + slot_bottom_extra()
}

/// Collapsed companion-only window (logical px): contains the scaled slot plus motion.
pub fn collapsed_size() -> (f64, f64) {
    let z = zoom();
    let w = (ORB * z).max((180.0 + 2.0 * MOTION_PAD) * z + 4.0);
    let h = crate::arrange::collapsed_above_foot(z) + crate::arrange::below_foot(z);
    (w, h)
}

/// Room above or below the panel kept for the companion, logical px, at this companion size.
pub fn chat_band(mode: WindowMode) -> f64 {
    let z = zoom();
    if mode == WindowMode::Chat {
        // Companion at the top, panel below it. The panel's top edge is 4 below the trigger's
        // bottom (trigger bottom = foot + 4 * z): band = foot + 4z + 4, plus 6 spare.
        (foot_from_top() + 4.0 * z + 10.0).max(PANEL_PAD_Y)
    } else {
        // Panel above the companion: panel top = band - (38 + extra + 128 * z); keep 8 spare.
        (46.0 + slot_bottom_extra() + 128.0 * z).max(PANEL_PAD_Y)
    }
}

/// The open chat window size (logical px) for a chat mode.
pub fn chat_window_size_for(mode: WindowMode) -> (f64, f64) {
    let (w, h) = panel_size();
    let z = zoom();
    let width = (w + PANEL_PAD_X).max((180.0 + 2.0 * MOTION_PAD) * z + 4.0);
    (width, h + chat_band(mode))
}

/// The open chat window size (logical px), using the larger companion band.
pub fn chat_window_size() -> (f64, f64) {
    let a = chat_window_size_for(WindowMode::Chat);
    let b = chat_window_size_for(WindowMode::ChatUp);
    (a.0.max(b.0), a.1.max(b.1))
}
/// Right-click menu. The orb sits in the middle so the ring can surround it.
pub const MENU: f64 = 460.0;
/// Bottom of the drawn orb inside the 192px window, in CSS pixels
/// (center 96 + radius 62). `companion.ts` uses the same number, so the
/// orb's lowest point rests exactly on the taskbar line.
pub const ORB_FOOT: f64 = 158.0;

/// Companion size from Settings, in percent (50..=200). The collapsed window and
/// everything drawn in it scale by this; the chat and menu windows do not.
static ZOOM_PCT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(100);

pub fn set_zoom_pct(pct: u32) {
    ZOOM_PCT.store(pct.clamp(50, 200), std::sync::atomic::Ordering::Relaxed);
}

/// Collapsed-window zoom factor (1.0 = 100%).
pub fn zoom() -> f64 {
    ZOOM_PCT.load(std::sync::atomic::Ordering::Relaxed) as f64 / 100.0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowMode {
    Orb,
    Chat,
    /// Chat with the orb at the bottom and the panel above it, used when
    /// the orb sits in the lower half of the screen (on the taskbar).
    ChatUp,
    Menu,
}

impl WindowMode {
    pub fn parse(value: &str) -> Self {
        match value {
            "chat" => Self::Chat,
            "chatup" => Self::ChatUp,
            "menu" => Self::Menu,
            _ => Self::Orb,
        }
    }

    /// Where the companion's foot (the slot's scale origin) sits inside the window, in CSS
    /// pixels. v0.8.5: mode changes keep the foot in place, so the companion never jumps when
    /// the slot is pushed down or lifted for a large companion size.
    pub fn orb_center(self) -> (f64, f64) {
        match self {
            Self::Orb => (collapsed_size().0 / 2.0, foot_from_top()),
            Self::Chat => (chat_window_size_for(self).0 / 2.0, foot_from_top()),
            Self::ChatUp => {
                let (w, h) = chat_window_size_for(self);
                (w / 2.0, h - foot_from_bottom())
            }
            Self::Menu => (MENU / 2.0, MENU / 2.0),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Orb => "orb",
            Self::Chat => "chat",
            Self::ChatUp => "chatup",
            Self::Menu => "menu",
        }
    }

    pub fn is_chat(self) -> bool {
        matches!(self, Self::Chat | Self::ChatUp)
    }

    fn size(self) -> (f64, f64) {
        match self {
            Self::Orb => collapsed_size(),
            Self::Chat | Self::ChatUp => chat_window_size_for(self),
            Self::Menu => (MENU, MENU),
        }
    }
}

fn to_err(err: impl std::fmt::Display) -> String {
    err.to_string()
}

/// Keep the horizontal center put when the width changes.
#[cfg_attr(not(test), allow(dead_code))]
pub fn centered_origin(old_origin: i32, old_size: i32, new_size: i32) -> i32 {
    old_origin - (new_size - old_size) / 2
}

pub fn right_edge_origin(monitor_x: i32, monitor_w: i32, window_w: i32, margin: i32) -> i32 {
    monitor_x + monitor_w - window_w - margin
}

pub fn vertical_center(monitor_y: i32, monitor_h: i32, window_h: i32) -> i32 {
    monitor_y + (monitor_h - window_h) / 2
}

/// Slide `origin` so a window of `size` stays inside the monitor.
/// If the window is larger than the monitor, pin it to the monitor's start.
pub fn clamp_axis(origin: i32, size: i32, monitor_origin: i32, monitor_size: i32) -> i32 {
    let end = monitor_origin + monitor_size - size;
    if end <= monitor_origin {
        monitor_origin
    } else {
        origin.clamp(monitor_origin, end)
    }
}

struct MonitorPx {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

fn current_monitor(window: &WebviewWindow) -> Result<MonitorPx, String> {
    let monitor = window
        .current_monitor()
        .map_err(to_err)?
        .or(window.primary_monitor().map_err(to_err)?)
        .ok_or("No monitor found")?;
    let pos = monitor.position();
    let size = monitor.size();
    Ok(MonitorPx {
        x: pos.x,
        y: pos.y,
        w: size.width as i32,
        h: size.height as i32,
    })
}

/// First launch: rest the orb on the taskbar. Its lowest point sits on the
/// bottom of the work area (just above the taskbar) at the last remembered x,
/// or at the bottom-right of the main screen.
pub fn place_on_right(window: &WebviewWindow, rest_x: Option<i32>) -> Result<(), String> {
    let (cw, ch) = collapsed_size();
    window
        .set_size(LogicalSize::new(cw, ch))
        .map_err(to_err)?;
    let primary = window
        .primary_monitor()
        .map_err(to_err)?
        .ok_or("No monitor found")?;
    let outer = window.outer_size().map_err(to_err)?;
    let win_w = outer.width as i32;
    // Use the screen the remembered spot is on, else the main screen.
    let monitors = window.available_monitors().unwrap_or_default();
    let monitor = rest_x
        .and_then(|x| {
            monitors.into_iter().find(|m| {
                let wa = m.work_area();
                let mid = x + win_w / 2;
                mid >= wa.position.x && mid < wa.position.x + wa.size.width as i32
            })
        })
        .unwrap_or(primary);
    let scale = monitor.scale_factor();
    let wa = monitor.work_area();
    let (ax, ay, aw, ah) = (
        wa.position.x,
        wa.position.y,
        wa.size.width as i32,
        wa.size.height as i32,
    );
    let margin = (28.0 * scale).round() as i32;
    let x = rest_x.unwrap_or_else(|| right_edge_origin(ax, aw, win_w, margin));
    let x = clamp_axis(x, win_w, ax, aw);
    let y = resting_y(ay, ah, scale);
    let y = clamp_companion_bottom(window, WindowMode::Orb, y, window.outer_size().map(|s| s.height as i32).unwrap_or(0));
    window
        .set_position(PhysicalPosition::new(x, y))
        .map_err(to_err)?;
    Ok(())
}

/// v0.8.7: from the window top to the lowest visible point of the companion, plus the bob and
/// flying motion pad, in logical px. Top-anchored slot (collapsed, panel below).
pub fn companion_bottom_from_top() -> f64 {
    foot_from_top() + (SLOT_BELOW_FOOT + MOTION_PAD) * zoom()
}

/// The same, from the window bottom, for the bottom-anchored slot (panel above the companion).
pub fn companion_bottom_gap() -> f64 {
    (foot_from_bottom() - (SLOT_BELOW_FOOT + MOTION_PAD) * zoom()).max(0.0)
}

/// Distance (physical px) from the window top to the companion's lowest visible point.
pub fn companion_bottom_offset(mode: WindowMode, win_h: i32, scale: f64) -> i32 {
    let logical = match mode {
        WindowMode::ChatUp => win_h as f64 / scale - companion_bottom_gap(),
        WindowMode::Menu => MENU / 2.0 + (SLOT_BELOW_FOOT + MOTION_PAD) * zoom(),
        _ => companion_bottom_from_top(),
    };
    (logical * scale).round() as i32
}

/// v0.8.7: keep the whole visible companion (plus motion pad) inside the work area: its bottom
/// at or above workArea.bottom, its top at or below workArea.top. If the companion itself is
/// taller than the work area, the top wins.
pub fn clamp_companion_bottom(
    window: &WebviewWindow,
    mode: WindowMode,
    y: i32,
    win_h: i32,
) -> i32 {
    let Some((_, ay, _, ah)) = work_area_px(window) else {
        return y;
    };
    let scale = window.scale_factor().unwrap_or(1.0);
    let bottom = companion_bottom_offset(mode, win_h, scale);
    let top = companion_top_offset(mode, win_h, scale);
    let mut y = y;
    if y + bottom > ay + ah {
        y = ay + ah - bottom;
    }
    if y + top < ay {
        y = ay - top;
    }
    y
}

/// Distance (physical px) from the window top to the companion's highest visible point.
fn companion_top_offset(mode: WindowMode, win_h: i32, scale: f64) -> i32 {
    let z = zoom();
    let logical = match mode {
        WindowMode::ChatUp => win_h as f64 / scale - foot_from_bottom() - (SLOT_ABOVE_FOOT + MOTION_PAD) * z,
        WindowMode::Menu => MENU / 2.0 - (SLOT_ABOVE_FOOT + MOTION_PAD) * z,
        // Top-anchored: the slot top is 6 + drop, and the scaled top is 152 * z above the foot.
        _ => foot_from_top() - (SLOT_ABOVE_FOOT + MOTION_PAD) * z,
    };
    (logical.max(0.0) * scale).round() as i32
}

/// Window y that puts the companion's lowest visible point (plus motion pad) on the
/// work-area bottom, just above the taskbar.
pub fn resting_y(area_y: i32, area_h: i32, scale: f64) -> i32 {
    area_y + area_h - (companion_bottom_from_top() * scale).round() as i32
}

/// Open the chat upward when the orb is in the lower half of its screen.
pub fn chat_opens_up(window: &WebviewWindow, from: WindowMode) -> bool {
    let (Ok(pos), Ok(scale)) = (window.outer_position(), window.scale_factor()) else {
        return false;
    };
    let center_y = pos.y as f64 + from.orb_center().1 * scale;
    let Ok(Some(monitor)) = window.current_monitor() else {
        return false;
    };
    let wa = monitor.work_area();
    center_y > wa.position.y as f64 + wa.size.height as f64 / 2.0
}

/// Resize without moving the orb's center on the screen. On Windows the size
/// and position change in one SetWindowPos call, so the orb never visibly
/// jumps between the two (the popover animation depends on that).
pub fn apply_mode(window: &WebviewWindow, from: WindowMode, to: WindowMode) -> Result<(), String> {
    let scale = window.scale_factor().map_err(to_err)?;
    let before = window.outer_position().map_err(to_err)?;
    let (ox, oy) = from.orb_center();
    let (nx, ny) = to.orb_center();
    let screen_x = before.x as f64 + ox * scale;
    let screen_y = before.y as f64 + oy * scale;
    let (width, height) = to.size();
    let pw = (width * scale).round() as i32;
    let ph = (height * scale).round() as i32;
    let x = (screen_x - nx * scale).round() as i32;
    let y = (screen_y - ny * scale).round() as i32;
    let (x, y) = clamp_to_monitor(window, x, y, pw, ph)?;
    let y = clamp_companion_bottom(window, to, y, ph);
    set_rect(window, x, y, pw, ph)
}

#[cfg(windows)]
fn set_rect(window: &WebviewWindow, x: i32, y: i32, w: i32, h: i32) -> Result<(), String> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{SetWindowPos, SWP_NOACTIVATE, SWP_NOZORDER};
    let hwnd = window.hwnd().map_err(to_err)?;
    let raw = hwnd.0 as isize;
    unsafe {
        SetWindowPos(
            HWND(raw as *mut core::ffi::c_void),
            None,
            x,
            y,
            w,
            h,
            SWP_NOZORDER | SWP_NOACTIVATE,
        )
        .map_err(to_err)
    }
}

/// macOS: one atomic [NSWindow setFrame:display:], like SetWindowPos on Windows. Two steps
/// (set_size, then set_position) grow the window from its bottom-left corner first (Cocoa keeps
/// that corner fixed), so the window flashes at an in-between rect and sends an extra Moved.
#[cfg(target_os = "macos")]
fn set_rect(window: &WebviewWindow, x: i32, y: i32, w: i32, h: i32) -> Result<(), String> {
    let (Ok(ns_window), Ok(scale)) = (window.ns_window(), window.scale_factor()) else {
        return set_rect_two_step(window, x, y, w, h);
    };
    if ns_window.is_null() || scale <= 0.0 {
        return set_rect_two_step(window, x, y, w, h);
    }
    // tao's conversion: logical points by the window's scale, y flipped against the main display.
    let (lx, ly, lw, lh) = (x as f64 / scale, y as f64 / scale, w as f64 / scale, h as f64 / scale);
    let ptr = ns_window as usize;
    window
        .run_on_main_thread(move || mac_frame::set_frame(ptr, lx, ly, lw, lh))
        .map_err(to_err)
}

#[cfg(target_os = "macos")]
fn set_rect_two_step(window: &WebviewWindow, x: i32, y: i32, w: i32, h: i32) -> Result<(), String> {
    window
        .set_size(tauri::PhysicalSize::new(w as u32, h as u32))
        .map_err(to_err)?;
    window
        .set_position(PhysicalPosition::new(x, y))
        .map_err(to_err)
}

#[cfg(target_os = "macos")]
mod mac_frame {
    use std::ffi::{c_char, c_void};

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct NSRect {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        unsafe fn CGMainDisplayID() -> u32;
        unsafe fn CGDisplayPixelsHigh(display: u32) -> usize;
    }

    #[link(name = "objc")]
    unsafe extern "C" {
        unsafe fn sel_registerName(name: *const c_char) -> *mut c_void;
        unsafe fn objc_msgSend();
    }

    /// Top-left origin logical rect to a Cocoa frame (bottom-left origin), set in one call.
    /// Runs on the main thread. A borderless window's frame is its content rect.
    pub fn set_frame(ns_window: usize, x: f64, top: f64, w: f64, h: f64) {
        unsafe {
            let screen_h = CGDisplayPixelsHigh(CGMainDisplayID()) as f64;
            let frame = NSRect { x, y: screen_h - (top + h), w, h };
            let selector = sel_registerName(c"setFrame:display:".as_ptr());
            let send: unsafe extern "C" fn(*mut c_void, *mut c_void, NSRect, bool) =
                std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
            send(ns_window as *mut c_void, selector, frame, true);
        }
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn set_rect(window: &WebviewWindow, x: i32, y: i32, w: i32, h: i32) -> Result<(), String> {
    window
        .set_size(tauri::PhysicalSize::new(w as u32, h as u32))
        .map_err(to_err)?;
    window
        .set_position(PhysicalPosition::new(x, y))
        .map_err(to_err)
}

/// Resize the collapsed window for a new companion size, keeping the foot point
/// (bottom-center of the drawn companion) where it is on screen.
pub fn rezoom_orb(window: &WebviewWindow, old_zoom: f64) -> Result<(), String> {
    let scale = window.scale_factor().map_err(to_err)?;
    let pos = window.outer_position().map_err(to_err)?;
    let old_size = window.outer_size().map_err(to_err)?;
    let foot_x = pos.x as f64 + old_size.width as f64 / 2.0;
    // Foot inside the collapsed 320z window sits at collapsed_above_foot(z) from window top.
    let foot_y = pos.y as f64 + crate::arrange::collapsed_above_foot(old_zoom) * scale;
    let (cw, ch) = collapsed_size();
    let side = (cw * scale).round() as i32;
    let side_h = (ch * scale).round() as i32;
    let x = (foot_x - cw / 2.0 * scale).round() as i32;
    let y = (foot_y - crate::arrange::collapsed_above_foot(zoom()) * scale).round() as i32;
    let (x, y) = clamp_to_monitor(window, x, y, side, side_h)?;
    let y = clamp_companion_bottom(window, WindowMode::Orb, y, side_h);
    set_rect(window, x, y, side, side_h)
}

/// The panel size the user picked (settings / corner drag). The shown panel can be
/// smaller when the screen cannot fit it with the companion at its current size.
static PREF_W: AtomicU32 = AtomicU32::new(520);
static PREF_H: AtomicU32 = AtomicU32::new(680);

pub fn set_preferred_panel(w: f64, h: f64) -> (f64, f64) {
    let w = w.round().clamp(MIN_PANEL_W, 4000.0);
    let h = h.round().clamp(MIN_PANEL_H, 4000.0);
    PREF_W.store(w as u32, Ordering::Relaxed);
    PREF_H.store(h as u32, Ordering::Relaxed);
    (w, h)
}

pub fn preferred_panel() -> (f64, f64) {
    (
        PREF_W.load(Ordering::Relaxed) as f64,
        PREF_H.load(Ordering::Relaxed) as f64,
    )
}

/// Compact pill: a temporary per-window panel size (logical px) that replaces the preferred
/// size while the chat is shown small. It never touches PREF_W / PREF_H or settings.json, so
/// clearing it brings back exactly the size the user picked. Keyed by window label
/// ("main", "buddy-N").
static PANEL_OVERRIDE: Mutex<Option<std::collections::HashMap<String, (f64, f64)>>> = Mutex::new(None);

/// Smallest compact pill the layout accepts (logical px).
pub const OVERRIDE_MIN_W: f64 = 280.0;
pub const OVERRIDE_MIN_H: f64 = 52.0;

/// Set (Some) or clear (None) this window's temporary panel size.
pub fn set_panel_override(label: &str, size: Option<(f64, f64)>) {
    let mut guard = PANEL_OVERRIDE.lock().expect("layout");
    let map = guard.get_or_insert_with(Default::default);
    match size {
        Some((w, h)) if w.is_finite() && h.is_finite() => {
            map.insert(label.to_string(), (w.round().max(OVERRIDE_MIN_W), h.round().max(OVERRIDE_MIN_H)));
        }
        _ => {
            map.remove(label);
        }
    }
}

pub fn panel_override(label: &str) -> Option<(f64, f64)> {
    PANEL_OVERRIDE
        .lock()
        .expect("layout")
        .as_ref()
        .and_then(|m| m.get(label).copied())
}

/// The panel size this window should show: its compact override, or the preferred size.
pub fn panel_pref_for(label: &str) -> (f64, f64) {
    panel_override(label).unwrap_or_else(preferred_panel)
}

/// Work area of the window's monitor in physical pixels (x, y, w, h).
fn work_area_px(window: &WebviewWindow) -> Option<(i32, i32, i32, i32)> {
    let monitor = window
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| window.primary_monitor().ok().flatten())?;
    let wa = monitor.work_area();
    Some((
        wa.position.x,
        wa.position.y,
        wa.size.width as i32,
        wa.size.height as i32,
    ))
}

#[derive(Clone, Copy, Debug)]
pub struct ChatFit {
    /// Shown panel size (logical px).
    pub panel: (f64, f64),
    /// Window rect in physical px.
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// Fit and place the expanded chat window inside the work area.
/// `anchor_bottom`: keep this screen y (physical) as the window bottom, if given.
/// `anchor_top`: keep this screen y as the window top, if given.
/// `center_x`: keep this screen x as the horizontal center, if given.
pub fn fit_chat(
    window: &WebviewWindow,
    mode: WindowMode,
    anchor_bottom: Option<i32>,
    anchor_top: Option<i32>,
    center_x: Option<i32>,
) -> Result<ChatFit, String> {
    fit_chat_from(window, mode, zoom(), anchor_bottom, anchor_top, center_x)
}

/// Like `fit_chat`, but the companion foot is kept where it was drawn at `old_zoom`
/// (the slider changed from old_zoom to the current zoom while the panel was open).
pub fn fit_chat_from(
    window: &WebviewWindow,
    mode: WindowMode,
    old_zoom: f64,
    anchor_bottom: Option<i32>,
    anchor_top: Option<i32>,
    center_x: Option<i32>,
) -> Result<ChatFit, String> {
    let scale = window.scale_factor().map_err(to_err)?;
    let band_y = chat_band(mode);
    let pad_x = PANEL_PAD_X;
    let (pref_w, pref_h) = preferred_panel();
    let (mut pw, mut ph) = (pref_w, pref_h);
    let area = work_area_px(window);
    if let Some((_, _, aw, ah)) = area {
        let max_panel_w = aw as f64 / scale - pad_x;
        let max_panel_h = ah as f64 / scale - band_y;
        pw = pw.min(max_panel_w.max(MIN_PANEL_W));
        ph = ph.min(max_panel_h.max(MIN_PANEL_H));
    }
    set_panel_size(pw, ph);
    let w = ((pw + pad_x) * scale).round() as i32;
    let h = ((ph + band_y) * scale).round() as i32;
    let pos = window.outer_position().map_err(to_err)?;
    let size = window.outer_size().map_err(to_err)?;
    let cx = center_x.unwrap_or(pos.x + size.width as i32 / 2);
    let mut x = cx - w / 2;
    // Keep the companion's foot on the screen where it was.
    let old_foot = if mode == WindowMode::ChatUp {
        size.height as f64 - (FOOT_FROM_BOTTOM + slot_bottom_extra_for(old_zoom)) * scale
    } else {
        (FOOT_FROM_TOP + slot_drop_for(old_zoom)) * scale
    };
    let new_foot = if mode == WindowMode::ChatUp {
        h as f64 - foot_from_bottom() * scale
    } else {
        foot_from_top() * scale
    };
    let mut y = if let Some(bottom) = anchor_bottom {
        bottom - h
    } else if let Some(top) = anchor_top {
        top
    } else {
        (pos.y as f64 + old_foot - new_foot).round() as i32
    };
    if let Some((ax, ay, aw, ah)) = area {
        x = clamp_axis(x, w, ax, aw);
        // Top first: the panel's title, close button and tabs must stay on screen. If the
        // window is taller than the work area, pin the top and let the companion overflow below.
        y = if y < ay || h >= ah { ay } else { y.min(ay + ah - h) };
        // v0.8.7: the visible companion's bottom stays above the taskbar when the panel allows.
        y = clamp_companion_bottom(window, mode, y, h).max(ay);
    }
    Ok(ChatFit {
        panel: (pw, ph),
        x,
        y,
        w,
        h,
    })
}

/// Clamp a wanted window position (physical px) so the expanded chat window's top and sides
/// stay inside the work area. The bottom may overflow (companion overlaps the taskbar).
pub fn clamp_chat_position(window: &WebviewWindow, x: i32, y: i32) -> Result<(i32, i32), String> {
    let size = window.outer_size().map_err(to_err)?;
    let (w, h) = (size.width as i32, size.height as i32);
    let Some((ax, ay, aw, ah)) = work_area_px(window) else {
        return Ok((x, y));
    };
    let x = clamp_axis(x, w, ax, aw);
    // v0.8.9: the bottom may hang over the taskbar (the window is transparent there).
    let y = y.max(ay);
    let _ = h;
    Ok((x, y))
}

/// v0.8.7: clamp a collapsed (companion-only) window position so the visible companion, plus
/// its motion pad, stays inside the work area on every side, the bottom included.
pub fn clamp_collapsed_position(window: &WebviewWindow, x: i32, y: i32) -> (i32, i32) {
    let (Ok(pos_size), Ok(scale)) = (window.outer_size(), window.scale_factor()) else {
        return (x, y);
    };
    let Some((ax, ay, aw, ah)) = work_area_px(window) else {
        return (x, y);
    };
    let w = pos_size.width as i32;
    clamp_collapsed_coords(x, y, w, (ax, ay, aw, ah), zoom(), scale)
}

/// Pure coordinate clamp for a collapsed companion window. Keeps the visible companion inside the
/// work area on all four sides while allowing the transparent flame-aura margin (above and below
/// the foot) to overhang the screen edges / Dock.
pub(crate) fn clamp_collapsed_coords(
    x: i32,
    y: i32,
    w: i32,
    area: (i32, i32, i32, i32),
    z: f64,
    scale: f64,
) -> (i32, i32) {
    let (ax, ay, aw, ah) = area;
    // Visible companion sides: the slot is 180 wide, centred, plus motion pad.
    let half = ((90.0 + MOTION_PAD) * z * scale).round() as i32;
    let cx_off = w / 2;
    let mut x = x;
    if x + cx_off + half > ax + aw {
        x = ax + aw - cx_off - half;
    }
    if x + cx_off - half < ax {
        x = ax - cx_off + half;
    }
    // v0.8.9 + flame aura: the companion's foot sits at collapsed_above_foot(z) (244z) from
    // window top. It may rest on the taskbar/Dock (SEAT_GAP above work-area bottom) but must
    // never sink below it; the 76z transparent lower-corona padding hangs below the floor.
    let foot_in = crate::arrange::collapsed_above_foot(z);
    let seat = (ay + ah) as f64 - crate::arrange::SEAT_GAP * scale;
    let mut y = y;
    if y as f64 + foot_in * scale > seat {
        y = (seat - foot_in * scale).round() as i32;
    }
    let top_in = foot_in - (crate::arrange::SLOT_FOOT + crate::arrange::BOB) * z;
    if (y as f64) + top_in * scale < ay as f64 {
        y = (ay as f64 - top_in * scale).round() as i32;
    }
    (x, y)
}

/// Apply a fitted chat rect.
pub fn place_chat(window: &WebviewWindow, fit: &ChatFit) -> Result<(), String> {
    set_rect(window, fit.x, fit.y, fit.w, fit.h)
}

pub fn pull_fully_on_screen(window: &WebviewWindow) -> Result<(), String> {
    let pos = window.outer_position().map_err(to_err)?;
    let size = window.outer_size().map_err(to_err)?;
    let (x, y) = clamp_to_monitor(window, pos.x, pos.y, size.width as i32, size.height as i32)?;
    if x != pos.x || y != pos.y {
        window
            .set_position(PhysicalPosition::new(x, y))
            .map_err(to_err)?;
    }
    Ok(())
}

fn clamp_to_monitor(
    window: &WebviewWindow,
    x: i32,
    y: i32,
    win_w: i32,
    win_h: i32,
) -> Result<(i32, i32), String> {
    let monitor = current_monitor(window)?;
    Ok((
        clamp_axis(x, win_w, monitor.x, monitor.w),
        clamp_axis(y, win_h, monitor.y, monitor.h),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_chat_keeps_the_orb_centered() {
        // 192px window at x=100. Center is 196. A 400px window centered there starts at -4.
        assert_eq!(centered_origin(100, 192, 400), 100 - (400 - 192) / 2);
        assert_eq!(centered_origin(100, 192, 400) + 200, 196);
    }

    #[test]
    fn chat_and_orb_share_the_same_vertical_center() {
        // Both modes put the orb center 96px from the top, so opening chat
        // does not jump the orb down the screen.
        // v0.8.5: the anchor is the companion's foot (158 at 100%).
        assert_eq!(WindowMode::Orb.orb_center().1, 158.0);
        assert_eq!(WindowMode::Chat.orb_center().1, 158.0);
        assert_eq!(WindowMode::Menu.orb_center().1, MENU / 2.0);
    }

    #[test]
    fn upward_chat_keeps_the_orb_at_the_bottom() {
        // Default panel 680 + 180 of orb room = 860px window.
        // Default panel 680 + 180 band = 860; the foot is 34 above the bottom.
        let h = chat_window_size_for(WindowMode::ChatUp).1;
        assert_eq!(WindowMode::ChatUp.orb_center().1, h - 34.0);
    }

    #[test]
    fn the_orb_rests_on_the_taskbar_line() {
        // 2560x1080 with a 48px taskbar: work area is 1032 tall.
        // Sidekix foot is 158px into the window, so the window starts at 874.
        // v0.8.7: the lowest visible point (28 below the foot, plus 6 motion pad) rests on the
        // taskbar line, so at 100% the window starts 34px higher than the foot alone.
        let bottom = companion_bottom_from_top().round() as i32;
        assert_eq!(resting_y(0, 1032, 1.0), 1032 - bottom);
        assert_eq!(resting_y(0, 1032, 1.0) + bottom, 1032);
        assert!(bottom >= ORB_FOOT as i32);
    }

    #[test]
    fn first_position_on_a_2560x1080_screen() {
        // the user's monitor. 192px orb, 28px margin, origin at the top-left of the screen.
        assert_eq!(right_edge_origin(0, 2560, 192, 28), 2340);
        assert_eq!(vertical_center(0, 1080, 192), 444);
    }

    #[test]
    fn clamp_pins_a_window_that_would_hang_off_the_left() {
        assert_eq!(clamp_axis(-40, 192, 0, 2560), 0);
        assert_eq!(clamp_axis(2500, 192, 0, 2560), 2560 - 192);
    }
}


// ---------------------------------------------------------------------------
// v0.8.9: bridge to the single layout function in arrange.rs.
// ---------------------------------------------------------------------------

use std::sync::Mutex;

/// What the page needs to place the slot and the panel, logical px inside the window.
#[derive(Clone, Copy, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageLayout {
    pub mode: &'static str,
    pub zoom: f64,
    /// Top of the 180 px slot inside the window.
    pub slot_top: f64,
    /// Foot of the companion inside the window.
    pub foot_y: f64,
    /// Panel rect inside the window (chat modes only; zeros otherwise).
    pub panel_x: f64,
    pub panel_y: f64,
    pub panel_w: f64,
    pub panel_h: f64,
}

#[derive(Default)]
struct Anchor {
    /// The companion's foot on the screen, physical px (centre x, foot y).
    foot: Option<(f64, f64)>,
    page: Option<PageLayout>,
}

/// One anchor per companion window ("main" and each spawned "buddy-N"), so every companion
/// opens and closes its own chat around its own foot.
static ANCHOR: Mutex<Option<std::collections::HashMap<String, Anchor>>> = Mutex::new(None);

fn anchor_get(label: &str) -> Anchor {
    ANCHOR
        .lock()
        .expect("layout")
        .as_ref()
        .and_then(|m| m.get(label).map(|a| Anchor { foot: a.foot, page: a.page.clone() }))
        .unwrap_or_default()
}

fn anchor_update(label: &str, f: impl FnOnce(&mut Anchor)) {
    let mut guard = ANCHOR.lock().expect("layout");
    let map = guard.get_or_insert_with(Default::default);
    f(map.entry(label.to_string()).or_default());
}

/// A spawned companion went away: forget its anchor.
pub fn forget_anchor(label: &str) {
    if let Some(map) = ANCHOR.lock().expect("layout").as_mut() {
        map.remove(label);
    }
}

pub fn last_page_layout(label: &str) -> Option<PageLayout> {
    anchor_get(label).page
}

fn kind_of(mode: WindowMode) -> crate::arrange::Kind {
    match mode {
        WindowMode::Orb => crate::arrange::Kind::Collapsed,
        WindowMode::Chat => crate::arrange::Kind::PanelBelow,
        WindowMode::ChatUp => crate::arrange::Kind::PanelAbove,
        WindowMode::Menu => crate::arrange::Kind::Menu,
    }
}

/// Work area (physical px) of the monitor the window is on, and the monitor scale.
pub fn work_and_dpi(window: &WebviewWindow) -> Option<(crate::arrange::Rect, f64)> {
    let monitor = window
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| window.primary_monitor().ok().flatten())?;
    let wa = monitor.work_area();
    Some((
        crate::arrange::Rect {
            x: wa.position.x as f64,
            y: wa.position.y as f64,
            w: wa.size.width as f64,
            h: wa.size.height as f64,
        },
        monitor.scale_factor(),
    ))
}

fn compute(window: &WebviewWindow, mode: WindowMode, foot: (f64, f64)) -> Option<(crate::arrange::Layout, f64)> {
    let (work, dpi) = work_and_dpi(window)?;
    let l = crate::arrange::arrange(crate::arrange::Input {
        kind: kind_of(mode),
        zoom: zoom(),
        dpi,
        work,
        foot,
        panel_pref: panel_pref_for(window.label()),
    });
    Some((l, dpi))
}

fn store_page(label: &str, mode: WindowMode, l: &crate::arrange::Layout, foot: (f64, f64)) -> PageLayout {
    let panel = l.panel.unwrap_or(crate::arrange::Rect { x: 0.0, y: 0.0, w: 0.0, h: 0.0 });
    let page = PageLayout {
        mode: mode.name(),
        zoom: zoom(),
        slot_top: l.slot_top,
        foot_y: l.foot.1,
        panel_x: panel.x,
        panel_y: panel.y,
        panel_w: panel.w,
        panel_h: panel.h,
    };
    anchor_update(label, |a| {
        a.page = Some(page.clone());
        a.foot = Some(foot);
    });
    if l.panel.is_some() {
        set_panel_size(panel.w, panel.h);
    }
    page
}

/// Put the window where `arrange` says for `mode`, anchored at `foot` (screen, physical px).
/// Returns the page layout.
/// Screen rectangle (physical px) of the collapsed orb window around foot.
pub fn collapsed_rect(window: &WebviewWindow, foot: (f64, f64)) -> Option<(i32, i32, i32, i32)> {
    let (l, _) = compute(window, WindowMode::Orb, foot)?;
    Some((l.window.x.round() as i32, l.window.y.round() as i32, l.window.w.round() as i32, l.window.h.round() as i32))
}

pub fn place_arranged(app: &tauri::AppHandle, window: &WebviewWindow, mode: WindowMode, foot: (f64, f64)) -> Result<PageLayout, String> {
    let (l, _) = compute(window, mode, foot).ok_or("No monitor found")?;
    set_rect(
        window,
        l.window.x.round() as i32,
        l.window.y.round() as i32,
        l.window.w.round() as i32,
        l.window.h.round() as i32,
    )?;
    let page = store_page(window.label(), mode, &l, foot);
    let _ = app.emit_to(window.label(), "orb-layout", page.clone());
    Ok(page)
}

/// The anchor foot: remembered, or read from the window for `mode`.
pub fn anchor_foot(window: &WebviewWindow, mode: WindowMode) -> Option<(f64, f64)> {
    if let Some(foot) = anchor_get(window.label()).foot {
        return Some(foot);
    }
    read_foot(window, mode)
}

/// Work out the foot from where the window is now (used after the user dragged it).
pub fn read_foot(window: &WebviewWindow, mode: WindowMode) -> Option<(f64, f64)> {
    let pos = window.outer_position().ok()?;
    let size = window.outer_size().ok()?;
    let dpi = window.scale_factor().ok()?;
    let page = last_page_layout(window.label()).filter(|p| p.mode == mode.name());
    let z = zoom();
    let foot_y = match page {
        Some(p) => p.foot_y,
        None => match mode {
            WindowMode::ChatUp => size.height as f64 / dpi - crate::arrange::below_foot(z),
            WindowMode::Menu => size.height as f64 / dpi / 2.0 + (crate::arrange::SLOT_FOOT - crate::arrange::SLOT / 2.0),
            _ => (crate::arrange::SLOT_FOOT + crate::arrange::BOB) * z,
        },
    };
    Some((pos.x as f64 + size.width as f64 / 2.0, pos.y as f64 + foot_y * dpi))
}

/// The window was moved (drag, physics): remember the new foot.
pub fn note_moved(window: &WebviewWindow, mode: WindowMode) {
    if let Some(foot) = read_foot(window, mode) {
        anchor_update(window.label(), |a| a.foot = Some(foot));
    }
}

/// First launch: seat the companion on the taskbar at the remembered x.
pub fn seat_collapsed(app: &tauri::AppHandle, window: &WebviewWindow, rest_x: Option<i32>) -> Result<(), String> {
    let (work, dpi) = work_and_dpi(window).ok_or("No monitor found")?;
    let (cw, _) = collapsed_size();
    let margin = 28.0 * dpi;
    let cx = rest_x
        .map(|x| x as f64 + cw * dpi / 2.0)
        .unwrap_or(work.x + work.w - margin - cw * dpi / 2.0);
    let foot = (cx, crate::arrange::seat_foot_y(work, dpi));
    place_arranged(app, window, WindowMode::Orb, foot).map(|_| ())
}

#[cfg(test)]
mod collapsed_clamp_tests {
    use super::clamp_collapsed_coords;

    #[test]
    fn foot_never_drops_below_floor_and_horizontal_stays_pinned() {
        let area = (0, 50, 2880, 1750);
        let scale = 2.0;
        for z in [1.0, 1.1, 1.5] {
            let w = (crate::arrange::AURA_W * z * scale).round() as i32;
            let foot_in = crate::arrange::collapsed_above_foot(z);
            let seat = (area.1 + area.3) as f64 - crate::arrange::SEAT_GAP * scale;
            let (cx, cy) = clamp_collapsed_coords(1000, 2200, w, area, z, scale);
            assert_eq!(cx, 1000, "horizontal x must not shift when inside work area");
            let clamped_foot = cy as f64 + foot_in * scale;
            assert!(
                (clamped_foot - seat).abs() <= 1.0,
                "z={z}: foot {clamped_foot} must rest on seat {seat}"
            );
            let win_h = ((crate::arrange::AURA_ABOVE_FOOT + crate::arrange::AURA_BELOW_FOOT) * z * scale).round();
            assert!(
                cy as f64 + win_h > (area.1 + area.3) as f64,
                "z={z}: transparent lower-corona margin should extend below floor"
            );
        }
    }
}
