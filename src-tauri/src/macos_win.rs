//! macOS window introspection, Accessibility reading, overlay positioning, and drag-to-stack.
//!
//! Uses direct CoreGraphics, CoreFoundation, ApplicationServices (AXUIElement), and Objective-C
//! FFI so no extra macOS crates are needed. Every window handle (isize) is a CGWindowID
//! (u32 as isize). All rects returned to winctx and latch are in Tauri physical pixels
//! (Quartz logical points multiplied by the main display's backing scale, matching lib.rs
//! mouse::cursor and layout.rs).

#![cfg(target_os = "macos")]

use std::collections::VecDeque;
use std::ffi::{CStr, c_char, c_void};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

type CFTypeRef = *const c_void;
type CFArrayRef = *const c_void;
type CFDictionaryRef = *const c_void;
type CFStringRef = *const c_void;
type CFNumberRef = *const c_void;
type CFBooleanRef = *const c_void;
type CFIndex = isize;
type AXUIElementRef = *const c_void;
type AXValueRef = *const c_void;
type AXError = i32;

const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
const K_CF_NUMBER_SINT32: CFIndex = 3;
const K_CF_NUMBER_SINT64: CFIndex = 4;
const K_CF_NUMBER_FLOAT64: CFIndex = 6;

const K_CG_WINDOW_LIST_OPTION_ALL: u32 = 0;
const K_CG_WINDOW_LIST_OPTION_ON_SCREEN_ONLY: u32 = 1 << 0;
const K_CG_WINDOW_LIST_EXCLUDE_DESKTOP_ELEMENTS: u32 = 1 << 4;
const K_CG_NULL_WINDOW_ID: u32 = 0;

const K_CG_EVENT_SOURCE_COMBINED: i32 = 0;
const K_CG_EVENT_FLAG_SHIFT: u64 = 0x0002_0000;
const K_CG_EVENT_FLAG_CONTROL: u64 = 0x0004_0000;

const K_AX_ERROR_SUCCESS: AXError = 0;
const K_AX_VALUE_CGPOINT: u32 = 1;
const K_AX_VALUE_CGSIZE: u32 = 2;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
struct CGPoint {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
struct CGSize {
    width: f64,
    height: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
struct CGRect {
    origin: CGPoint,
    size: CGSize,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct NSRect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    unsafe fn CFRelease(cf: CFTypeRef);
    unsafe fn CFRetain(cf: CFTypeRef) -> CFTypeRef;
    unsafe fn CFGetTypeID(cf: CFTypeRef) -> usize;
    unsafe fn CFStringGetTypeID() -> usize;
    unsafe fn CFArrayGetTypeID() -> usize;
    unsafe fn CFURLGetTypeID() -> usize;
    unsafe fn CFURLGetString(url: CFTypeRef) -> CFStringRef;
    unsafe fn CFArrayGetCount(array: CFArrayRef) -> CFIndex;
    unsafe fn CFArrayGetValueAtIndex(array: CFArrayRef, idx: CFIndex) -> *const c_void;
    unsafe fn CFDictionaryGetValue(dict: CFDictionaryRef, key: *const c_void) -> *const c_void;
    unsafe fn CFStringCreateWithBytes(
        alloc: *const c_void,
        bytes: *const u8,
        num_bytes: CFIndex,
        encoding: u32,
        is_external: u8,
    ) -> CFStringRef;
    unsafe fn CFStringGetLength(s: CFStringRef) -> CFIndex;
    unsafe fn CFStringGetMaximumSizeForEncoding(len: CFIndex, encoding: u32) -> CFIndex;
    unsafe fn CFStringGetCString(
        s: CFStringRef,
        buf: *mut c_char,
        buf_size: CFIndex,
        encoding: u32,
    ) -> u8;
    unsafe fn CFNumberGetValue(num: CFNumberRef, the_type: CFIndex, value_ptr: *mut c_void) -> u8;
    unsafe fn CFBooleanGetTypeID() -> usize;
    unsafe fn CFBooleanGetValue(b: CFBooleanRef) -> u8;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    unsafe fn CGWindowListCopyWindowInfo(option: u32, relative_to: u32) -> CFArrayRef;
    unsafe fn CGRectMakeWithDictionaryRepresentation(
        dict: CFDictionaryRef,
        rect: *mut CGRect,
    ) -> u8;
    unsafe fn CGMainDisplayID() -> u32;
    unsafe fn CGDisplayBounds(display: u32) -> CGRect;
    unsafe fn CGDisplayCopyDisplayMode(display: u32) -> *mut c_void;
    unsafe fn CGDisplayModeGetWidth(mode: *mut c_void) -> usize;
    unsafe fn CGDisplayModeGetPixelWidth(mode: *mut c_void) -> usize;
    unsafe fn CGDisplayModeRelease(mode: *mut c_void);
    unsafe fn CGEventCreate(source: *const c_void) -> *mut c_void;
    unsafe fn CGEventGetLocation(event: *mut c_void) -> CGPoint;
    unsafe fn CGEventSourceFlagsState(state_id: i32) -> u64;
    unsafe fn CGEventSourceKeyState(state_id: i32, key: u16) -> u8;
    unsafe fn CGWarpMouseCursorPosition(pos: CGPoint) -> i32;
    unsafe fn CGEventCreateMouseEvent(
        source: *const c_void,
        mouse_type: u32,
        mouse_cursor_pos: CGPoint,
        mouse_button: u32,
    ) -> *mut c_void;
    unsafe fn CGEventCreateScrollWheelEvent(
        source: *const c_void,
        units: u32,
        wheel_count: u32,
        ...
    ) -> *mut c_void;
    // Non-variadic (macOS 10.13+). The variadic CGEventCreateScrollWheelEvent passes its wheel
    // values differently on arm64 (variadic args go on the stack), so pixel scrolls use this one.
    unsafe fn CGEventCreateScrollWheelEvent2(
        source: *const c_void,
        units: u32,
        wheel_count: u32,
        wheel1: i32,
        wheel2: i32,
        wheel3: i32,
    ) -> *mut c_void;
    unsafe fn CGEventCreateKeyboardEvent(
        source: *const c_void,
        virtual_key: u16,
        key_down: bool,
    ) -> *mut c_void;
    unsafe fn CGEventKeyboardSetUnicodeString(
        event: *mut c_void,
        string_length: usize,
        unicode_string: *const u16,
    );
    unsafe fn CGEventSetFlags(event: *mut c_void, flags: u64);
    unsafe fn CGEventSetIntegerValueField(event: *mut c_void, field: u32, value: i64);
    unsafe fn CGEventPost(tap: u32, event: *mut c_void);
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    unsafe fn AXIsProcessTrusted() -> u8;
    unsafe fn AXUIElementCreateApplication(pid: i32) -> AXUIElementRef;
    unsafe fn AXUIElementCopyAttributeValue(
        element: AXUIElementRef,
        attribute: CFStringRef,
        value: *mut CFTypeRef,
    ) -> AXError;
    unsafe fn AXUIElementSetAttributeValue(
        element: AXUIElementRef,
        attribute: CFStringRef,
        value: CFTypeRef,
    ) -> AXError;
    unsafe fn AXUIElementPerformAction(element: AXUIElementRef, action: CFStringRef) -> AXError;
    unsafe fn AXUIElementSetMessagingTimeout(element: AXUIElementRef, timeout: f32) -> AXError;
    unsafe fn AXValueCreate(the_type: u32, value_ptr: *const c_void) -> AXValueRef;
    unsafe fn AXValueGetValue(value: AXValueRef, the_type: u32, value_ptr: *mut c_void) -> u8;
    unsafe fn _AXUIElementGetWindow(element: AXUIElementRef, id_out: *mut u32) -> AXError;
}

#[link(name = "objc")]
unsafe extern "C" {
    unsafe fn objc_getClass(name: *const c_char) -> *mut c_void;
    unsafe fn sel_registerName(name: *const c_char) -> *mut c_void;
    unsafe fn objc_msgSend();
}

// ---- RAII wrapper for owned CoreFoundation references ----

struct CfOwned(CFTypeRef);

impl CfOwned {
    fn new(ptr: CFTypeRef) -> Option<Self> {
        if ptr.is_null() { None } else { Some(Self(ptr)) }
    }
    fn as_ptr(&self) -> CFTypeRef {
        self.0
    }
}

impl Drop for CfOwned {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0) };
        }
    }
}

fn retain_cf(ptr: CFTypeRef) -> Option<CfOwned> {
    if ptr.is_null() {
        return None;
    }
    CfOwned::new(unsafe { CFRetain(ptr) })
}

fn cf_str(s: &str) -> Option<CfOwned> {
    let ptr = unsafe {
        CFStringCreateWithBytes(
            std::ptr::null(),
            s.as_ptr(),
            s.len() as CFIndex,
            K_CF_STRING_ENCODING_UTF8,
            0,
        )
    };
    CfOwned::new(ptr)
}

