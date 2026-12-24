//! Click-through for transparent areas of the main companion and spawned sidekick (buddy-N)
//! windows on macOS. The webview reports its interactive rectangles (sprite hit circle, open chat
//! panel, menus, toasts, buttons); a lightweight poll compares the global cursor position with
//! those rectangles and toggles `set_ignore_cursor_events` so clicks on transparent parts reach
//! whatever is behind the window.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use serde::Deserialize;
use tauri::{AppHandle, Manager, WebviewWindow};

#[derive(Debug, Clone, Copy, Deserialize)]
pub struct HitRegion {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    #[serde(default)]
    pub circle: bool,
}

static REGIONS: LazyLock<Mutex<HashMap<String, Vec<HitRegion>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static IGNORING: LazyLock<Mutex<HashMap<String, bool>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static STARTED: AtomicBool = AtomicBool::new(false);

pub fn is_companion_label(label: &str) -> bool {
    label == "main" || (label.starts_with("buddy-") && !label.starts_with("buddychat-"))
}

/// True when a point (CSS px, relative to the window's top-left) is inside any interactive region.
pub fn point_hits(px: f64, py: f64, regions: &[HitRegion]) -> bool {
    regions.iter().any(|r| {
        if r.circle {
            let cx = r.x + r.w / 2.0;
            let cy = r.y + r.h / 2.0;
            let radius = r.w.min(r.h) / 2.0;
            let (dx, dy) = (px - cx, py - cy);
            dx * dx + dy * dy <= radius * radius
        } else {
            px >= r.x && px < r.x + r.w && py >= r.y && py < r.y + r.h
        }
    })
}

/// Decide whether the window should ignore cursor events.
/// - No regions reported yet: stay interactive (never lock the user out at startup).
/// - While a mouse button is held: keep the previous state so drags are never interrupted.
pub fn should_ignore(reported: bool, hit: bool, button_down: bool, currently_ignoring: bool) -> bool {
    if !reported {
        return false;
    }
    if button_down {
        return currently_ignoring;
    }
    !hit
}

#[tauri::command]
pub fn companion_hit_regions(window: WebviewWindow, regions: Vec<HitRegion>) {
    let label = window.label().to_string();
    if !is_companion_label(&label) {
        return;
    }
    if let Ok(mut map) = REGIONS.lock() {
        map.insert(label, regions);
    }
}

#[cfg(target_os = "macos")]
fn pressed_buttons() -> usize {
    use objc2_app_kit::NSEvent;
    NSEvent::pressedMouseButtons()
}

#[cfg(not(target_os = "macos"))]
fn pressed_buttons() -> usize {
    0
}

pub fn start(app: &AppHandle) {
    #[cfg(not(target_os = "macos"))]
    {
        let _ = app;
        return;
    }
    #[cfg(target_os = "macos")]
    {
        if STARTED.swap(true, Ordering::SeqCst) {
            return;
        }
        let app = app.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(40));
            let Ok(cursor) = app.cursor_position() else { continue };
            let buttons = pressed_buttons();
            for (label, window) in app.webview_windows() {
                if !is_companion_label(&label) || !window.is_visible().unwrap_or(false) {
                    continue;
                }
                let (Ok(pos), Ok(scale)) = (window.outer_position(), window.scale_factor()) else { continue };
                if scale <= 0.0 {
                    continue;
                }
                let px = (cursor.x - pos.x as f64) / scale;
                let py = (cursor.y - pos.y as f64) / scale;
                let regions = REGIONS.lock().ok().and_then(|m| m.get(&label).cloned());
                let reported = regions.as_ref().is_some_and(|r| !r.is_empty());
                let hit = regions.as_ref().is_some_and(|r| point_hits(px, py, r));
                let current = IGNORING.lock().ok().and_then(|m| m.get(&label).copied()).unwrap_or(false);
                let ignore = should_ignore(reported, hit, buttons != 0, current);
                if ignore != current {
                    if window.set_ignore_cursor_events(ignore).is_ok() {
                        if let Ok(mut m) = IGNORING.lock() {
                            m.insert(label.clone(), ignore);
                        }
                    }
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Collapsed companion ~192x192: .orb-slot at top 6, .orb-hit 132px circle at (24, 24) in the slot.
    fn sprite() -> HitRegion {
        HitRegion { x: 30.0, y: 30.0, w: 132.0, h: 132.0, circle: true }
    }

    #[test]
    fn transparent_strip_above_sprite_passes_through() {
        let r = [sprite()];
        for y in [2.0, 10.0, 20.0, 28.0] {
            let hit = point_hits(96.0, y, &r);
            assert!(!hit, "y={y} above sprite should not be interactive");
            assert!(should_ignore(true, hit, false, false));
        }
    }

    #[test]
    fn inside_sprite_circle_is_interactive() {
        let r = [sprite()];
        let hit = point_hits(96.0, 96.0, &r);
        assert!(hit);
        assert!(!should_ignore(true, hit, false, true));
        // Corner of the hit square is outside the circle.
        assert!(!point_hits(32.0, 32.0, &r));
    }

    #[test]
    fn beside_sprite_passes_through() {
        let r = [sprite()];
        assert!(!point_hits(6.0, 96.0, &r));
        assert!(!point_hits(186.0, 96.0, &r));
        assert!(should_ignore(true, false, false, false));
    }

    #[test]
    fn open_chat_or_menu_regions_are_interactive() {
        let regions = [
            sprite(),
            HitRegion { x: 8.0, y: 176.0, w: 520.0, h: 680.0, circle: false }, // chat panel below
            HitRegion { x: 34.0, y: 4.0, w: 124.0, h: 80.0, circle: false },  // right-click menu at top
        ];
        assert!(point_hits(200.0, 400.0, &regions));
        assert!(point_hits(60.0, 12.0, &regions));
        assert!(!point_hits(530.0, 20.0, &regions));
    }

    #[test]
    fn held_button_keeps_drag_state_and_unreported_stays_interactive() {
        assert!(!should_ignore(true, false, true, false));
        assert!(should_ignore(true, true, true, true));
        assert!(!should_ignore(false, false, false, false));
    }

    #[test]
    fn only_main_and_buddy_windows_are_companions() {
        assert!(is_companion_label("main"));
        assert!(is_companion_label("buddy-1"));
        assert!(!is_companion_label("buddychat-1"));
        assert!(!is_companion_label("island"));
    }
}
