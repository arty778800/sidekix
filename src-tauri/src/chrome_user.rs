//! Target Alex's own Google Chrome by PID, never Sidekix's separate CDP Chrome
//! (`--user-data-dir=.../sidekix-chrome`). AppleScript `tell application "Google Chrome"`
//! resolves by name and macOS can hand it to the Sidekix Chrome instance instead.
//! Scripting Bridge `SBApplication applicationWithProcessIdentifier:` addresses one process.

#![cfg(target_os = "macos")]

use std::ffi::c_void;

#[link(name = "ScriptingBridge", kind = "framework")]
unsafe extern "C" {}

/// True for the main Google Chrome browser process that belongs to the user,
/// not a renderer/GPU helper and not Sidekix's CDP Chrome.
pub fn is_user_chrome_main(command: &str) -> bool {
    let cmd = command.trim();
    let Some(exe_end) = cmd.find("/Google Chrome.app/Contents/MacOS/Google Chrome") else {
        return false;
    };
    let after = &cmd[exe_end + "/Google Chrome.app/Contents/MacOS/Google Chrome".len()..];
    // Helpers are separate executables, but also reject any --type= process.
    if cmd.contains("--type=") {
        return false;
    }
    if cmd.contains("sidekix-chrome") {
        return false;
    }
    // The main binary is followed by end or arguments, not a helper suffix like " Helper".
    if after.starts_with(" Helper") {
        return false;
    }
    true
}

/// PID of the user's main Google Chrome, if it is running.
pub fn user_chrome_pid() -> Option<i32> {
    let out = std::process::Command::new("ps")
        .args(["-ax", "-o", "pid=,command="])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut found = None;
    for line in text.lines() {
        let line = line.trim();
        let mut parts = line.splitn(2, char::is_whitespace);
        let Some(pid_s) = parts.next() else { continue };
        let Some(cmd) = parts.next() else { continue };
        if !is_user_chrome_main(cmd) {
            continue;
        }
        if let Ok(pid) = pid_s.parse::<i32>() {
            // Prefer the lowest pid if several user instances exist; normally there is one.
            found = Some(found.map_or(pid, |prev: i32| prev.min(pid)));
        }
    }
    found
}

#[derive(Debug, Clone)]
pub struct ChromeWindow {
    pub id: i64,
    pub url: String,
    pub title: String,
    pub closeable: bool,
    pub resizable: bool,
    pub bounds: Option<(f64, f64, f64, f64)>,
    index: usize,
}

fn nsstring(s: &str) -> *mut objc2::runtime::AnyObject {
    let ns = objc2_foundation::NSString::from_str(s);
    objc2::rc::Retained::as_ptr(&ns) as *mut objc2::runtime::AnyObject
}

unsafe fn value_for_key(obj: *mut objc2::runtime::AnyObject, key: &str) -> *mut objc2::runtime::AnyObject {
    if obj.is_null() {
        return std::ptr::null_mut();
    }
    let key = objc2_foundation::NSString::from_str(key);
    objc2::msg_send![obj, valueForKey: &*key]
}

unsafe fn as_string(obj: *mut objc2::runtime::AnyObject) -> String {
    if obj.is_null() {
        return String::new();
    }
    let s: *mut objc2_foundation::NSString = obj.cast();
    (*s).to_string()
}

unsafe fn as_bool(obj: *mut objc2::runtime::AnyObject, default: bool) -> bool {
    if obj.is_null() {
        return default;
    }
    let b: bool = objc2::msg_send![obj, boolValue];
    b
}

unsafe fn as_i64(obj: *mut objc2::runtime::AnyObject) -> i64 {
    if obj.is_null() {
        return 0;
    }
    objc2::msg_send![obj, longLongValue]
}

unsafe fn app_for_pid(pid: i32) -> *mut objc2::runtime::AnyObject {
    let Some(cls) = objc2::runtime::AnyClass::get(c"SBApplication") else {
        return std::ptr::null_mut();
    };
    objc2::msg_send![cls, applicationWithProcessIdentifier: pid]
}

unsafe fn windows_of(app: *mut objc2::runtime::AnyObject) -> *mut objc2::runtime::AnyObject {
    value_for_key(app, "windows")
}

unsafe fn array_count(arr: *mut objc2::runtime::AnyObject) -> usize {
    if arr.is_null() {
        return 0;
    }
    objc2::msg_send![arr, count]
}

unsafe fn array_at(arr: *mut objc2::runtime::AnyObject, i: usize) -> *mut objc2::runtime::AnyObject {
    objc2::msg_send![arr, objectAtIndex: i]
}