unsafe fn cf_to_string(ptr: CFTypeRef) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    unsafe {
        if CFGetTypeID(ptr) == CFURLGetTypeID() {
            let s = CFURLGetString(ptr);
            return cf_to_string(s);
        }
        if CFGetTypeID(ptr) != CFStringGetTypeID() {
            return None;
        }
        let len = CFStringGetLength(ptr);
        if len <= 0 {
            return Some(String::new());
        }
        let cap = CFStringGetMaximumSizeForEncoding(len, K_CF_STRING_ENCODING_UTF8) + 1;
        let mut buf = vec![0u8; cap.max(1) as usize];
        if CFStringGetCString(ptr, buf.as_mut_ptr() as *mut c_char, cap, K_CF_STRING_ENCODING_UTF8) == 0 {
            return None;
        }
        let cstr = CStr::from_ptr(buf.as_ptr() as *const c_char);
        Some(cstr.to_string_lossy().into_owned())
    }
}

unsafe fn dict_get(dict: CFDictionaryRef, key: &str) -> *const c_void {
    let Some(k) = cf_str(key) else { return std::ptr::null() };
    unsafe { CFDictionaryGetValue(dict, k.as_ptr()) }
}

unsafe fn dict_i32(dict: CFDictionaryRef, key: &str) -> Option<i32> {
    let val = unsafe { dict_get(dict, key) };
    if val.is_null() {
        return None;
    }
    let mut out: i32 = 0;
    if unsafe { CFNumberGetValue(val, K_CF_NUMBER_SINT32, &mut out as *mut i32 as *mut c_void) } != 0 {
        Some(out)
    } else {
        let mut out64: i64 = 0;
        if unsafe { CFNumberGetValue(val, K_CF_NUMBER_SINT64, &mut out64 as *mut i64 as *mut c_void) } != 0 {
            Some(out64 as i32)
        } else {
            None
        }
    }
}

unsafe fn dict_f64(dict: CFDictionaryRef, key: &str) -> Option<f64> {
    let val = unsafe { dict_get(dict, key) };
    if val.is_null() {
        return None;
    }
    let mut out: f64 = 0.0;
    if unsafe { CFNumberGetValue(val, K_CF_NUMBER_FLOAT64, &mut out as *mut f64 as *mut c_void) } != 0 {
        Some(out)
    } else {
        None
    }
}

unsafe fn dict_bool(dict: CFDictionaryRef, key: &str) -> Option<bool> {
    let val = unsafe { dict_get(dict, key) };
    if val.is_null() {
        return None;
    }
    Some(unsafe { CFBooleanGetValue(val) } != 0)
}

unsafe fn dict_string(dict: CFDictionaryRef, key: &str) -> Option<String> {
    let val = unsafe { dict_get(dict, key) };
    unsafe { cf_to_string(val) }
}

unsafe fn dict_rect(dict: CFDictionaryRef, key: &str) -> Option<CGRect> {
    let val = unsafe { dict_get(dict, key) };
    if val.is_null() {
        return None;
    }
    let mut rect = CGRect::default();
    if unsafe { CGRectMakeWithDictionaryRepresentation(val, &mut rect) } != 0 {
        Some(rect)
    } else {
        None
    }
}

// ---- Scale & coordinate helpers ----

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
}

pub fn accessibility_trusted() -> bool {
    unsafe { AXIsProcessTrusted() != 0 }
}

pub fn screen_recording_granted() -> bool {
    unsafe { CGPreflightScreenCaptureAccess() }
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MacPermissionStatus {
    pub supported: bool,
    pub accessibility: bool,
    pub screen_recording: bool,
}

pub fn permission_status() -> MacPermissionStatus {
    MacPermissionStatus {
        supported: true,
        accessibility: accessibility_trusted(),
        screen_recording: screen_recording_granted(),
    }
}

/// Phase A7: deep-link directly to the exact macOS System Settings privacy pane.
pub fn open_system_settings_pane(pane: &str) -> Result<(), String> {
    let url = match pane {
        "screen_recording" | "screen-recording" | "screen" => {
            "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"
        }
        "accessibility" => {
            "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
        }
        "microphone" | "mic" => {
            "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone"
        }
        // App Management (macOS 13+). macOS has no public API to query this, so the UI only links here.
        "app_management" | "app-management" | "app_bundles" => {
            "x-apple.systempreferences:com.apple.preference.security?Privacy_AppBundles"
        }
        other => return Err(format!("Unknown macOS permission pane: {other}")),
    };
    let status = std::process::Command::new("open")
        .arg(url)
        .status()
        .map_err(|err| format!("Could not open System Settings: {err}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("System Settings returned exit status {status}"))
    }
}

/// Phase A3: keep Sidekix's overlay stationary across Spaces and able to float over fullscreen apps
/// without forcing Space switches, while preserving normal NSWindow click-to-type keyboard input.
pub fn configure_floating_overlay_window(ns_window: usize) {
    if ns_window == 0 {
        return;
    }
    unsafe {
        let win = ns_window as *mut c_void;
        // CanJoinAllSpaces (1<<0) | Stationary (1<<4) | FullScreenAuxiliary (1<<8)
        let sel_beh = sel_registerName(c"setCollectionBehavior:".as_ptr());
        let send_usize: unsafe extern "C" fn(*mut c_void, *mut c_void, usize) =
            std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
        send_usize(win, sel_beh, (1 << 0) | (1 << 4) | (1 << 8));
    }
}

/// Phase A3: bring a floating Sidekix overlay in front of other apps without activating the app
/// or stealing keyboard focus from the user's current window. Must run on the main thread.
pub fn order_front_without_activating(ns_window: usize) {
    if ns_window == 0 {
        return;
    }
    unsafe {
        let win = ns_window as *mut c_void;
        let sel_order = sel_registerName(c"orderFrontRegardless".as_ptr());
        let send_void: unsafe extern "C" fn(*mut c_void, *mut c_void) =
            std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
        send_void(win, sel_order);
    }
}

/// Main display backing scale (points -> physical pixels), cached for 1 second.
pub fn main_scale() -> f64 {
    static BASE: OnceLock<Instant> = OnceLock::new();
    static SCALE_BITS: AtomicU64 = AtomicU64::new(0);
    static READ_AT_MS: AtomicU64 = AtomicU64::new(0);
    let now = BASE.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1;
    let bits = SCALE_BITS.load(Ordering::Relaxed);
    if bits != 0 && now.saturating_sub(READ_AT_MS.load(Ordering::Relaxed)) < 1000 {
        return f64::from_bits(bits);
    }
    let scale = unsafe {
        let mode = CGDisplayCopyDisplayMode(CGMainDisplayID());
        if mode.is_null() {
            1.0
        } else {
            let (pts, px) = (CGDisplayModeGetWidth(mode), CGDisplayModeGetPixelWidth(mode));
            CGDisplayModeRelease(mode);
            if pts == 0 || px == 0 { 1.0 } else { px as f64 / pts as f64 }
        }
    };
    SCALE_BITS.store(scale.to_bits(), Ordering::Relaxed);
    READ_AT_MS.store(now, Ordering::Relaxed);
    scale
}

fn rect_to_phys(r: CGRect, scale: f64) -> (i32, i32, i32, i32) {
    let l = (r.origin.x * scale).round() as i32;
    let t = (r.origin.y * scale).round() as i32;
    let right = ((r.origin.x + r.size.width) * scale).round() as i32;
    let bottom = ((r.origin.y + r.size.height) * scale).round() as i32;
    (l, t, right, bottom)
}

// ---- Window enumeration ----

#[derive(Clone, Debug)]
struct WinInfo {
    wid: u32,
    pid: i32,
    owner: String,
    name: String,
    layer: i32,
    alpha: f64,
    _onscreen: bool,
    bounds: CGRect,
}

fn is_shell_owner(owner: &str) -> bool {
    matches!(
        owner,
        "Window Server"
            | "Dock"
            | "SystemUIServer"
            | "Control Center"
            | "Notification Center"
            | "Spotlight"
            | "loginwindow"
            | "Wallpaper"
            | "WindowManager"
            | "ScreenSaverEngine"
            | "UniversalControl"
            | "TextInputMenuAgent"
            | "OSDUIHelper"
    )
}

fn list_windows(onscreen_only: bool) -> Vec<WinInfo> {
    let opts = if onscreen_only {
        K_CG_WINDOW_LIST_OPTION_ON_SCREEN_ONLY | K_CG_WINDOW_LIST_EXCLUDE_DESKTOP_ELEMENTS
    } else {
        K_CG_WINDOW_LIST_OPTION_ALL | K_CG_WINDOW_LIST_EXCLUDE_DESKTOP_ELEMENTS
    };
    let Some(arr) = CfOwned::new(unsafe { CGWindowListCopyWindowInfo(opts, K_CG_NULL_WINDOW_ID) }) else {
        return Vec::new();
    };
    let count = unsafe { CFArrayGetCount(arr.as_ptr()) };
    let mut out = Vec::with_capacity(count.max(0) as usize);
    for i in 0..count {
        let dict = unsafe { CFArrayGetValueAtIndex(arr.as_ptr(), i) };
        if dict.is_null() {
            continue;
        }
        unsafe {
            let Some(wid) = dict_i32(dict, "kCGWindowNumber") else { continue };
            let pid = dict_i32(dict, "kCGWindowOwnerPID").unwrap_or(0);
            let layer = dict_i32(dict, "kCGWindowLayer").unwrap_or(0);
            let alpha = dict_f64(dict, "kCGWindowAlpha").unwrap_or(1.0);
            let onscreen = dict_bool(dict, "kCGWindowIsOnscreen").unwrap_or(false);
            let owner = dict_string(dict, "kCGWindowOwnerName").unwrap_or_default();
            let name = dict_string(dict, "kCGWindowName").unwrap_or_default();
            let Some(bounds) = dict_rect(dict, "kCGWindowBounds") else { continue };
            out.push(WinInfo {
                wid: wid as u32,
                pid,
                owner,
                name,
                layer,
                alpha,
                _onscreen: onscreen,
                bounds,
            });
        }
    }
    out
}

fn is_usable_info(w: &WinInfo, my_pid: i32) -> bool {
    w.wid != 0
        && w.pid != my_pid
        && w.layer == 0
        && w.alpha > 0.01
        && w.bounds.size.width >= 120.0
        && w.bounds.size.height >= 80.0
        && !is_shell_owner(&w.owner)
}

fn find_info(hwnd: isize, onscreen_only: bool) -> Option<WinInfo> {
    if hwnd <= 0 {
        return None;
    }
    let target = hwnd as u32;
    list_windows(onscreen_only).into_iter().find(|w| w.wid == target)
}

// ---- Foreground watcher ----

static LAST_TARGET: AtomicIsize = AtomicIsize::new(0);
static WATCH_STARTED: AtomicBool = AtomicBool::new(false);

fn note_frontmost() {
    let my_pid = std::process::id() as i32;
    if let Some(front) = list_windows(true).into_iter().find(|w| is_usable_info(w, my_pid)) {
        LAST_TARGET.store(front.wid as isize, Ordering::Relaxed);
    }
}

pub fn start_watch() {
    if WATCH_STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| {
        loop {
            note_frontmost();
            std::thread::sleep(Duration::from_millis(400));
        }
    });
}

// ---- Public winctx API ----

pub fn app_windows() -> Vec<(isize, (i32, i32, i32, i32))> {
    let my_pid = std::process::id() as i32;
    let s = main_scale();
    list_windows(true)
        .into_iter()
        .filter(|w| is_usable_info(w, my_pid))
        .map(|w| (w.wid as isize, rect_to_phys(w.bounds, s)))
        .collect()
}

pub fn alive(hwnd: isize) -> bool {
    let my_pid = std::process::id() as i32;
    find_info(hwnd, true).map(|w| is_usable_info(&w, my_pid)).unwrap_or(false)
}

pub fn exists(hwnd: isize) -> bool {
    let my_pid = std::process::id() as i32;
    find_info(hwnd, false)
        .map(|w| w.pid != my_pid && w.layer == 0 && !is_shell_owner(&w.owner))
        .unwrap_or(false)
}

pub fn usable_target(hwnd: isize) -> bool {
    alive(hwnd)
}

pub fn frame_rect(hwnd: isize) -> Option<(i32, i32, i32, i32)> {
    let w = find_info(hwnd, true).or_else(|| find_info(hwnd, false))?;
    if w.bounds.size.width < 1.0 || w.bounds.size.height < 1.0 {
        return None;
    }
    Some(rect_to_phys(w.bounds, main_scale()))
}

pub fn title(hwnd: isize) -> String {
    let Some(w) = find_info(hwnd, true).or_else(|| find_info(hwnd, false)) else {
        return String::new();
    };
    if !w.name.trim().is_empty() {
        return w.name;
    }
    if accessibility_trusted() {
        if let Some(ax_win) = find_ax_window(&w) {
            if let Some(t) = ax_string(ax_win.as_ptr(), "AXTitle").filter(|s| !s.trim().is_empty()) {
                return t;
            }
        }
    }
    w.owner
}

pub fn describe(hwnd: isize) -> (String, String) {
    let Some(w) = find_info(hwnd, true).or_else(|| find_info(hwnd, false)) else {
        return (String::new(), String::new());
    };
    let t = if !w.name.trim().is_empty() {
        w.name.clone()
    } else if accessibility_trusted() {
        find_ax_window(&w)
            .and_then(|ax_win| ax_string(ax_win.as_ptr(), "AXTitle"))
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| w.owner.clone())
    } else {
        w.owner.clone()
    };
    (t, w.owner)
}

