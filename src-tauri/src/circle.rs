//! "Circle to snip": hold Ctrl+Shift and draw around something with the left button.
//!
//! The keyboard hook that already exists for Right Shift (rshift.rs) tracks Ctrl and Shift.
//! Only while both are down does it ask its thread to install a low-level mouse hook, and the
//! hook comes out again as soon as either key is released (or the stroke ends). At idle no
//! mouse hook exists at all.
//!
//! While drawing, the button presses are swallowed so the app underneath never gets a click;
//! moves pass through so the cursor still follows the hand. A Ctrl+Shift+click with no real
//! stroke is replayed as a normal click, so range selection in other apps keeps working.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::winctx::{self, WindowShot};

/// Settings switch "Circle to snip (Ctrl+Shift + draw)".
pub static ENABLED: AtomicBool = AtomicBool::new(true);
/// Ctrl and Shift are both down, as the keyboard hook saw it.
pub static KEYS_HELD: AtomicBool = AtomicBool::new(false);
/// A stroke is in progress (button down while the keys were held).
pub static DRAWING: AtomicBool = AtomicBool::new(false);

static APP: OnceLock<tauri::AppHandle> = OnceLock::new();
static POINTS: Mutex<Vec<(i32, i32)>> = Mutex::new(Vec::new());

pub const PAD: i32 = 8;
pub const MIN_SIDE: i32 = 24;
/// Shorter than this (in pixels of path) is a click, not a stroke.
pub const CLICK_PATH: f64 = 10.0;

pub fn init(app: tauri::AppHandle) {
    let _ = APP.set(app);
}

/// Bounding box of the stroke, padded, at least MIN_SIDE square, kept on the virtual screen.
pub fn snip_rect(points: &[(i32, i32)], screen: (i32, i32, i32, i32)) -> Option<(i32, i32, i32, i32)> {
    let first = points.first()?;
    let (mut l, mut t, mut r, mut b) = (first.0, first.1, first.0, first.1);
    for &(x, y) in points {
        l = l.min(x);
        t = t.min(y);
        r = r.max(x);
        b = b.max(y);
    }
    let (mut l, mut t, mut r, mut b) = (l - PAD, t - PAD, r + PAD, b + PAD);
    if r - l < MIN_SIDE {
        let grow = MIN_SIDE - (r - l);
        l -= grow / 2;
        r += grow - grow / 2;
    }
    if b - t < MIN_SIDE {
        let grow = MIN_SIDE - (b - t);
        t -= grow / 2;
        b += grow - grow / 2;
    }
    let (sl, st, sr, sb) = screen;
    let (l, t, r, b) = (l.max(sl), t.max(st), r.min(sr), b.min(sb));
    (r - l >= 8 && b - t >= 8).then_some((l, t, r, b))
}

pub fn path_length(points: &[(i32, i32)]) -> f64 {
    points
        .windows(2)
        .map(|pair| {
            let (dx, dy) = ((pair[1].0 - pair[0].0) as f64, (pair[1].1 - pair[0].1) as f64);
            (dx * dx + dy * dy).sqrt()
        })
        .sum()
}

/// Called from the keyboard hook whenever Ctrl/Shift change. Returns true when the mouse hook
/// should exist.
pub fn want_mouse_hook() -> bool {
    (ENABLED.load(Ordering::Relaxed) && KEYS_HELD.load(Ordering::Relaxed)) || DRAWING.load(Ordering::Relaxed)
}

/// Stroke finished: turn it into a capture (on its own thread, never in the hook).
fn finish(points: Vec<(i32, i32)>) {
    std::thread::spawn(move || {
        let Some(app) = APP.get() else { return };
        if path_length(&points) < CLICK_PATH {
            replay_click();
            return;
        }
        use tauri::Emitter;
        let screen = virtual_screen();
        let Some((l, t, r, b)) = snip_rect(&points, screen) else { return };
        let _ = app.emit_to(crate::buddies::active_chat(app), "area-start", ());
        // Let the stroke overlay disappear before the screen is copied.
        std::thread::sleep(std::time::Duration::from_millis(90));
        match winctx::capture_area(l, t, r, b).and_then(winctx::encode_jpeg) {
            Ok((data_url, width, height)) => {
                let shot = WindowShot {
                    data_url,
                    title: "Screen area".into(),
                    process: String::new(),
                    url: None,
                    width,
                    height,
                };
                let _ = app.emit_to(crate::buddies::active_chat(app), "area-shot", shot);
            }
            Err(err) => {
                let _ = app.emit_to(crate::buddies::active_chat(app), "window-shot-error", err);
            }
        }
    });
}