unsafe fn rect_of(obj: *mut objc2::runtime::AnyObject) -> Option<(f64, f64, f64, f64)> {
    if obj.is_null() {
        return None;
    }
    // NSValue CGRect / NSRect
    let rect: objc2_foundation::NSRect = objc2::msg_send![obj, rectValue];
    let l = rect.origin.x;
    let t = rect.origin.y;
    Some((l, t, l + rect.size.width, t + rect.size.height))
}

fn fourcc(s: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*s)
}

/// List windows of the user's Chrome. Empty if that Chrome is not running.
pub fn user_chrome_windows() -> Vec<ChromeWindow> {
    let Some(pid) = user_chrome_pid() else {
        return Vec::new();
    };
    unsafe {
        let app = app_for_pid(pid);
        let wins = windows_of(app);
        let n = array_count(wins);
        let mut out = Vec::new();
        for i in 0..n {
            let w = array_at(wins, i);
            if w.is_null() {
                continue;
            }
            let tab = value_for_key(w, "activeTab");
            let url = as_string(value_for_key(tab, "URL"));
            let title = as_string(value_for_key(w, "name"));
            let closeable = as_bool(value_for_key(w, "closeable"), true);
            let resizable = as_bool(value_for_key(w, "resizable"), true);
            let id = as_i64(value_for_key(w, "id"));
            let bounds = rect_of(value_for_key(w, "bounds"));
            out.push(ChromeWindow {
                id,
                url,
                title,
                closeable,
                resizable,
                bounds,
                index: i,
            });
        }
        out
    }
}

pub fn user_chrome_window_count() -> i64 {
    user_chrome_windows().len() as i64
}

/// Navigate the Chrome YouTube Music app window (music.youtube.com, not closeable or not resizable)
/// to `url`. Returns true when that window was updated.
pub fn navigate_yt_music_pwa(url: &str) -> bool {
    let Some(pid) = user_chrome_pid() else {
        return false;
    };
    unsafe {
        let app = app_for_pid(pid);
        let wins = windows_of(app);
        let n = array_count(wins);
        for i in 0..n {
            let w = array_at(wins, i);
            if w.is_null() {
                continue;
            }
            let tab = value_for_key(w, "activeTab");
            let current = as_string(value_for_key(tab, "URL"));
            if !current.starts_with("https://music.youtube.com") {
                continue;
            }
            let closeable = as_bool(value_for_key(w, "closeable"), true);
            let resizable = as_bool(value_for_key(w, "resizable"), true);
            if closeable && resizable {
                continue;
            }
            if tab.is_null() {
                continue;
            }
            let ns_url = objc2_foundation::NSString::from_str(url);
            let key = objc2_foundation::NSString::from_str("URL");
            let _: () = objc2::msg_send![tab, setValue: &*ns_url, forKey: &*key];
            let one = objc2_foundation::NSNumber::new_i32(1);
            let index_key = objc2_foundation::NSString::from_str("index");
            let _: () = objc2::msg_send![w, setValue: &*one, forKey: &*index_key];
            return true;
        }
    }
    false
}



unsafe extern "C" {
    fn objc_msgSend();
}

/// Call the variadic Scripting Bridge method:
///   [tab sendEvent:'CrSu' id:'ExJa' parameters:'JvSc', js, 0]
/// On arm64 Apple, arguments after the fixed parameters: code are passed on
/// the stack, not in x5/x6. clang emits: stp js, xzr, [sp]
#[cfg(target_arch = "aarch64")]
unsafe fn send_execute_javascript(
    tab: *mut objc2::runtime::AnyObject,
    js: &objc2_foundation::NSString,
) -> *mut objc2::runtime::AnyObject {
    let sel = objc2::sel!(sendEvent:id:parameters:);
    let sel_ptr: *const u8 = unsafe { std::mem::transmute(sel) };
    let result: *mut objc2::runtime::AnyObject;
    unsafe {
        std::arch::asm!(
            "sub sp, sp, #32",
            "stp {js}, xzr, [sp]",
            "blr {send}",
            "add sp, sp, #32",
            js = in(reg) js as *const objc2_foundation::NSString,
            send = in(reg) objc_msgSend as *const (),
            in("x0") tab,
            in("x1") sel_ptr,
            in("w2") fourcc(b"CrSu"),
            in("w3") fourcc(b"ExJa"),
            in("w4") fourcc(b"JvSc"),
            lateout("x0") result,
            clobber_abi("C"),
        );
    }
    result
}

#[cfg(not(target_arch = "aarch64"))]
unsafe fn send_execute_javascript(
    _tab: *mut objc2::runtime::AnyObject,
    _js: &objc2_foundation::NSString,
) -> *mut objc2::runtime::AnyObject {
    std::ptr::null_mut()
}