pub fn last_target() -> Option<isize> {
    let saved = LAST_TARGET.load(Ordering::Relaxed);
    if saved > 0 && alive(saved) {
        return Some(saved);
    }
    app_windows().into_iter().next().map(|(h, _)| h)
}

/// Frontmost non-Sidekix usable window (or the window under the cursor if applicable, falling back
/// to last_target). Used by the Analyze Window hotkey and menu action.
pub fn current_target() -> Option<isize> {
    let my_pid = std::process::id() as i32;
    let usable: Vec<WinInfo> = list_windows(true)
        .into_iter()
        .filter(|w| is_usable_info(w, my_pid))
        .collect();
    if let Some((cx, cy)) = cursor() {
        let s = main_scale();
        if let Some(under) = usable.iter().find(|w| {
            let (l, t, r, b) = rect_to_phys(w.bounds, s);
            cx >= l && cx < r && cy >= t && cy < b
        }) {
            LAST_TARGET.store(under.wid as isize, Ordering::Relaxed);
            return Some(under.wid as isize);
        }
    }
    if let Some(first) = usable.first() {
        LAST_TARGET.store(first.wid as isize, Ordering::Relaxed);
        return Some(first.wid as isize);
    }
    last_target()
}

pub fn front_target_skipping(skip: &[&str]) -> Option<isize> {
    let my_pid = std::process::id() as i32;
    for w in list_windows(true) {
        if !is_usable_info(&w, my_pid) {
            continue;
        }
        let owner_low = w.owner.to_ascii_lowercase();
        if skip.iter().any(|s| owner_low == s.to_ascii_lowercase()) {
            continue;
        }
        return Some(w.wid as isize);
    }
    None
}

// ---- Accessibility (AXUIElement) helpers ----

fn ax_set_timeout(el: AXUIElementRef, secs: f32) {
    if !el.is_null() {
        unsafe {
            let _ = AXUIElementSetMessagingTimeout(el, secs);
        }
    }
}

fn ax_copy_attr(el: AXUIElementRef, attr: &str) -> Option<CfOwned> {
    let k = cf_str(attr)?;
    let mut val: CFTypeRef = std::ptr::null();
    let err = unsafe { AXUIElementCopyAttributeValue(el, k.as_ptr(), &mut val) };
    if err != K_AX_ERROR_SUCCESS {
        return None;
    }
    CfOwned::new(val)
}

fn ax_string(el: AXUIElementRef, attr: &str) -> Option<String> {
    let v = ax_copy_attr(el, attr)?;
    unsafe { cf_to_string(v.as_ptr()) }
}

fn ax_point(el: AXUIElementRef, attr: &str) -> Option<CGPoint> {
    let v = ax_copy_attr(el, attr)?;
    let mut pt = CGPoint::default();
    if unsafe { AXValueGetValue(v.as_ptr(), K_AX_VALUE_CGPOINT, &mut pt as *mut CGPoint as *mut c_void) } != 0 {
        Some(pt)
    } else {
        None
    }
}

fn ax_size(el: AXUIElementRef, attr: &str) -> Option<CGSize> {
    let v = ax_copy_attr(el, attr)?;
    let mut sz = CGSize::default();
    if unsafe { AXValueGetValue(v.as_ptr(), K_AX_VALUE_CGSIZE, &mut sz as *mut CGSize as *mut c_void) } != 0 {
        Some(sz)
    } else {
        None
    }
}

fn find_ax_window(info: &WinInfo) -> Option<CfOwned> {
    if !accessibility_trusted() || info.pid <= 0 {
        return None;
    }
    let app = CfOwned::new(unsafe { AXUIElementCreateApplication(info.pid) })?;
    ax_set_timeout(app.as_ptr(), 0.8);
    let wins = ax_copy_attr(app.as_ptr(), "AXWindows")?;
    unsafe {
        if CFGetTypeID(wins.as_ptr()) != CFArrayGetTypeID() {
            return None;
        }
        let n = CFArrayGetCount(wins.as_ptr());
        let mut fallback: Option<CfOwned> = None;
        for i in 0..n {
            let item = CFArrayGetValueAtIndex(wins.as_ptr(), i);
            if item.is_null() {
                continue;
            }
            let mut wid: u32 = 0;
            if _AXUIElementGetWindow(item, &mut wid) == K_AX_ERROR_SUCCESS && wid == info.wid {
                if let Some(owned) = retain_cf(item) {
                    ax_set_timeout(owned.as_ptr(), 1.0);
                    return Some(owned);
                }
            }
            if fallback.is_none() {
                if let (Some(p), Some(s)) = (ax_point(item, "AXPosition"), ax_size(item, "AXSize")) {
                    let close = (p.x - info.bounds.origin.x).abs() <= 4.0
                        && (p.y - info.bounds.origin.y).abs() <= 4.0
                        && (s.width - info.bounds.size.width).abs() <= 4.0
                        && (s.height - info.bounds.size.height).abs() <= 4.0;
                    if close {
                        fallback = retain_cf(item).inspect(|owned| ax_set_timeout(owned.as_ptr(), 1.0));
                    }
                }
            }
        }
        fallback
    }
}