#[cfg(windows)]
fn virtual_screen() -> (i32, i32, i32, i32) {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
    };
    unsafe {
        let (x, y) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
        (x, y, x + GetSystemMetrics(SM_CXVIRTUALSCREEN), y + GetSystemMetrics(SM_CYVIRTUALSCREEN))
    }
}

#[cfg(not(windows))]
fn virtual_screen() -> (i32, i32, i32, i32) {
    (0, 0, 0, 0)
}

/// A Ctrl+Shift+click without a stroke: give the app its click back.
#[cfg(windows)]
fn replay_click() {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEINPUT, SendInput,
    };
    let make = |flags| INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: flags, ..Default::default() } },
    };
    let inputs = [make(MOUSEEVENTF_LEFTDOWN), make(MOUSEEVENTF_LEFTUP)];
    unsafe {
        SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

#[cfg(not(windows))]
fn replay_click() {}

/// The WH_MOUSE_LL callback. Kept tiny: Windows drops slow hooks.
#[cfg(windows)]
pub unsafe extern "system" fn mouse_proc(
    code: i32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use crate::overlay;
    use windows::Win32::Foundation::LRESULT;
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    use windows::Win32::UI::WindowsAndMessaging::{CallNextHookEx, MSLLHOOKSTRUCT};
    const WM_MOUSEMOVE: usize = 0x0200;
    const WM_LBUTTONDOWN: usize = 0x0201;
    const WM_LBUTTONUP: usize = 0x0202;
    const LLMHF_INJECTED: u32 = 0x1;
    if code >= 0 {
        let info = unsafe { *(lparam.0 as *const MSLLHOOKSTRUCT) };
        let injected = info.flags & LLMHF_INJECTED != 0;
        let (x, y) = (info.pt.x, info.pt.y);
        match wparam.0 {
            WM_LBUTTONDOWN if !injected && ENABLED.load(Ordering::Relaxed) && KEYS_HELD.load(Ordering::Relaxed) => {
                // Double-check the keys really are down, so a missed key-up can never eat clicks.
                let ctrl = unsafe { GetAsyncKeyState(0x11) } < 0;
                let shift = unsafe { GetAsyncKeyState(0x10) } < 0;
                if ctrl && shift {
                    DRAWING.store(true, Ordering::SeqCst);
                    let mut points = POINTS.lock().expect("circle");
                    points.clear();
                    points.push((x, y));
                    overlay::stroke_begin();
                    overlay::stroke_point(x, y);
                    return LRESULT(1);
                }
                KEYS_HELD.store(false, Ordering::SeqCst);
            }
            WM_MOUSEMOVE if DRAWING.load(Ordering::Relaxed) => {
                let mut points = POINTS.lock().expect("circle");
                if points.last() != Some(&(x, y)) && points.len() < 20_000 {
                    points.push((x, y));
                    overlay::stroke_point(x, y);
                }
            }
            WM_LBUTTONUP if !injected && DRAWING.load(Ordering::Relaxed) => {
                DRAWING.store(false, Ordering::SeqCst);
                let points = std::mem::take(&mut *POINTS.lock().expect("circle"));
                overlay::stroke_end();
                finish(points);
                crate::rshift::mouse_hook_changed();
                return LRESULT(1);
            }
            _ => {}
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pads_and_enforces_a_minimum() {
        let screen = (0, 0, 2560, 1080);
        assert_eq!(snip_rect(&[(100, 100), (200, 150)], screen), Some((92, 92, 208, 158)));
        let tiny = snip_rect(&[(500, 500), (502, 501)], screen).unwrap();
        assert!(tiny.2 - tiny.0 >= MIN_SIDE && tiny.3 - tiny.1 >= MIN_SIDE);
        assert_eq!(snip_rect(&[(2, 2), (40, 40)], screen).unwrap().0, 0);
    }

    #[test]
    fn short_paths_are_clicks() {
        assert!(path_length(&[(0, 0), (3, 4)]) < CLICK_PATH);
        assert!(path_length(&[(0, 0), (30, 40)]) > CLICK_PATH);
    }
}