unsafe fn execute_js_on_tab(tab: *mut objc2::runtime::AnyObject, js: &str) -> Option<String> {
    if tab.is_null() {
        return None;
    }
    let js_ns = objc2_foundation::NSString::from_str(js);
    // -[SBObject sendEvent:id:parameters:] is variadic:
    // parameters:(DescType)firstParamCode, ... terminated by 0.
    // Passing an NSDictionary here made Scripting Bridge treat the pointer as a
    // parameter code and SIGSEGV (descriptorForObject:) as soon as a YouTube
    // Music window existed and the island media poll executed JavaScript.
    let result = unsafe { send_execute_javascript(tab, &*js_ns) };
    if result.is_null() {
        return Some(String::new());
    }
    Some(as_string(result))
}

/// Execute JavaScript in the active tab of the user's Chrome window with this AppleScript window id.
pub fn execute_js_in_window(window_id: i64, js: &str) -> Result<String, String> {
    let Some(pid) = user_chrome_pid() else {
        return Err("Google Chrome is not running.".into());
    };
    unsafe {
        let app = app_for_pid(pid);
        let wins = windows_of(app);
        let n = array_count(wins);
        for i in 0..n {
            let w = array_at(wins, i);
            let id = as_i64(value_for_key(w, "id"));
            if id != window_id {
                continue;
            }
            let tab = value_for_key(w, "activeTab");
            return execute_js_on_tab(tab, js).ok_or_else(|| "Chrome JavaScript failed.".into());
        }
    }
    Err("Chrome window not found.".into())
}

pub struct YtmTab {
    pub url: String,
    pub title: String,
    window_index: usize,
    tab_index: usize,
}

/// Tabs in the user's Chrome whose URL contains music.youtube.com.
pub fn ytm_tabs() -> Vec<YtmTab> {
    let Some(pid) = user_chrome_pid() else {
        return Vec::new();
    };
    unsafe {
        let app = app_for_pid(pid);
        let wins = windows_of(app);
        let n = array_count(wins);
        let mut out = Vec::new();
        for i in 0..n {
            let w = array_at(wins, i);
            let tabs = value_for_key(w, "tabs");
            let tn = array_count(tabs);
            for j in 0..tn {
                let t = array_at(tabs, j);
                let url = as_string(value_for_key(t, "URL"));
                if url.contains("music.youtube.com") {
                    let title = as_string(value_for_key(t, "title"));
                    out.push(YtmTab {
                        url,
                        title,
                        window_index: i,
                        tab_index: j,
                    });
                }
            }
        }
        out
    }
}

fn with_ytm_tab<R>(tab: &YtmTab, f: impl FnOnce(*mut objc2::runtime::AnyObject) -> R) -> Option<R> {
    let pid = user_chrome_pid()?;
    unsafe {
        let app = app_for_pid(pid);
        let wins = windows_of(app);
        if tab.window_index >= array_count(wins) {
            return None;
        }
        let w = array_at(wins, tab.window_index);
        let tabs = value_for_key(w, "tabs");
        if tab.tab_index >= array_count(tabs) {
            return None;
        }
        Some(f(array_at(tabs, tab.tab_index)))
    }
}

pub fn execute_js_on_ytm(tab: &YtmTab, js: &str) -> Option<String> {
    with_ytm_tab(tab, |t| unsafe { execute_js_on_tab(t, js) }).flatten()
}

/// Find the user's Chrome window whose bounds match (logical points, tolerance 4).
pub fn find_window_by_bounds(l: f64, t: f64, r: f64, b: f64) -> Option<i64> {
    for w in user_chrome_windows() {
        let Some((wl, wt, wr, wb)) = w.bounds else { continue };
        if (wl - l).abs() < 4.0 && (wt - t).abs() < 4.0 && (wr - r).abs() < 4.0 && (wb - b).abs() < 4.0 {
            return Some(w.id);
        }
    }
    None
}

/// Bring the user's Chrome forward and open a new tab, optionally at `url`.
pub fn new_tab(url: Option<&str>) -> Result<(), String> {
    let Some(pid) = user_chrome_pid() else {
        return Err("Google Chrome is not running.".into());
    };
    unsafe {
        let app = app_for_pid(pid);
        let _: () = objc2::msg_send![app, activate];
        let wins = windows_of(app);
        if array_count(wins) == 0 {
            return Err("No Chrome window open.".into());
        }
        let w = array_at(wins, 0);
        let tabs = value_for_key(w, "tabs");
        // Use AppleScript-equivalent via making a tab is unreliable; set by opening URL in new tab through JS? 
        // Fall back to setting? We'll create via scripting "make" if available.
        let _ = (tabs, url);
    }
    Err("new tab not implemented".into())
}