/// Read visible text from a macOS window via Accessibility (BFS with a node & char budget).
pub fn window_text(hwnd: isize, max: usize) -> Option<String> {
    if !accessibility_trusted() {
        return None;
    }
    let info = find_info(hwnd, true).or_else(|| find_info(hwnd, false))?;
    let win = find_ax_window(&info)?;

    const MAX_NODES: usize = 600;
    const MAX_DEPTH: usize = 18;
    const MAX_CHILDREN: usize = 80;

    let mut out = String::new();
    let mut last_piece = String::new();
    let mut queue: VecDeque<(CfOwned, usize)> = VecDeque::new();
    queue.push_back((win, 0));
    let mut visited = 0usize;

    while let Some((el, depth)) = queue.pop_front() {
        if visited >= MAX_NODES || out.len() >= max {
            break;
        }
        visited += 1;

        let role = ax_string(el.as_ptr(), "AXRole").unwrap_or_default();
        let text_role = matches!(
            role.as_str(),
            "AXStaticText"
                | "AXTextArea"
                | "AXTextField"
                | "AXWebArea"
                | "AXHeading"
                | "AXLink"
                | "AXCell"
                | "AXButton"
                | "AXMenuItem"
                | "AXDocument"
        );
        if text_role {
            for attr in ["AXValue", "AXTitle", "AXDescription"] {
                if let Some(s) = ax_string(el.as_ptr(), attr) {
                    let trimmed = s.trim();
                    if !trimmed.is_empty() && trimmed != last_piece {
                        out.push_str(trimmed);
                        out.push('\n');
                        last_piece.clear();
                        last_piece.push_str(trimmed);
                        if out.len() >= max {
                            break;
                        }
                    }
                }
            }
        }

        if depth >= MAX_DEPTH || out.len() >= max {
            continue;
        }

        let children = ax_copy_attr(el.as_ptr(), "AXVisibleChildren")
            .or_else(|| ax_copy_attr(el.as_ptr(), "AXChildren"));
        if let Some(arr) = children {
            unsafe {
                if CFGetTypeID(arr.as_ptr()) == CFArrayGetTypeID() {
                    let count = (CFArrayGetCount(arr.as_ptr()).max(0) as usize).min(MAX_CHILDREN);
                    for i in 0..count {
                        let child = CFArrayGetValueAtIndex(arr.as_ptr(), i as CFIndex);
                        if let Some(owned) = retain_cf(child) {
                            queue.push_back((owned, depth + 1));
                        }
                    }
                }
            }
        }
    }

    let cleaned = crate::winctx::tidy_text(&out, max);
    if cleaned.is_empty() { None } else { Some(cleaned) }
}

/// Read the active URL from a browser window on macOS via Accessibility.
pub fn browser_url_of(hwnd: isize) -> Option<String> {
    if !accessibility_trusted() {
        return None;
    }
    let info = find_info(hwnd, true).or_else(|| find_info(hwnd, false))?;
    if !crate::winctx::is_browser(&info.owner) {
        return None;
    }
    let win = find_ax_window(&info)?;

    let mut queue: VecDeque<(CfOwned, usize)> = VecDeque::new();
    queue.push_back((win, 0));
    let mut visited = 0usize;

    while let Some((el, depth)) = queue.pop_front() {
        if visited >= 140 {
            break;
        }
        visited += 1;

        let role = ax_string(el.as_ptr(), "AXRole").unwrap_or_default();
        if role == "AXWebArea" {
            if let Some(url) = ax_string(el.as_ptr(), "AXURL") {
                let u = url.trim().to_string();
                if u.starts_with("http://") || u.starts_with("https://") {
                    return Some(u);
                }
            }
        } else if role == "AXTextField" || role == "AXComboBox" {
            let desc = ax_string(el.as_ptr(), "AXDescription").unwrap_or_default().to_ascii_lowercase();
            let title = ax_string(el.as_ptr(), "AXTitle").unwrap_or_default().to_ascii_lowercase();
            if desc.contains("address") || desc.contains("url") || desc.contains("location") || title.contains("address") {
                if let Some(val) = ax_string(el.as_ptr(), "AXValue") {
                    let v = val.trim();
                    if !v.is_empty() && !v.contains(' ') && (v.contains('.') || v.starts_with("http")) {
                        return Some(if v.starts_with("http://") || v.starts_with("https://") {
                            v.to_string()
                        } else {
                            format!("https://{v}")
                        });
                    }
                }
            }
        }

        if depth >= 10 {
            continue;
        }
        if let Some(arr) = ax_copy_attr(el.as_ptr(), "AXChildren") {
            unsafe {
                if CFGetTypeID(arr.as_ptr()) == CFArrayGetTypeID() {
                    let count = (CFArrayGetCount(arr.as_ptr()).max(0) as usize).min(40);
                    for i in 0..count {
                        let child = CFArrayGetValueAtIndex(arr.as_ptr(), i as CFIndex);
                        if let Some(owned) = retain_cf(child) {
                            queue.push_back((owned, depth + 1));
                        }
                    }
                }
            }
        }
    }
    None
}

// ---- Window & region capture (screencapture) ----

pub fn shoot(hwnd: isize) -> Result<crate::winctx::WindowShot, String> {
    if hwnd <= 0 || !alive(hwnd) {
        return Err(crate::winctx::NO_WINDOW.to_string());
    }
    let wid = hwnd as u32;
    let tmp = std::env::temp_dir().join(format!("sidekix-shot-{}-{}.png", std::process::id(), wid));
    let status = std::process::Command::new("/usr/sbin/screencapture")
        .args(["-l", &wid.to_string(), "-x", "-o"])
        .arg(&tmp)
        .status()
        .map_err(|err| format!("Could not run screencapture: {err}"))?;
    if !status.success() {
        let _ = std::fs::remove_file(&tmp);
        return Err("Could not capture that window. Check Screen Recording permission for Sidekix in System Settings > Privacy & Security.".into());
    }
    let img = image::open(&tmp)
        .map(|i| i.to_rgba8())
        .map_err(|err| format!("Could not read window capture: {err}"));
    let _ = std::fs::remove_file(&tmp);
    let rgba = img?;
    let (data_url, width, height) = crate::winctx::encode_jpeg(rgba)?;
    let (title, process) = describe(hwnd);
    let url = browser_url_of(hwnd);
    Ok(crate::winctx::WindowShot {
        data_url,
        title,
        process,
        url,
        width,
        height,
    })
}

pub fn capture_area(l: i32, t: i32, r: i32, b: i32) -> Result<image::RgbaImage, String> {
    let s = main_scale().max(1.0);
    let lx = (l as f64 / s).floor() as i32;
    let ly = (t as f64 / s).floor() as i32;
    let lw = (((r - l).max(1) as f64) / s).ceil() as i32;
    let lh = (((b - t).max(1) as f64) / s).ceil() as i32;
    let rect_arg = format!("{lx},{ly},{lw},{lh}");
    let tmp = std::env::temp_dir().join(format!("sidekix-area-{}.png", std::process::id()));
    let status = std::process::Command::new("/usr/sbin/screencapture")
        .args(["-R", &rect_arg, "-x"])
        .arg(&tmp)
        .status()
        .map_err(|err| format!("Could not run screencapture: {err}"))?;
    if !status.success() {
        let _ = std::fs::remove_file(&tmp);
        return Err("Could not capture that area. Check Screen Recording permission for Sidekix.".into());
    }
    let img = image::open(&tmp)
        .map(|i| i.to_rgba8())
        .map_err(|err| format!("Could not read area capture: {err}"));
    let _ = std::fs::remove_file(&tmp);
    img
}

// ---- Input / display helpers ----

pub fn cursor() -> Option<(i32, i32)> {
    let pt = unsafe {
        let ev = CGEventCreate(std::ptr::null());
        if ev.is_null() {
            return None;
        }
        let p = CGEventGetLocation(ev);
        CFRelease(ev);
        p
    };
    let s = main_scale();
    Some(((pt.x * s).round() as i32, (pt.y * s).round() as i32))
}

pub fn shift_or_ctrl() -> bool {
    let flags = unsafe { CGEventSourceFlagsState(K_CG_EVENT_SOURCE_COMBINED) };
    flags & (K_CG_EVENT_FLAG_SHIFT | K_CG_EVENT_FLAG_CONTROL) != 0
}

pub fn work_area_top() -> i32 {
    (28.0 * main_scale()).round() as i32
}

fn left_mouse_down() -> bool {
    unsafe {
        let class = objc_getClass(c"NSEvent".as_ptr());
        if class.is_null() {
            return false;
        }
        let selector = sel_registerName(c"pressedMouseButtons".as_ptr());
        let send: unsafe extern "C" fn(*mut c_void, *mut c_void) -> usize =
            std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
        send(class, selector) & 1 != 0
    }
}

// ---- Meld overlay NSWindow configuration & atomic frame ----

