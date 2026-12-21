#![cfg_attr(not(windows), allow(dead_code))]
//! Right Shift as a push-to-talk key.
//!
//! The global-shortcut plugin cannot bind a modifier by itself, so Windows
//! installs a low-level keyboard hook. The hook only does real work while
//! Right Shift is down: typing normally never wakes the worker thread, and
//! no key other than Right Shift is ever recorded or logged.
//!
//! Hold Right Shift alone for 250ms to start listening. Release to send.
//! Another key pressed during the hold means it was a capital letter, so
//! nothing starts (or a running recording is cancelled).
//!
//! Events are written to `ptt.log` next to settings.json so a failure can be
//! diagnosed without a debugger (the app has no console window).

#[cfg(windows)]
use std::sync::mpsc::RecvTimeoutError;
#[cfg(windows)]
use std::time::{Duration, Instant};

pub const HOLD_MS: u64 = 250;

/// v0.8.13: Settings > Shortcuts can turn the Right Shift hold-to-talk off.
pub static TALK_ENABLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
/// v0.8.13: while a shortcut is being recorded in Settings, no key may start a recording or run an action.
pub static SUSPENDED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

// ---- v0.8.15: modifier keys bound on their own ("Right Ctrl", "Left Alt"...) ----
// The shortcut plugin cannot register a bare modifier, so these ride the same low-level keyboard
// hook as Right Shift push-to-talk. A bare key fires when it is pressed and released with no other
// key in between ("a tap"). Bound to the push-to-talk row it works as hold-to-talk instead.

/// The bindable modifier keys, in the order of the bit mask below.
pub const BARE_NAMES: [&str; 8] = ["Left Ctrl", "Right Ctrl", "Left Alt", "Right Alt", "Left Shift", "Right Shift", "Left Win", "Right Win"];
/// Index of "Right Shift" in `BARE_NAMES`.
pub const RIGHT_SHIFT: usize = 5;
/// Which of the eight keys are bound (bit per key); the hook reads this without a lock.
pub static BARE_MASK: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
/// What each bound key does: "toggle", "talk", "snip"... or an ability id.
pub static BARE_IDS: std::sync::Mutex<[Option<String>; 8]> = std::sync::Mutex::new([const { None }; 8]);

/// Which bare modifier a chord is ("Right Ctrl", "rightctrl", "ControlRight"...), if it is one.
pub fn bare_index(chord: &str) -> Option<usize> {
    let key: String = chord.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
    let pairs: [(&str, &str); 8] = [
        ("leftctrl", "ctrlleft"),
        ("rightctrl", "ctrlright"),
        ("leftalt", "altleft"),
        ("rightalt", "altright"),
        ("leftshift", "shiftleft"),
        ("rightshift", "shiftright"),
        ("leftwin", "winleft"),
        ("rightwin", "winright"),
    ];
    let key = key.replace("control", "ctrl").replace("windows", "win").replace("super", "win").replace("meta", "win");
    pairs.iter().position(|(a, b)| key == *a || key == *b)
}

pub fn bare_clear() {
    if let Ok(mut ids) = BARE_IDS.lock() {
        *ids = [const { None }; 8];
    }
    BARE_MASK.store(0, std::sync::atomic::Ordering::SeqCst);
}

pub fn bare_bind(index: usize, id: &str) {
    if index >= 8 {
        return;
    }
    if let Ok(mut ids) = BARE_IDS.lock() {
        ids[index] = Some(id.to_string());
        BARE_MASK.fetch_or(1 << index, std::sync::atomic::Ordering::SeqCst);
    }
}