/// Read YouTube Music now-playing JSON from the user's Chrome, or None.
pub fn yt_music_media_json() -> Option<String> {
    let js = "(function(){var bar=document.querySelector('ytmusic-player-bar');var title=(bar&&bar.querySelector('.title')&&bar.querySelector('.title').textContent||'').trim();var byline=(bar&&bar.querySelector('.byline')&&bar.querySelector('.byline').textContent||'').trim();var btn=bar&&bar.querySelector('#play-pause-button');var lbl=(btn&&(btn.getAttribute('title')||btn.getAttribute('aria-label'))||'').toLowerCase();var playing=lbl.indexOf('pause')!==-1;if(!title&&navigator.mediaSession&&navigator.mediaSession.metadata){title=navigator.mediaSession.metadata.title||'';byline=navigator.mediaSession.metadata.artist||'';}if(!title)return 'NONE';return JSON.stringify({source:'YouTube Music',title:title,artist:byline,playing:playing});})()";
    let mut paused = None;
    for tab in ytm_tabs() {
        let mut res = execute_js_on_ytm(&tab, js).unwrap_or_else(|| "NONE".into());
        if res == "NONE" || res.is_empty() {
            let mut title = tab.title.clone();
            if !title.is_empty() && title != "YouTube Music" {
                if let Some(stripped) = title.strip_suffix(" - YouTube Music") {
                    title = stripped.to_string();
                }
                res = format!("{{\"source\":\"YouTube Music\",\"title\":\"{}\",\"artist\":\"\",\"playing\":false}}", title.replace('"', ""));
            }
        }
        if res != "NONE" && !res.is_empty() {
            if res.contains("\"playing\":true") {
                return Some(res);
            }
            if paused.is_none() {
                paused = Some(res);
            }
        }
    }
    paused
}

/// Click previous / next / play-pause in a YouTube Music tab of the user's Chrome.
pub fn yt_music_command(action: &str) -> bool {
    let sel = match action {
        "next" => ".next-button",
        "prev" => ".previous-button",
        _ => "#play-pause-button",
    };
    let js = format!(
        "var b=document.querySelector('ytmusic-player-bar {}'); if(b) {{ b.click(); 'OK'; }} else {{ 'NO_BTN'; }}",
        sel
    );
    for tab in ytm_tabs() {
        if let Some(out) = execute_js_on_ytm(&tab, &js) {
            if out.contains("OK") || out.is_empty() {
                return true;
            }
        }
    }
    false
}


/// Execute JavaScript in the active tab of the user's front Chrome window.
pub fn execute_js_in_front_window(js: &str) -> Result<String, String> {
    let wins = user_chrome_windows();
    let Some(front) = wins.first() else {
        return Err("No Chrome window open.".into());
    };
    execute_js_in_window(front.id, js)
}

#[cfg(test)]
mod tests {
    use super::is_user_chrome_main;

    #[test]
    #[test]
    fn live_user_chrome_pid_is_not_sidekix() {
        let out = std::process::Command::new("ps")
            .args(["-ax", "-o", "pid=,command="])
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        let mut sidekix = Vec::new();
        for line in text.lines() {
            if line.contains("sidekix-chrome") && line.contains("/Google Chrome.app/Contents/MacOS/Google Chrome") && !line.contains("--type=") {
                if let Some(pid) = line.split_whitespace().next().and_then(|p| p.parse::<i32>().ok()) {
                    sidekix.push(pid);
                }
            }
        }
        if let Some(pid) = super::user_chrome_pid() {
            println!("user chrome pid {pid}; sidekix chrome pids {sidekix:?}");
            assert!(!sidekix.contains(&pid));
            let wins = super::user_chrome_windows();
            println!("user chrome windows {}", wins.len());
            for w in &wins {
                println!("  id={} closeable={} resizable={} url={}", w.id, w.closeable, w.resizable, w.url);
            }
        } else {
            println!("no user chrome running; sidekix chrome pids {sidekix:?}");
        }
    }

    fn picks_users_chrome_and_skips_sidekix_and_helpers() {
        assert!(is_user_chrome_main(
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome --no-startup-window"
        ));
        assert!(is_user_chrome_main(
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
        ));
        assert!(!is_user_chrome_main(
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome --remote-debugging-port=54369 --user-data-dir=/Users/artwork/Library/Application Support/com.sidekix.app/sidekix-chrome --no-first-run --no-default-browser-check --new-window about:blank"
        ));
        assert!(!is_user_chrome_main(
            "/Applications/Google Chrome.app/Contents/Frameworks/Google Chrome Framework.framework/Versions/159.0.8154.113/Helpers/Google Chrome Helper (Renderer).app/Contents/MacOS/Google Chrome Helper (Renderer) --type=renderer"
        ));
        assert!(!is_user_chrome_main(
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome --type=gpu-process"
        ));
    }
}