/// Put the meld overlay at NSWindowLevel 2 (above normal app windows at 0, below the companion
/// head at NSFloatingWindowLevel 3), click-through, non-cycling. Must run on the main thread.
pub fn configure_meld_window(ns_window: usize) {
    if ns_window == 0 {
        return;
    }
    unsafe {
        let win = ns_window as *mut c_void;

        let sel_level = sel_registerName(c"setLevel:".as_ptr());
        let send_level: unsafe extern "C" fn(*mut c_void, *mut c_void, isize) =
            std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
        send_level(win, sel_level, 2);

        let sel_ignore = sel_registerName(c"setIgnoresMouseEvents:".as_ptr());
        let send_bool: unsafe extern "C" fn(*mut c_void, *mut c_void, bool) =
            std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
        send_bool(win, sel_ignore, true);

        let sel_shadow = sel_registerName(c"setHasShadow:".as_ptr());
        send_bool(win, sel_shadow, false);

        // NSWindowCollectionBehaviorIgnoresCycle (1<<6) | NSWindowCollectionBehaviorFullScreenAuxiliary (1<<8)
        let sel_beh = sel_registerName(c"setCollectionBehavior:".as_ptr());
        let send_usize: unsafe extern "C" fn(*mut c_void, *mut c_void, usize) =
            std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
        send_usize(win, sel_beh, (1 << 6) | (1 << 8));

        let sel_num = sel_registerName(c"windowNumber".as_ptr());
        let get_num: unsafe extern "C" fn(*mut c_void, *mut c_void) -> isize =
            std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
        let num = get_num(win, sel_num);
        if num > 0 {
            MELD_WID.store(num as u32, Ordering::Relaxed);
        }
    }
}

/// Set the meld overlay's NSWindow frame atomically in one main-thread call.
pub fn set_meld_frame(ns_window: usize, l: i32, t: i32, r: i32, b: i32, scale: f64) {
    if ns_window == 0 || scale <= 0.0 {
        return;
    }
    let lx = l as f64 / scale;
    let ly = t as f64 / scale;
    let lw = ((r - l).max(1) as f64) / scale;
    let lh = ((b - t).max(1) as f64) / scale;
    unsafe {
        let screen_h = CGDisplayBounds(CGMainDisplayID()).size.height;
        let frame = NSRect {
            x: lx,
            y: screen_h - (ly + lh),
            w: lw,
            h: lh,
        };
        let selector = sel_registerName(c"setFrame:display:".as_ptr());
        let send: unsafe extern "C" fn(*mut c_void, *mut c_void, NSRect, bool) =
            std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
        send(ns_window as *mut c_void, selector, frame, true);
    }
}

/// True if another unrelated normal app window sits in front of anchor and covers most of it.
pub fn is_occluded(anchor: isize, stack: &[isize]) -> bool {
    let my_pid = std::process::id() as i32;
    let anchor_wid = anchor as u32;
    let windows = list_windows(true);
    let Some(anchor_info) = windows.iter().find(|w| w.wid == anchor_wid) else {
        return true;
    };
    let a = anchor_info.bounds;
    let a_area = (a.size.width * a.size.height).max(1.0);
    for w in &windows {
        if w.wid == anchor_wid {
            return false;
        }
        if !is_usable_info(w, my_pid) || stack.contains(&(w.wid as isize)) {
            continue;
        }
        let b = w.bounds;
        let ix = ((a.origin.x + a.size.width).min(b.origin.x + b.size.width) - a.origin.x.max(b.origin.x)).max(0.0);
        let iy = ((a.origin.y + a.size.height).min(b.origin.y + b.size.height) - a.origin.y.max(b.origin.y)).max(0.0);
        if (ix * iy) / a_area >= 0.65 {
            return true;
        }
    }
    false
}

// ---- Stacking: move/resize & raise via AXUIElement ----

pub fn place_window(hwnd: isize, l: i32, t: i32, r: i32, b: i32) {
    if !accessibility_trusted() {
        return;
    }
    let Some(info) = find_info(hwnd, true).or_else(|| find_info(hwnd, false)) else { return };
    let Some(win) = find_ax_window(&info) else { return };
    let s = main_scale().max(1.0);
    let pt = CGPoint { x: l as f64 / s, y: t as f64 / s };
    let sz = CGSize {
        width: ((r - l).max(100) as f64) / s,
        height: ((b - t).max(80) as f64) / s,
    };
    unsafe {
        if let (Some(k_pos), Some(v_pos)) = (
            cf_str("AXPosition"),
            CfOwned::new(AXValueCreate(K_AX_VALUE_CGPOINT, &pt as *const CGPoint as *const c_void)),
        ) {
            let _ = AXUIElementSetAttributeValue(win.as_ptr(), k_pos.as_ptr(), v_pos.as_ptr());
        }
        if let (Some(k_sz), Some(v_sz)) = (
            cf_str("AXSize"),
            CfOwned::new(AXValueCreate(K_AX_VALUE_CGSIZE, &sz as *const CGSize as *const c_void)),
        ) {
            let _ = AXUIElementSetAttributeValue(win.as_ptr(), k_sz.as_ptr(), v_sz.as_ptr());
        }
    }
}

pub fn raise_window(hwnd: isize) {
    if !accessibility_trusted() {
        return;
    }
    let Some(info) = find_info(hwnd, true).or_else(|| find_info(hwnd, false)) else { return };
    let Some(win) = find_ax_window(&info) else { return };
    ax_set_timeout(win.as_ptr(), 1.0);
    if let Some(action) = cf_str("AXRaise") {
        unsafe {
            let _ = AXUIElementPerformAction(win.as_ptr(), action.as_ptr());
        }
    }
}

// ---- Drag detection for stacking (polled only while melded) ----

#[derive(Clone, Copy)]
pub enum MoveEvent {
    Moving(isize),
    Ended(isize),
}

struct MoveWatch {
    last: Vec<(isize, (i32, i32, i32, i32))>,
    moving: isize,
    still: u32,
    stacked: Vec<isize>,
}

static WATCH: Mutex<MoveWatch> = Mutex::new(MoveWatch {
    last: Vec::new(),
    moving: 0,
    still: 0,
    stacked: Vec::new(),
});

pub fn moving() -> isize {
    WATCH.lock().map(|w| w.moving).unwrap_or(0)
}

pub fn set_stacked(list: Vec<isize>) {
    if let Ok(mut w) = WATCH.lock() {
        w.stacked = list;
    }
}

/// Polled about every 50 ms while a companion is melded. Watches for another window being
/// dragged by the user and dropped onto (or dragged out of) the melded stack.
pub fn poll_moves(anchor: isize) -> Vec<MoveEvent> {
    let Ok(mut watch) = WATCH.lock() else { return Vec::new() };
    let mut events = Vec::new();
    if anchor == 0 {
        watch.moving = 0;
        watch.still = 0;
        watch.last.clear();
        return events;
    }

    let now = app_windows();
    let down = left_mouse_down();

    if watch.moving == 0 {
        let front = now.first().map(|(h, _)| *h).unwrap_or(0);
        for (h, rect) in &now {
            if *h == anchor {
                continue;
            }
            let Some((_, before)) = watch.last.iter().find(|(o, _)| o == h) else { continue };
            let same_size = (before.2 - before.0) == (rect.2 - rect.0)
                && (before.3 - before.1) == (rect.3 - rect.1);
            if before != rect && same_size && (down || *h == front || watch.stacked.contains(h)) {
                watch.moving = *h;
                watch.still = 0;
                events.push(MoveEvent::Moving(*h));
                break;
            }
        }
    } else {
        let m = watch.moving;
        let before = watch.last.iter().find(|(h, _)| *h == m).map(|(_, r)| *r);
        let rect = now.iter().find(|(h, _)| *h == m).map(|(_, r)| *r);
        if rect.is_none() {
            watch.moving = 0;
            watch.still = 0;
        } else if !down {
            watch.moving = 0;
            watch.still = 0;
            events.push(MoveEvent::Ended(m));
        } else if before == rect {
            watch.still += 1;
            if watch.still >= 12 {
                watch.moving = 0;
                watch.still = 0;
                events.push(MoveEvent::Ended(m));
            }
        } else {
            watch.still = 0;
            events.push(MoveEvent::Moving(m));
        }
    }

    watch.last = now;
    events
}


// ---- Phase 2: Window control & CGEvent input primitives ----

const K_CG_HID_EVENT_TAP: u32 = 0;
const K_CG_EVENT_LEFT_MOUSE_DOWN: u32 = 1;
const K_CG_EVENT_LEFT_MOUSE_UP: u32 = 2;
const K_CG_EVENT_RIGHT_MOUSE_DOWN: u32 = 3;
const K_CG_EVENT_RIGHT_MOUSE_UP: u32 = 4;
const K_CG_EVENT_MOUSE_MOVED: u32 = 5;
const K_CG_EVENT_LEFT_MOUSE_DRAGGED: u32 = 6;
const K_CG_EVENT_OTHER_MOUSE_DOWN: u32 = 25;
const K_CG_EVENT_OTHER_MOUSE_UP: u32 = 26;
const K_CG_MOUSE_EVENT_CLICK_STATE: u32 = 1;
const K_CG_SCROLL_EVENT_UNIT_LINE: u32 = 1;