fn bare_id(index: u8) -> Option<String> {
    BARE_IDS.lock().ok().and_then(|ids| ids.get(index as usize).cloned().flatten())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TalkMode {
    Hold,
    Toggle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShiftMsg {
    Down,
    Up,
    Other,
    /// A bound bare modifier went down (index in `BARE_NAMES`).
    BareDown(u8),
    /// It came up; the flag says nothing else was pressed in between.
    BareUp(u8, bool),
    /// Another key arrived while a bound bare modifier was down.
    BareOther,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TalkEffect {
    None,
    Start,
    Stop,
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Idle,
    Holding,
    Recording,
    Cancelled,
}

pub struct TalkMachine {
    mode: TalkMode,
    phase: Phase,
}

impl TalkMachine {
    pub fn new(mode: TalkMode) -> Self {
        Self {
            mode,
            phase: Phase::Idle,
        }
    }

    /// Right Shift went down. Key repeat while it is already involved is ignored.
    pub fn on_down(&mut self) {
        if self.phase == Phase::Idle {
            self.phase = Phase::Holding;
        }
    }

    /// Another key arrived while Right Shift is involved.
    pub fn on_other(&mut self) -> TalkEffect {
        let effect = if self.phase == Phase::Recording {
            TalkEffect::Cancel
        } else {
            TalkEffect::None
        };
        if self.phase != Phase::Idle {
            self.phase = Phase::Cancelled;
        }
        effect
    }

    /// 250ms passed and Right Shift is still down. Only hold mode starts here;
    /// toggle mode waits for the release.
    pub fn on_hold_elapsed(&mut self) -> TalkEffect {
        if self.phase == Phase::Holding && self.mode == TalkMode::Hold {
            self.phase = Phase::Recording;
            TalkEffect::Start
        } else {
            TalkEffect::None
        }
    }

    pub fn on_up(&mut self) -> TalkEffect {
        let (effect, next) = match (self.mode, self.phase) {
            (_, Phase::Recording) => (TalkEffect::Stop, Phase::Idle),
            (TalkMode::Toggle, Phase::Holding) => (TalkEffect::Start, Phase::Recording),
            _ => (TalkEffect::None, Phase::Idle),
        };
        // Toggle mode: a recording that was started by a tap keeps going
        // until the next tap, so the release of the *starting* tap must not stop it.
        self.phase = next;
        effect
    }

    pub fn is_idle(&self) -> bool {
        self.phase == Phase::Idle
    }

    pub fn is_holding(&self) -> bool {
        self.phase == Phase::Holding
    }

    /// A hold is in progress or recording: a capital letter now means something.
    pub fn is_active(&self) -> bool {
        matches!(self.phase, Phase::Holding | Phase::Recording)
    }
}

#[cfg(windows)]
pub fn start(app: tauri::AppHandle) {
    std::thread::spawn(move || {
        log(&app, "starting Right Shift hook");
        if let Err(err) = install(app.clone()) {
            log(&app, &format!("Right Shift hook was NOT installed: {err}. Ctrl+Shift+V still works."));
        }
    });
}

#[cfg(not(windows))]
pub fn start(_app: tauri::AppHandle) {}

/// Append one line to ptt.log (kept under about 100 KB). Never logs typed keys.
pub fn log(app: &tauri::AppHandle, text: &str) {
    use std::io::Write;
    use tauri::Manager;
    let Ok(dir) = app.path().app_config_dir() else {
        return;
    };
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("ptt.log");
    if std::fs::metadata(&path).map(|m| m.len() > 100_000).unwrap_or(false) {
        let _ = std::fs::remove_file(&path);
    }
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        // v0.8.27: file names only, never a full path.
        let _ = writeln!(file, "{millis} {}", crate::diag::scrub_paths(text));
    }
}

/// State shared by the hook callback, the worker thread and the 50ms check.
#[cfg(windows)]
mod win {
    use super::ShiftMsg;
    use std::sync::atomic::{AtomicBool, AtomicU64};
    use std::sync::OnceLock;

    pub static TX: OnceLock<std::sync::mpsc::SyncSender<ShiftMsg>> = OnceLock::new();
    /// Right Shift is down, as the hook (or the 50ms check) last saw it.
    pub static RSHIFT_DOWN: AtomicBool = AtomicBool::new(false);
    /// Longest time (ms) the rest of the hook chain took on a key event since the last report.
    pub static SLOW_MS: AtomicU64 = AtomicU64::new(0);

    /// Diagnostics only: how many key events the hook has seen, how many were Right Shift,
    /// and when it last ran (ms since the Unix epoch). No key values are kept.
    pub static HOOK_CALLS: AtomicU64 = AtomicU64::new(0);
    pub static HOOK_RSHIFT: AtomicU64 = AtomicU64::new(0);
    pub static HOOK_LAST_MS: AtomicU64 = AtomicU64::new(0);

    pub fn now_ms() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    }

    /// Thread id of the hook thread, so the 50ms check can ask it to re-install the hook.
    pub static HOOK_THREAD: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

    #[link(name = "user32")]
    unsafe extern "system" {
        pub unsafe fn GetAsyncKeyState(vkey: i32) -> i16;
        pub unsafe fn PostThreadMessageW(thread: u32, msg: u32, wparam: usize, lparam: isize) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub unsafe fn GetCurrentThreadId() -> u32;
        pub unsafe fn GetCurrentThread() -> isize;
        pub unsafe fn SetThreadPriority(thread: isize, priority: i32) -> i32;
    }

    /// Posted to the hook thread to make it drop and re-create the hook.
    pub const REINSTALL: u32 = 0x8000;
    /// Posted to the hook thread to add or remove the circle-to-snip mouse hook.
    pub const MOUSE_EVAL: u32 = 0x8001;
    /// Ctrl and Shift held, as bits: 1 = left, 2 = right.
    pub static CTRL_BITS: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
    pub static SHIFT_BITS: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
    /// Bound bare modifiers currently down (bit per `BARE_NAMES` entry), and the one that is down
    /// alone and could still turn out to be a tap (-1 = none).
    pub static BARE_HELD: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
    pub static BARE_PENDING: std::sync::atomic::AtomicI8 = std::sync::atomic::AtomicI8::new(-1);

    pub fn send(msg: ShiftMsg) {
        if let Some(tx) = TX.get() {
            let _ = tx.try_send(msg);
        }
    }
}

/// Ask the hook thread to add or remove the circle-to-snip mouse hook.
#[cfg(windows)]
pub fn mouse_hook_changed() {
    let thread = win::HOOK_THREAD.load(std::sync::atomic::Ordering::SeqCst);
    if thread != 0 {
        unsafe { win::PostThreadMessageW(thread, win::MOUSE_EVAL, 0, 0) };
    }
}

#[cfg(not(windows))]
pub fn mouse_hook_changed() {}

/// Which bare modifier a key event is, as an index into `BARE_NAMES`.
#[cfg(windows)]
fn bare_vk_index(vk: u32, scan: u32, extended: bool) -> Option<usize> {
    Some(match vk {
        0xA2 => 0,
        0xA3 => 1,
        0xA4 => 2,
        0xA5 => 3,
        0xA0 => 4,
        0xA1 => 5,
        0x5B => 6,
        0x5C => 7,
        0x11 => if extended { 1 } else { 0 },
        0x12 => if extended { 3 } else { 2 },
        0x10 => if scan == 0x36 { 5 } else { 4 },
        _ => return None,
    })
}

#[cfg(windows)]
fn bare_cancel_pending() {
    use std::sync::atomic::Ordering::SeqCst;
    if win::BARE_PENDING.swap(-1, SeqCst) >= 0 {
        win::send(ShiftMsg::BareOther);
    }
}

/// Hook side of the bare-modifier bindings: cheap, lock-free, and silent unless a bound key is involved.
#[cfg(windows)]
fn bare_event(vk: u32, scan: u32, extended: bool, down: bool) {
    use std::sync::atomic::Ordering::SeqCst;
    const VKS: [i32; 8] = [0xA2, 0xA3, 0xA4, 0xA5, 0xA0, 0xA1, 0x5B, 0x5C];
    let mask = BARE_MASK.load(SeqCst);
    let index = bare_vk_index(vk, scan, extended);
    if down {
        match index {
            Some(i) => {
                let bit = 1u8 << i;
                let mut held = win::BARE_HELD.load(SeqCst);
                // A missed key-up must not leave a key "held" for ever: trust the keyboard state.
                for (k, code) in VKS.iter().enumerate() {
                    let b = 1u8 << k;
                    if held & b != 0 && b != bit && unsafe { win::GetAsyncKeyState(*code) } >= 0 {
                        held &= !b;
                        win::BARE_HELD.fetch_and(!b, SeqCst);
                    }
                }
                let before = win::BARE_HELD.fetch_or(bit, SeqCst);
                if before & bit == 0 {
                    // First press, not key repeat. A tap needs this key alone.
                    if held == 0 && mask & bit != 0 {
                        win::BARE_PENDING.store(i as i8, SeqCst);
                        win::send(ShiftMsg::BareDown(i as u8));
                    } else {
                        bare_cancel_pending();
                    }
                }
            }
            None => bare_cancel_pending(),
        }
    } else if let Some(i) = index {
        let bit = 1u8 << i;
        win::BARE_HELD.fetch_and(!bit, SeqCst);
        let solo = win::BARE_PENDING.compare_exchange(i as i8, -1, SeqCst, SeqCst).is_ok();
        if mask & bit != 0 {
            win::send(ShiftMsg::BareUp(i as u8, solo));
        }
    }
}

/// Ctrl/Shift bookkeeping for circle to snip. `extended` is the LLKHF_EXTENDED flag.
#[cfg(windows)]
fn track_modifiers(vk: u32, scan: u32, extended: bool, down: bool) {
    use std::sync::atomic::Ordering;
    let (bits, bit) = match vk {
        0xA2 => (&win::CTRL_BITS, 1u8),
        0xA3 => (&win::CTRL_BITS, 2u8),
        0x11 => (&win::CTRL_BITS, if extended { 2 } else { 1 }),
        0xA0 => (&win::SHIFT_BITS, 1u8),
        0xA1 => (&win::SHIFT_BITS, 2u8),
        0x10 => (&win::SHIFT_BITS, if scan == 0x36 { 2 } else { 1 }),
        _ => return,
    };
    if down {
        bits.fetch_or(bit, Ordering::SeqCst);
    } else {
        bits.fetch_and(!bit, Ordering::SeqCst);
    }
    let held = win::CTRL_BITS.load(Ordering::SeqCst) != 0 && win::SHIFT_BITS.load(Ordering::SeqCst) != 0;
    if crate::circle::KEYS_HELD.swap(held, Ordering::SeqCst) != held {
        mouse_hook_changed();
    }
}

#[cfg(windows)]
fn install(app: tauri::AppHandle) -> Result<(), String> {
    use std::sync::atomic::Ordering;
    use std::sync::mpsc::sync_channel;
    use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, DispatchMessageW, GetMessageW, SetWindowsHookExW, TranslateMessage,
        UnhookWindowsHookEx, KBDLLHOOKSTRUCT, MSG, WH_KEYBOARD_LL, WH_MOUSE_LL,
    };

    let (tx, rx) = sync_channel(64);
    let _ = win::TX.set(tx);

    /// Right Shift as Windows reports it. Normally vkCode is VK_RSHIFT (0xA1)
    /// and the scan code is 0x36. Keyboard software and macro buttons often send
    /// the generic VK_SHIFT (0x10) with scan code 0x36 instead, so the scan code
    /// counts too. Left Shift is scan code 0x2A and never matches.
    fn is_right_shift(vk: u32, scan: u32) -> bool {
        vk == 0xA1 || (scan == 0x36 && (vk == 0x10 || vk == 0xA0))
    }

    unsafe extern "system" fn proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code >= 0 {
            win::HOOK_CALLS.fetch_add(1, Ordering::Relaxed);
            win::HOOK_LAST_MS.store(win::now_ms(), Ordering::Relaxed);
            let info = unsafe { *(lparam.0 as *const KBDLLHOOKSTRUCT) };
            let message = wparam.0 as u32;
            let is_up = message == 0x0101 || message == 0x0105;
            let is_down = message == 0x0100 || message == 0x0104;
            if is_up || is_down {
                track_modifiers(info.vkCode, info.scanCode, info.flags.0 & 0x01 != 0, is_down);
                bare_event(info.vkCode, info.scanCode, info.flags.0 & 0x01 != 0, is_down);
            }
            if is_right_shift(info.vkCode, info.scanCode) {
                win::HOOK_RSHIFT.fetch_add(1, Ordering::Relaxed);
                if is_down {
                    // Key repeat sends Down again while the key is held: only the first counts.
                    if !win::RSHIFT_DOWN.swap(true, Ordering::SeqCst) {
                        win::send(ShiftMsg::Down);
                        // Ctrl+Right Shift is circle to snip, not push-to-talk.
                        if win::CTRL_BITS.load(Ordering::SeqCst) != 0 {
                            win::send(ShiftMsg::Other);
                        }
                    }
                } else if is_up {
                    win::RSHIFT_DOWN.store(false, Ordering::SeqCst);
                    win::send(ShiftMsg::Up);
                }
            } else if is_down && win::RSHIFT_DOWN.load(Ordering::SeqCst) {
                // Only matters while Right Shift is down. Nothing else is kept.
                win::send(ShiftMsg::Other);
            }
        }
        // Time the rest of the chain: other keyboard software (GPU overlays,
        // RGB tools, macro tools) can be slow, and Windows drops events from a
        // hook that takes too long.
        let started = Instant::now();
        let result = unsafe { CallNextHookEx(None, code, wparam, lparam) };
        let took = started.elapsed().as_millis() as u64;
        if took >= 50 {
            win::SLOW_MS.fetch_max(took, Ordering::Relaxed);
        }
        result
    }

    // Worker: owns the push-to-talk state machine, the 250ms hold timer and the bare-modifier bindings.
    let app_for_loop = app.clone();
    std::thread::spawn(move || {
        let mut machine = TalkMachine::new(TalkMode::Hold);
        let mut deadline: Option<Instant> = None;
        // v0.8.15: a bare modifier bound to push-to-talk (other than Right Shift): hold it 250 ms to talk.
        let mut bare_deadline: Option<(Instant, u8)> = None;
        let mut bare_talking: Option<u8> = None;
        loop {
            let next = match (deadline, bare_deadline.map(|(at, _)| at)) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            let received = match next {
                Some(at) => rx.recv_timeout(at.saturating_duration_since(Instant::now())),
                None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match received {
                Ok(ShiftMsg::Down) => {
                    if machine.is_idle() {
                        // Pick up the current Settings choice at the start of each press.
                        machine = TalkMachine::new(talk_mode_now(&app_for_loop));
                    }
                    machine.on_down();
                    log(&app_for_loop, "right shift down");
                    deadline = machine
                        .is_holding()
                        .then(|| Instant::now() + Duration::from_millis(HOLD_MS));
                }
                Ok(ShiftMsg::Other) => {
                    let was_active = machine.is_active();
                    let effect = machine.on_other();
                    if was_active {
                        log(&app_for_loop, "another key during right shift");
                    }
                    deadline = None;
                    emit(&app_for_loop, effect);
                }
                Ok(ShiftMsg::Up) => {
                    log(&app_for_loop, "right shift up");
                    deadline = None;
                    let effect = machine.on_up();
                    emit(&app_for_loop, effect);
                }
                Ok(ShiftMsg::BareDown(i)) => {
                    if bare_id(i).as_deref() == Some("talk") {
                        bare_deadline = Some((Instant::now() + Duration::from_millis(HOLD_MS), i));
                    }
                }
                Ok(ShiftMsg::BareUp(i, solo)) => {
                    if bare_talking == Some(i) {
                        bare_talking = None;
                        bare_deadline = None;
                        bare_ptt(&app_for_loop, BARE_NAMES[i as usize], false);
                    } else {
                        if bare_deadline.map(|(_, k)| k) == Some(i) {
                            bare_deadline = None;
                        }
                        if solo {
                            if let Some(id) = bare_id(i) {
                                if id != "talk" {
                                    bare_tap(&app_for_loop, BARE_NAMES[i as usize], &id);
                                }
                            }
                        }
                    }
                }
                Ok(ShiftMsg::BareOther) => {
                    bare_deadline = None;
                    if let Some(i) = bare_talking.take() {
                        log(&app_for_loop, &format!("another key during {}: push-to-talk cancelled", BARE_NAMES[i as usize]));
                        if !SUSPENDED.load(std::sync::atomic::Ordering::SeqCst) {
                            use tauri::Emitter;
                            let _ = app_for_loop.emit_to(crate::buddies::ptt_chat(&app_for_loop, false), "ptt-cancel", true);
                        }
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    let now = Instant::now();
                    if let Some((at, i)) = bare_deadline {
                        if at <= now {
                            bare_deadline = None;
                            bare_talking = Some(i);
                            bare_ptt(&app_for_loop, BARE_NAMES[i as usize], true);
                        }
                    }
                    if let Some(at) = deadline {
                        if at <= now {
                            deadline = None;
                            let effect = machine.on_hold_elapsed();
                            emit(&app_for_loop, effect);
                        }
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    });
    // Safety net, every 50ms: Windows can skip a hook event when another
    // program's hook is slow. Without this a missed key-up leaves Sidekix thinking
    // Right Shift is held (every later key looks like "another key" and the
    // next press is ignored), and a missed key-down means no listening at all.
    // Two checks in a row must agree before it acts, so a normal press or
    // release (where the hook is first by a few microseconds) never trips it.
    let app_for_poll = app.clone();
    std::thread::spawn(move || {
        let mut missed_down = 0u8;
        let mut missed_up = 0u8;
        let mut baseline = [false; 256];
        let mut tracking = false;
        let mut other_sent = false;
        let mut last_reinstall = Instant::now()
            .checked_sub(Duration::from_secs(60))
            .unwrap_or_else(Instant::now);
        let mut ask_reinstall = |app: &tauri::AppHandle| {
            if last_reinstall.elapsed() >= Duration::from_secs(5) {
                last_reinstall = Instant::now();
                let thread = win::HOOK_THREAD.load(Ordering::SeqCst);
                // A hook that has never run is still waiting to come alive:
                // re-installing it would only restart that wait. Only a hook that
                // worked and then went quiet is worth re-creating.
                if thread != 0 && win::HOOK_CALLS.load(Ordering::Relaxed) > 0 {
                    log(app, "asking the hook thread to re-install the keyboard hook");
                    unsafe { win::PostThreadMessageW(thread, win::REINSTALL, 0, 0) };
                }
            }
        };
        loop {
            std::thread::sleep(Duration::from_millis(50));
            let slow = win::SLOW_MS.swap(0, Ordering::Relaxed);
            if slow > 0 {
                log(&app_for_poll, &format!("slow keyboard hook chain: {slow} ms (another program's hook)"));
            }
            let flagged = win::RSHIFT_DOWN.load(Ordering::SeqCst);
            let physical_right = unsafe { win::GetAsyncKeyState(0xA1) } < 0;
            let any_shift = unsafe { win::GetAsyncKeyState(0x10) } < 0;

            // While Right Shift is held, notice any other key that goes down
            // (a capital letter) even if the hook is not delivering. Keys that
            // were already down when the hold began are ignored, so a stuck or
            // phantom key can never block push-to-talk.
            if flagged || physical_right {
                if !tracking {
                    tracking = true;
                    other_sent = false;
                    for vk in 8usize..255 {
                        baseline[vk] = unsafe { win::GetAsyncKeyState(vk as i32) } < 0;
                    }
                } else if !other_sent {
                    for vk in 8usize..255 {
                        if matches!(vk, 0x10 | 0xA0 | 0xA1) || baseline[vk] {
                            continue;
                        }
                        if unsafe { win::GetAsyncKeyState(vk as i32) } < 0 {
                            other_sent = true;
                            win::send(ShiftMsg::Other);
                            break;
                        }
                    }
                }
            } else {
                tracking = false;
            }
            if physical_right && !flagged {
                missed_down += 1;
                if missed_down >= 2 {
                    missed_down = 0;
                    win::RSHIFT_DOWN.store(true, Ordering::SeqCst);
                    log(
                        &app_for_poll,
                        &format!(
                            "recovered a missed Right Shift down (hook has run {} times, {} for Right Shift, last {} ms ago)",
                            win::HOOK_CALLS.load(Ordering::Relaxed),
                            win::HOOK_RSHIFT.load(Ordering::Relaxed),
                            win::now_ms().saturating_sub(win::HOOK_LAST_MS.load(Ordering::Relaxed))
                        ),
                    );
                    win::send(ShiftMsg::Down);
                    ask_reinstall(&app_for_poll);
                }
            } else {
                missed_down = 0;
            }
            if flagged && !any_shift {
                missed_up += 1;
                if missed_up >= 2 {
                    missed_up = 0;
                    win::RSHIFT_DOWN.store(false, Ordering::SeqCst);
                    log(&app_for_poll, "recovered a missed Right Shift up");
                    win::send(ShiftMsg::Up);
                    ask_reinstall(&app_for_poll);
                }
            } else {
                missed_up = 0;
            }
        }
    });

    unsafe {
        // A hook that is slow to answer is skipped by Windows, so this thread
        // runs at high priority. It does almost nothing, so that costs nothing.
        win::HOOK_THREAD.store(win::GetCurrentThreadId(), Ordering::SeqCst);
        let _ = win::SetThreadPriority(win::GetCurrentThread(), 15);
        let mut hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(proc), None, 0)
            .map_err(|err| format!("{err}"))?;
        log(&app, "Right Shift hook installed");
        let mut msg = MSG::default();
        let mut mouse: Option<windows::Win32::UI::WindowsAndMessaging::HHOOK> = None;
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if msg.message == win::MOUSE_EVAL {
                let want = crate::circle::want_mouse_hook();
                if want && mouse.is_none() {
                    mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(crate::circle::mouse_proc), None, 0).ok();
                } else if !want {
                    if let Some(hook) = mouse.take() {
                        let _ = UnhookWindowsHookEx(hook);
                    }
                }
                continue;
            }
            if msg.message == win::REINSTALL {
                let _ = UnhookWindowsHookEx(hook);
                match SetWindowsHookExW(WH_KEYBOARD_LL, Some(proc), None, 0) {
                    Ok(fresh) => {
                        hook = fresh;
                        log(&app, "Right Shift hook re-installed");
                    }
                    Err(err) => {
                        log(&app, &format!("could not re-install the hook: {err}"));
                        return Err(format!("{err}"));
                    }
                }
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    log(&app, "Right Shift message loop ended");
    Ok(())
}

#[cfg(windows)]
fn talk_mode_now(app: &tauri::AppHandle) -> TalkMode {
    if crate::settings::load(app)
        .map(|s| s.talk_mode == "toggle")
        .unwrap_or(false)
    {
        TalkMode::Toggle
    } else {
        TalkMode::Hold
    }
}

#[cfg(windows)]
fn emit(app: &tauri::AppHandle, effect: TalkEffect) {
    use tauri::Emitter;
    use std::sync::atomic::Ordering;
    if effect != TalkEffect::None && (!TALK_ENABLED.load(Ordering::SeqCst) || SUSPENDED.load(Ordering::SeqCst)) {
        log(app, "Right Shift talk is off or paused: ignored");
        return;
    }
    match effect {
        TalkEffect::Start => {
            log(app, "-> ptt start (listening)");
            let _ = app.emit_to(crate::buddies::ptt_chat(app, true), "ptt", true);
        }
        TalkEffect::Stop => {
            log(app, "-> ptt stop (send)");
            let _ = app.emit_to(crate::buddies::ptt_chat(app, false), "ptt", false);
        }
        TalkEffect::Cancel => {
            log(app, "-> ptt cancel");
            let _ = app.emit_to(crate::buddies::ptt_chat(app, false), "ptt-cancel", true);
        }
        TalkEffect::None => {}
    }
}

/// A bare modifier bound to push-to-talk: start or stop listening.
#[cfg(windows)]
fn bare_ptt(app: &tauri::AppHandle, name: &str, start: bool) {
    use tauri::Emitter;
    if SUSPENDED.load(std::sync::atomic::Ordering::SeqCst) {
        log(app, &format!("{name} push-to-talk ignored: shortcuts are paused for recording"));
        return;
    }
    log(app, &format!("{name} {} -> ptt {}", if start { "held" } else { "released" }, if start { "start" } else { "stop" }));
    let _ = app.emit_to(crate::buddies::ptt_chat(app, start), "ptt", start);
}

/// A bare modifier was tapped: run what it is bound to.
#[cfg(windows)]
fn bare_tap(app: &tauri::AppHandle, name: &str, id: &str) {
    if SUSPENDED.load(std::sync::atomic::Ordering::SeqCst) {
        log(app, &format!("{name} tap ignored: shortcuts are paused for recording"));
        return;
    }
    log(app, &format!("{name} tapped -> {id}"));
    crate::run_bare_hotkey(app, id);
}
#[cfg(test)]
mod tests {
    #[test]
    fn bare_modifier_names_map_to_keys() {
        assert_eq!(bare_index("Right Shift"), Some(RIGHT_SHIFT));
        assert_eq!(bare_index("Left Win"), Some(6));
        assert_eq!(bare_index("ControlRight"), Some(1));
        assert_eq!(bare_index("Left Alt"), Some(2));
        assert_eq!(bare_index("Super+K"), None);
        assert_eq!(bare_index("F9"), None);
        assert_eq!(bare_index(""), None);
    }
    use super::*;

    #[test]
    fn a_short_shift_does_not_start_recording() {
        let mut machine = TalkMachine::new(TalkMode::Hold);
        machine.on_down();
        assert_eq!(machine.on_up(), TalkEffect::None);
    }

    #[test]
    fn holding_shift_alone_then_releasing_sends() {
        let mut machine = TalkMachine::new(TalkMode::Hold);
        machine.on_down();
        assert_eq!(machine.on_hold_elapsed(), TalkEffect::Start);
        assert_eq!(machine.on_up(), TalkEffect::Stop);
    }

    #[test]
    fn another_key_cancels_a_capital_letter() {
        let mut machine = TalkMachine::new(TalkMode::Hold);
        machine.on_down();
        assert_eq!(machine.on_other(), TalkEffect::None);
        assert_eq!(machine.on_hold_elapsed(), TalkEffect::None);
        assert_eq!(machine.on_up(), TalkEffect::None);
    }

    #[test]
    fn another_key_during_a_recording_cancels_it() {
        let mut machine = TalkMachine::new(TalkMode::Hold);
        machine.on_down();
        assert_eq!(machine.on_hold_elapsed(), TalkEffect::Start);
        assert_eq!(machine.on_other(), TalkEffect::Cancel);
        assert_eq!(machine.on_up(), TalkEffect::None);
    }

    #[test]
    fn key_repeat_after_a_cancel_does_not_restart() {
        let mut machine = TalkMachine::new(TalkMode::Hold);
        machine.on_down();
        machine.on_other();
        machine.on_down();
        assert_eq!(machine.on_hold_elapsed(), TalkEffect::None);
    }

    #[test]
    fn toggle_mode_starts_and_stops_on_taps() {
        let mut machine = TalkMachine::new(TalkMode::Toggle);
        machine.on_down();
        assert_eq!(machine.on_hold_elapsed(), TalkEffect::None);
        assert_eq!(machine.on_up(), TalkEffect::Start);
        machine.on_down();
        assert_eq!(machine.on_up(), TalkEffect::Stop);
    }
}