const K_CG_EVENT_FLAG_ALTERNATE: u64 = 0x0008_0000;
const K_CG_EVENT_FLAG_COMMAND: u64 = 0x0010_0000;

static INPUT_LEFT_DOWN: AtomicBool = AtomicBool::new(false);
static INPUT_MOD_FLAGS: AtomicU64 = AtomicU64::new(0);
static LAST_CLICK: Mutex<Option<(Instant, f64, f64, i64)>> = Mutex::new(None);
static MELD_WID: AtomicU32 = AtomicU32::new(0);

fn is_clickthrough_own_window(w: &WinInfo, my_pid: i32) -> bool {
    if w.pid != my_pid {
        return false;
    }
    let meld_wid = MELD_WID.load(Ordering::Relaxed);
    (meld_wid != 0 && w.wid == meld_wid)
        || w.layer == 2
        || w.name == "Sidekix meld"
        || w.name == "Sidekix tip"
}

fn frontmost_app_pid() -> Option<i32> {
    unsafe {
        let cls = objc_getClass(c"NSWorkspace".as_ptr());
        if cls.is_null() {
            return None;
        }
        let sel_shared = sel_registerName(c"sharedWorkspace".as_ptr());
        let get_obj: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
            std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
        let ws = get_obj(cls, sel_shared);
        if ws.is_null() {
            return None;
        }
        let sel_front = sel_registerName(c"frontmostApplication".as_ptr());
        let app = get_obj(ws, sel_front);
        if app.is_null() {
            return None;
        }
        let sel_pid = sel_registerName(c"processIdentifier".as_ptr());
        let get_pid: unsafe extern "C" fn(*mut c_void, *mut c_void) -> i32 =
            std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
        let pid = get_pid(app, sel_pid);
        if pid > 0 { Some(pid) } else { None }
    }
}

/// Find the active focused window by consulting NSWorkspace.frontmostApplication first, so
/// Sidekix's always-on-top floating windows (layer 5) never shadow the actually focused app
/// (layer 0) in CGWindowListCopyWindowInfo's level-sorted output.
fn front_window_candidate() -> Option<WinInfo> {
    let my_pid = std::process::id() as i32;
    let windows = list_windows(true);
    if let Some(fpid) = frontmost_app_pid() {
        if fpid == my_pid {
            if let Some(w) = windows.iter().find(|w| {
                w.pid == my_pid
                    && !is_clickthrough_own_window(w, my_pid)
                    && w.alpha > 0.01
                    && w.bounds.size.width >= 60.0
                    && w.bounds.size.height >= 40.0
                    && w.name != "Sidekix crew"
            }) {
                return Some(w.clone());
            }
            if let Some(w) = windows.iter().find(|w| {
                w.pid == my_pid
                    && !is_clickthrough_own_window(w, my_pid)
                    && w.alpha > 0.01
                    && w.bounds.size.width >= 60.0
                    && w.bounds.size.height >= 40.0
            }) {
                return Some(w.clone());
            }
        } else if let Some(w) = windows.iter().find(|w| {
            w.pid == fpid
                && w.wid != 0
                && w.alpha > 0.01
                && w.layer >= 0
                && w.layer < 24
                && w.bounds.size.width >= 60.0
                && w.bounds.size.height >= 40.0
        }) {
            return Some(w.clone());
        }
    }
    windows.into_iter().find(|w| is_usable_info(w, my_pid))
}

/// True if this CGWindowID belongs to Sidekix's own process.
pub fn is_ours(raw: isize) -> bool {
    if raw <= 0 {
        return false;
    }
    let my_pid = std::process::id() as i32;
    find_info(raw, true)
        .or_else(|| find_info(raw, false))
        .map(|w| w.pid == my_pid)
        .unwrap_or(false)
}

/// Frontmost focused window (reflecting NSWorkspace.frontmostApplication, not floating z-order).
pub fn front_window_id() -> isize {
    front_window_candidate().map(|w| w.wid as isize).unwrap_or(0)
}

/// Frontmost focused window info for dialogs.rs: (hwnd, title, process, ours).
pub fn front_window_info() -> Option<(isize, String, String, bool)> {
    let my_pid = std::process::id() as i32;
    let w = front_window_candidate()?;
    if w.pid == my_pid {
        let t = if !w.name.trim().is_empty() { w.name } else { w.owner.clone() };
        return Some((w.wid as isize, t, w.owner, true));
    }
    let (t, p) = describe(w.wid as isize);
    Some((w.wid as isize, t, p, false))
}

/// Frontmost visible non-click-through window covering physical pixel (px, py).
/// Returns Sidekix's own interactive window if it covers that point so engage never clicks Sidekix.
pub fn window_at_point(px: i32, py: i32) -> isize {
    let my_pid = std::process::id() as i32;
    let s = main_scale().max(1.0);
    let lx = px as f64 / s;
    let ly = py as f64 / s;
    for w in list_windows(true) {
        if w.wid == 0 || w.alpha <= 0.01 || is_shell_owner(&w.owner) || is_clickthrough_own_window(&w, my_pid) {
            continue;
        }
        let b = w.bounds;
        let inside = lx >= b.origin.x
            && lx < b.origin.x + b.size.width
            && ly >= b.origin.y
            && ly < b.origin.y + b.size.height;
        if !inside {
            continue;
        }
        if w.pid == my_pid {
            return w.wid as isize;
        }
        if is_usable_info(&w, my_pid) {
            return w.wid as isize;
        }
    }
    0
}

/// Bring a window (and its owning macOS app) to the front for input.
pub fn focus_window(hwnd: isize) -> bool {
    if front_window_id() == hwnd {
        return true;
    }
    let Some(info) = find_info(hwnd, true).or_else(|| find_info(hwnd, false)) else {
        return false;
    };
    // Activate owning NSRunningApplication with NSApplicationActivateIgnoringOtherApps (1 << 1).
    unsafe {
        let cls = objc_getClass(c"NSRunningApplication".as_ptr());
        if !cls.is_null() {
            let sel_with_pid = sel_registerName(c"runningApplicationWithProcessIdentifier:".as_ptr());
            let get_app: unsafe extern "C" fn(*mut c_void, *mut c_void, i32) -> *mut c_void =
                std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
            let app = get_app(cls, sel_with_pid, info.pid);
            if !app.is_null() {
                let sel_act = sel_registerName(c"activateWithOptions:".as_ptr());
                let activate: unsafe extern "C" fn(*mut c_void, *mut c_void, usize) -> bool =
                    std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
                let _ = activate(app, sel_act, 1 << 1);
            }
        }
    }
    raise_window(hwnd);
    // Poll briefly (up to ~240ms) for WindowServer activation to settle.
    for attempt in 0..8 {
        std::thread::sleep(Duration::from_millis(30));
        let front = front_window_id();
        if front == hwnd {
            return true;
        }
        if attempt == 2 && frontmost_app_pid() == Some(info.pid) {
            raise_window(hwnd);
        }
    }
    let front = front_window_id();
    if front == hwnd {
        return true;
    }
    frontmost_app_pid() == Some(info.pid)
        && find_info(front, true).is_some_and(|f| f.pid == info.pid)
}

fn current_cursor_logical() -> CGPoint {
    unsafe {
        let ev = CGEventCreate(std::ptr::null());
        if ev.is_null() {
            return CGPoint::default();
        }
        let p = CGEventGetLocation(ev);
        CFRelease(ev);
        p
    }
}

pub fn set_cursor(px: i32, py: i32) {
    let s = main_scale().max(1.0);
    let pt = CGPoint { x: px as f64 / s, y: py as f64 / s };
    let ev_type = if INPUT_LEFT_DOWN.load(Ordering::Relaxed) {
        K_CG_EVENT_LEFT_MOUSE_DRAGGED
    } else {
        K_CG_EVENT_MOUSE_MOVED
    };
    unsafe {
        let _ = CGWarpMouseCursorPosition(pt);
        if let Some(ev) = CfOwned::new(CGEventCreateMouseEvent(std::ptr::null(), ev_type, pt, 0)) {
            CGEventPost(K_CG_HID_EVENT_TAP, ev.as_ptr() as *mut c_void);
        }
    }
}

/// button: 0 = Left, 1 = Right, 2 = Middle.
pub fn mouse_button(button: u8, down: bool) {
    let pt = current_cursor_logical();
    if button == 0 {
        INPUT_LEFT_DOWN.store(down, Ordering::Relaxed);
    }
    let (ev_type, cg_btn) = match (button, down) {
        (0, true) => (K_CG_EVENT_LEFT_MOUSE_DOWN, 0u32),
        (0, false) => (K_CG_EVENT_LEFT_MOUSE_UP, 0u32),
        (1, true) => (K_CG_EVENT_RIGHT_MOUSE_DOWN, 1u32),
        (1, false) => (K_CG_EVENT_RIGHT_MOUSE_UP, 1u32),
        (_, true) => (K_CG_EVENT_OTHER_MOUSE_DOWN, 2u32),
        (_, false) => (K_CG_EVENT_OTHER_MOUSE_UP, 2u32),
    };
    // Track click count for double-click on left button.
    let click_state: i64 = if button == 0 {
        let mut guard = LAST_CLICK.lock().unwrap();
        if down {
            let now = Instant::now();
            let count = match *guard {
                Some((t, lx, ly, prev))
                    if now.duration_since(t) < Duration::from_millis(350)
                        && (lx - pt.x).abs() <= 4.0
                        && (ly - pt.y).abs() <= 4.0 =>
                {
                    (prev + 1).min(3)
                }
                _ => 1,
            };
            *guard = Some((now, pt.x, pt.y, count));
            count
        } else {
            guard.map(|(_, _, _, c)| c).unwrap_or(1)
        }
    } else {
        1
    };
    unsafe {
        if let Some(ev) = CfOwned::new(CGEventCreateMouseEvent(std::ptr::null(), ev_type, pt, cg_btn)) {
            CGEventSetIntegerValueField(ev.as_ptr() as *mut c_void, K_CG_MOUSE_EVENT_CLICK_STATE, click_state);
            let flags = INPUT_MOD_FLAGS.load(Ordering::Relaxed);
            if flags != 0 {
                CGEventSetFlags(ev.as_ptr() as *mut c_void, flags);
            }
            CGEventPost(K_CG_HID_EVENT_TAP, ev.as_ptr() as *mut c_void);
        }
    }
}

pub fn mouse_wheel(delta: i32) {
    let lines: i32 = if delta == 0 {
        0
    } else {
        let n = delta / 40;
        if n == 0 { delta.signum() } else { n.clamp(-10, 10) }
    };
    if lines == 0 {
        return;
    }
    unsafe {
        if let Some(ev) = CfOwned::new(CGEventCreateScrollWheelEvent(
            std::ptr::null(),
            K_CG_SCROLL_EVENT_UNIT_LINE,
            1,
            lines,
        )) {
            CGEventPost(K_CG_HID_EVENT_TAP, ev.as_ptr() as *mut c_void);
        }
    }
}

/// Smooth pixel scroll at the current pointer location (HID tap). Negative = scroll down,
/// positive = scroll up. Used by the native "scroll this page" glide (fast_scroll.rs).
pub fn scroll_pixels_hid(pixels: i32) {
    if pixels == 0 {
        return;
    }
    const K_CG_SCROLL_EVENT_UNIT_PIXEL: u32 = 0;
    unsafe {
        if let Some(ev) = CfOwned::new(CGEventCreateScrollWheelEvent2(
            std::ptr::null(),
            K_CG_SCROLL_EVENT_UNIT_PIXEL,
            1,
            pixels,
            0,
            0,
        )) {
            CGEventPost(K_CG_HID_EVENT_TAP, ev.as_ptr() as *mut c_void);
        }
    }
}

fn vk_to_mac_keycode(vk: u16) -> Option<u16> {
    Some(match vk {
        // Letters A-Z (US ANSI layout CGKeyCodes)
        0x41 => 0,  // A
        0x42 => 11, // B
        0x43 => 8,  // C
        0x44 => 2,  // D
        0x45 => 14, // E
        0x46 => 3,  // F
        0x47 => 5,  // G
        0x48 => 4,  // H
        0x49 => 34, // I
        0x4A => 38, // J
        0x4B => 40, // K
        0x4C => 37, // L
        0x4D => 46, // M
        0x4E => 45, // N
        0x4F => 31, // O
        0x50 => 35, // P
        0x51 => 12, // Q
        0x52 => 15, // R
        0x53 => 1,  // S
        0x54 => 17, // T
        0x55 => 32, // U
        0x56 => 9,  // V
        0x57 => 13, // W
        0x58 => 7,  // X
        0x59 => 16, // Y
        0x5A => 6,  // Z
        // Digits 0-9
        0x30 => 29, // 0
        0x31 => 18, // 1
        0x32 => 19, // 2
        0x33 => 20, // 3
        0x34 => 21, // 4
        0x35 => 23, // 5
        0x36 => 22, // 6
        0x37 => 26, // 7
        0x38 => 28, // 8
        0x39 => 25, // 9
        // Control & navigation
        0x08 => 51,  // Backspace (Delete)
        0x09 => 48,  // Tab
        0x0D => 36,  // Return
        0x1B => 53,  // Escape
        0x20 => 49,  // Space
        0x21 => 116, // PageUp
        0x22 => 121, // PageDown
        0x23 => 119, // End
        0x24 => 115, // Home
        0x25 => 123, // Left
        0x26 => 126, // Up
        0x27 => 124, // Right
        0x28 => 125, // Down
        0x2E => 117, // Forward Delete
        // Modifiers
        0x10 => 56, // Shift
        0x11 => 59, // Control
        0x12 => 58, // Option/Alt
        0x5B => 55, // Command
        // Function keys F1-F12
        0x70 => 122, // F1
        0x71 => 120, // F2
        0x72 => 99,  // F3
        0x73 => 118, // F4
        0x74 => 96,  // F5
        0x75 => 97,  // F6
        0x76 => 98,  // F7
        0x77 => 100, // F8
        0x78 => 101, // F9
        0x79 => 109, // F10
        0x7A => 103, // F11
        0x7B => 111, // F12
        // Punctuation
        0xBA => 41, // ;
        0xBB => 24, // =
        0xBC => 43, // ,
        0xBD => 27, // -
        0xBE => 47, // .
        0xBF => 44, // /
        0xC0 => 50, // grave
        0xDB => 33, // [
        0xDC => 42, // backslash
        0xDD => 30, // ]
        0xDE => 39, // '
        _ => return None,
    })
}

fn vk_mod_flag(vk: u16) -> u64 {
    match vk {
        0x10 => K_CG_EVENT_FLAG_SHIFT,
        0x11 => K_CG_EVENT_FLAG_CONTROL,
        0x12 => K_CG_EVENT_FLAG_ALTERNATE,
        0x5B => K_CG_EVENT_FLAG_COMMAND,
        _ => 0,
    }
}

pub fn send_vk(vk: u16, down: bool) {
    let mod_bit = vk_mod_flag(vk);
    if mod_bit != 0 {
        if down {
            INPUT_MOD_FLAGS.fetch_or(mod_bit, Ordering::Relaxed);
        } else {
            INPUT_MOD_FLAGS.fetch_and(!mod_bit, Ordering::Relaxed);
        }
    }
    let Some(keycode) = vk_to_mac_keycode(vk) else { return };
    let flags = INPUT_MOD_FLAGS.load(Ordering::Relaxed);
    unsafe {
        if let Some(ev) = CfOwned::new(CGEventCreateKeyboardEvent(std::ptr::null(), keycode, down)) {
            CGEventSetFlags(ev.as_ptr() as *mut c_void, flags);
            CGEventPost(K_CG_HID_EVENT_TAP, ev.as_ptr() as *mut c_void);
        }
    }
}

pub fn send_unicode(ch: char) {
    if ch == '\n' || ch == '\r' {
        send_vk(0x0D, true);
        send_vk(0x0D, false);
        return;
    }
    let mut buf = [0u16; 2];
    let slice = ch.encode_utf16(&mut buf);
    unsafe {
        if let Some(down) = CfOwned::new(CGEventCreateKeyboardEvent(std::ptr::null(), 0, true)) {
            CGEventKeyboardSetUnicodeString(down.as_ptr() as *mut c_void, slice.len(), slice.as_ptr());
            CGEventPost(K_CG_HID_EVENT_TAP, down.as_ptr() as *mut c_void);
        }
        if let Some(up) = CfOwned::new(CGEventCreateKeyboardEvent(std::ptr::null(), 0, false)) {
            CGEventKeyboardSetUnicodeString(up.as_ptr() as *mut c_void, slice.len(), slice.as_ptr());
            CGEventPost(K_CG_HID_EVENT_TAP, up.as_ptr() as *mut c_void);
        }
    }
}

pub fn release_all_input() {
    if INPUT_LEFT_DOWN.swap(false, Ordering::Relaxed) {
        mouse_button(0, false);
    }
    INPUT_MOD_FLAGS.store(0, Ordering::Relaxed);
    for vk in [0x10u16, 0x11, 0x12, 0x5B] {
        if let Some(kc) = vk_to_mac_keycode(vk) {
            unsafe {
                if let Some(ev) = CfOwned::new(CGEventCreateKeyboardEvent(std::ptr::null(), kc, false)) {
                    CGEventSetFlags(ev.as_ptr() as *mut c_void, 0);
                    CGEventPost(K_CG_HID_EVENT_TAP, ev.as_ptr() as *mut c_void);
                }
            }
        }
    }
}

/// True while the physical Escape key is held down (kVK_Escape = 53).
/// True while a physical key is held down (macOS virtual key code).
pub fn key_down(key: u16) -> bool {
    unsafe { CGEventSourceKeyState(K_CG_EVENT_SOURCE_COMBINED, key) != 0 }
}

pub fn escape_down() -> bool {
    unsafe { CGEventSourceKeyState(K_CG_EVENT_SOURCE_COMBINED, 53) != 0 }
}

// ---- Universal Context Control: macOS AXUIElement UI Tree & Actions ----

fn ax_bool(el: AXUIElementRef, attr: &str) -> Option<bool> {
    let v = ax_copy_attr(el, attr)?;
    unsafe {
        if CFGetTypeID(v.as_ptr()) == CFBooleanGetTypeID() {
            Some(CFBooleanGetValue(v.as_ptr()) != 0)
        } else {
            None
        }
    }
}

/// Read currently selected text from the focused UI element of a macOS window's application.
pub fn get_selected_text(hwnd: isize) -> Option<String> {
    if !accessibility_trusted() {
        return None;
    }
    let info = find_info(hwnd, true).or_else(|| find_info(hwnd, false))?;
    if info.pid <= 0 {
        return None;
    }
    let app = CfOwned::new(unsafe { AXUIElementCreateApplication(info.pid) })?;
    ax_set_timeout(app.as_ptr(), 0.6);
    let focused = ax_copy_attr(app.as_ptr(), "AXFocusedUIElement")?;
    ax_set_timeout(focused.as_ptr(), 0.6);
    let sel = ax_string(focused.as_ptr(), "AXSelectedText")?;
    let trimmed = sel.trim().to_string();
    (!trimmed.is_empty()).then_some(trimmed)
}

/// Bounded BFS over a macOS window's Accessibility tree returning structured UI elements in physical pixels.
pub fn read_ui_tree(hwnd: isize, max_depth: usize, max_children: usize) -> Vec<crate::ui_tree::UiElementNode> {
    if !accessibility_trusted() {
        return Vec::new();
    }
    let Some(info) = find_info(hwnd, true).or_else(|| find_info(hwnd, false)) else {
        return Vec::new();
    };
    let Some(win) = find_ax_window(&info) else {
        return Vec::new();
    };

    const RAW_BUDGET: usize = 450;
    let deadline = Instant::now() + Duration::from_millis(1500);
    let scale = main_scale().max(1.0);
    let mut out = Vec::new();
    let mut queue: VecDeque<(CfOwned, usize)> = VecDeque::new();
    queue.push_back((win, 0));
    let mut visited = 0usize;

    while let Some((el, depth)) = queue.pop_front() {
        if visited >= RAW_BUDGET || Instant::now() >= deadline {
            break;
        }
        visited += 1;

        if depth > 0 {
            let role = ax_string(el.as_ptr(), "AXRole").unwrap_or_default();
            let name = ax_string(el.as_ptr(), "AXTitle")
                .filter(|s| !s.trim().is_empty())
                .or_else(|| ax_string(el.as_ptr(), "AXDescription").filter(|s| !s.trim().is_empty()))
                .or_else(|| ax_string(el.as_ptr(), "AXPlaceholderValue").filter(|s| !s.trim().is_empty()))
                .unwrap_or_default();
            let value = ax_string(el.as_ptr(), "AXValue").unwrap_or_default();
            let rect = match (ax_point(el.as_ptr(), "AXPosition"), ax_size(el.as_ptr(), "AXSize")) {
                (Some(p), Some(s)) => crate::ui_tree::UiRect {
                    x: (p.x * scale).round() as i32,
                    y: (p.y * scale).round() as i32,
                    w: (s.width * scale).round().max(0.0) as i32,
                    h: (s.height * scale).round().max(0.0) as i32,
                },
                _ => crate::ui_tree::UiRect::default(),
            };
            let enabled = ax_bool(el.as_ptr(), "AXEnabled").unwrap_or(true);
            let focused = ax_bool(el.as_ptr(), "AXFocused").unwrap_or(false);

            out.push(crate::ui_tree::UiElementNode {
                index: 0,
                role,
                name,
                value,
                enabled,
                focused,
                clickable: false,
                editable: false,
                rect,
                depth,
            });
        }

        if depth >= max_depth {
            continue;
        }

        let children = ax_copy_attr(el.as_ptr(), "AXVisibleChildren")
            .or_else(|| ax_copy_attr(el.as_ptr(), "AXChildren"));
        if let Some(arr) = children {
            unsafe {
                if CFGetTypeID(arr.as_ptr()) == CFArrayGetTypeID() {
                    let count = (CFArrayGetCount(arr.as_ptr()).max(0) as usize).min(max_children);
                    for i in 0..count {
                        let child = CFArrayGetValueAtIndex(arr.as_ptr(), i as CFIndex);
                        if let Some(owned) = retain_cf(child) {
                            queue.push_back((owned, depth + 1));
                        }
                    }
                }
            }
        }
    }

    out
}

fn find_ax_element_matching(hwnd: isize, target: &crate::ui_tree::UiElementNode) -> Option<CfOwned> {
    if !accessibility_trusted() {
        return None;
    }
    let info = find_info(hwnd, true).or_else(|| find_info(hwnd, false))?;
    let win = find_ax_window(&info)?;
    let scale = main_scale().max(1.0);
    let (tcx, tcy) = target.rect.center();
    let deadline = Instant::now() + Duration::from_millis(1200);
    let mut queue: VecDeque<(CfOwned, usize)> = VecDeque::new();
    queue.push_back((win, 0));
    let mut visited = 0usize;

    while let Some((el, depth)) = queue.pop_front() {
        if visited >= 450 || Instant::now() >= deadline {
            break;
        }
        visited += 1;

        if depth > 0 {
            if let (Some(p), Some(s)) = (ax_point(el.as_ptr(), "AXPosition"), ax_size(el.as_ptr(), "AXSize")) {
                let x = (p.x * scale).round() as i32;
                let y = (p.y * scale).round() as i32;
                let w = (s.width * scale).round().max(0.0) as i32;
                let h = (s.height * scale).round().max(0.0) as i32;
                let cx = x + w / 2;
                let cy = y + h / 2;
                if (cx - tcx).abs() <= 6 && (cy - tcy).abs() <= 6 && (w - target.rect.w).abs() <= 8 {
                    let role = ax_string(el.as_ptr(), "AXRole").unwrap_or_default();
                    if crate::ui_tree::normalize_role(&role) == target.role {
                        return Some(el);
                    }
                }
            }
        }

        if depth >= crate::ui_tree::MAX_DEPTH {
            continue;
        }

        let children = ax_copy_attr(el.as_ptr(), "AXVisibleChildren")
            .or_else(|| ax_copy_attr(el.as_ptr(), "AXChildren"));
        if let Some(arr) = children {
            unsafe {
                if CFGetTypeID(arr.as_ptr()) == CFArrayGetTypeID() {
                    let count = (CFArrayGetCount(arr.as_ptr()).max(0) as usize)
                        .min(crate::ui_tree::MAX_CHILDREN_PER_NODE);
                    for i in 0..count {
                        let child = CFArrayGetValueAtIndex(arr.as_ptr(), i as CFIndex);
                        if let Some(owned) = retain_cf(child) {
                            queue.push_back((owned, depth + 1));
                        }
                    }
                }
            }
        }
    }
    None
}

/// Perform a structured action on a macOS UI element: tries native AXPress / AXValue first
/// (cursor-free), falling back cleanly to focused pointer/keyboard input if unsupported.
pub fn act_on_ax_element(
    hwnd: isize,
    node: &crate::ui_tree::UiElementNode,
    action: &str,
    value: &str,
) -> Result<String, String> {
    if !accessibility_trusted() {
        return Err(
            "macOS Accessibility permission is not granted for Sidekix. Enable it in System Settings -> Privacy & Security -> Accessibility."
                .into(),
        );
    }

    if let Some(el) = find_ax_element_matching(hwnd, node) {
        ax_set_timeout(el.as_ptr(), 0.8);
        match action {
            "click" => {
                if let Some(act_name) = cf_str("AXPress") {
                    let err = unsafe { AXUIElementPerformAction(el.as_ptr(), act_name.as_ptr()) };
                    if err == K_AX_ERROR_SUCCESS {
                        return Ok("macOS AXPress (cursor-free)".into());
                    }
                }
            }
            "set_value" => {
                if let (Some(attr), Some(val_cf)) = (cf_str("AXValue"), cf_str(value)) {
                    let err = unsafe { AXUIElementSetAttributeValue(el.as_ptr(), attr.as_ptr(), val_cf.as_ptr()) };
                    if err == K_AX_ERROR_SUCCESS {
                        return Ok("macOS AXValue (cursor-free)".into());
                    }
                }
            }
            _ => {}
        }
    }

    // Fallback: focus the window and click/type at the element's exact center.
    let (cx, cy) = node.rect.center();
    let _ = focus_window(hwnd);
    std::thread::sleep(Duration::from_millis(60));
    set_cursor(cx, cy);
    std::thread::sleep(Duration::from_millis(25));
    mouse_button(0, true);
    std::thread::sleep(Duration::from_millis(25));
    mouse_button(0, false);

    if action == "set_value" {
        std::thread::sleep(Duration::from_millis(40));
        for ch in value.chars() {
            send_unicode(ch);
            std::thread::sleep(Duration::from_millis(8));
        }
        return Ok("macOS focused click + type fallback".into());
    }
    if action == "focus" {
        return Ok("macOS focused click".into());
    }
    Ok("macOS focused click fallback".into())
}
