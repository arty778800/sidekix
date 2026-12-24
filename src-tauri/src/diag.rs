//! v0.8.27: what Sidekix writes to its own log files must not carry personal paths.
//!
//! - `scrub_paths` turns any absolute Windows path in a line of text into just its file name, so
//!   `ptt.log` and `crash.log` say "read_file notes.txt" and never "C:\Users\<name>\...".
//! - `install_panic_hook` writes `crash.log` (next to settings.json) when Sidekix panics.

use std::path::PathBuf;

const STOPS: &[char] = &['"', '\'', '<', '>', '|', '*', '?', '\n', '\r', '\t', '`'];
const STOP_STRS: &[&str] = &[" -> ", ": ", ", ", ". ", " (", ")", "; ", " and ", " from ", " is ", " was "];

fn is_drive_start(chars: &[(usize, char)], k: usize) -> bool {
    let (_, c) = chars[k];
    if !c.is_ascii_alphabetic() {
        return false;
    }
    let colon = chars.get(k + 1).map(|p| p.1) == Some(':');
    let slash = matches!(chars.get(k + 2).map(|p| p.1), Some('\\') | Some('/'));
    let boundary = k == 0 || !chars[k - 1].1.is_ascii_alphanumeric();
    colon && slash && boundary
}

fn is_unc_start(chars: &[(usize, char)], k: usize) -> bool {
    chars[k].1 == '\\' && chars.get(k + 1).map(|p| p.1) == Some('\\') && chars.get(k + 2).is_some_and(|p| !p.1.is_whitespace() && p.1 != '\\')
        && (k == 0 || !chars[k - 1].1.is_ascii_alphanumeric())
}

/// The file (or last folder) name of a path-looking string.
fn leaf(path: &str) -> String {
    let name = path.trim_end_matches(['\\', '/', ' ', '.']).rsplit(['\\', '/']).next().unwrap_or("");
    if name.is_empty() || (name.len() == 2 && name.ends_with(':')) { "<path>".to_string() } else { name.to_string() }
}

/// Replace every absolute path in `text` with its file name.
pub fn scrub_paths(text: &str) -> String {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut out = String::with_capacity(text.len());
    let mut k = 0;
    while k < chars.len() {
        if !(is_drive_start(&chars, k) || is_unc_start(&chars, k)) {
            out.push(chars[k].1);
            k += 1;
            continue;
        }
        let start = chars[k].0;
        let mut end = text.len();
        let mut j = k + 2;
        while j < chars.len() {
            let at = chars[j].0;
            if STOPS.contains(&chars[j].1) || (j == k + 3 && chars[j].1.is_whitespace()) || STOP_STRS.iter().any(|s| text[at..].starts_with(s)) {
                end = at;
                break;
            }
            j += 1;
        }
        out.push_str(&leaf(&text[start..end]));
        while k < chars.len() && chars[k].0 < end {
            k += 1;
        }
    }
    crate::redact::redact_str(&out)
}

/// The folder that holds Sidekix's config folder, matching Tauri's app_config_dir():
/// %APPDATA% on Windows, ~/.config on Linux, ~/Library/Application Support on macOS.
fn config_base() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library").join("Application Support"))
    }
    #[cfg(not(target_os = "macos"))]
    {
        std::env::var_os("APPDATA").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
    }
}

/// Where Sidekix keeps settings.json, before Tauri is up (a panic can come early).
fn config_dir() -> Option<PathBuf> {
    let base = config_base()?;
    Some(base.join("com.sidekix.app"))
}

/// Copies settings, chats and logs from the folder used before the rename into the new one,
/// once, when the new folder does not exist yet. The old folder is left as is.
pub fn migrate_legacy_config_dir() {
    let Some(base) = config_base() else { return };
    let new = base.join("com.sidekix.app");
    let old = base.join(LEGACY_CONFIG_DIR);
    if new.exists() || !old.is_dir() {
        return;
    }
    let tmp = base.join("com.sidekix.app.migrating");
    let _ = std::fs::remove_dir_all(&tmp);
    if copy_dir(&old, &tmp).is_ok() {
        let _ = std::fs::rename(&tmp, &new);
    } else {
        let _ = std::fs::remove_dir_all(&tmp);
    }
}

fn copy_dir(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

const LEGACY_CONFIG_DIR: &str = "com.kibo.app";
const CRASH_CAP: u64 = 100_000;

fn write_crash(dir: &std::path::Path, text: &str) {
    use std::io::Write;
    let _ = std::fs::create_dir_all(dir);
    let path = dir.join("crash.log");
    if std::fs::metadata(&path).map(|m| m.len() > CRASH_CAP).unwrap_or(false) {
        let _ = std::fs::remove_file(&path);
    }
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(file, "{text}");
    }
}

pub fn crash_line(version: &str, millis: u128, thread: &str, location: &str, message: &str) -> String {
    scrub_paths(&format!("{millis} Sidekix {version} crashed in thread {thread} at {location}: {message}"))
}

/// A panic is written to crash.log (version, time, thread, where and why; paths cut to file
/// names; no backtrace, no settings) and then handled as usual.
pub fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "(no message)".into());
        let location = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_else(|| "unknown".into());
        let millis = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        let thread = std::thread::current().name().unwrap_or("unnamed").to_string();
        if let Some(dir) = config_dir() {
            write_crash(&dir, &crash_line(env!("CARGO_PKG_VERSION"), millis, &thread, &location, &message.chars().take(500).collect::<String>()));
        }
        previous(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_become_file_names() {
        assert_eq!(scrub_paths(r"tool: read_file C:\Users\someone\Documents\Sidekix\notes.txt -> ok"), "tool: read_file notes.txt -> ok");
        assert_eq!(scrub_paths(r"tool: read_file C:\Users\someone\My Docs\lease agreement.pdf -> error: not found"), "tool: read_file lease agreement.pdf -> error: not found");
        assert_eq!(scrub_paths(r"denied: The user did not allow Sidekix to read D:\private\tax returns\2025.pdf. Don't try again"), "denied: The user did not allow Sidekix to read 2025.pdf. Don't try again");
        assert_eq!(scrub_paths(r"workspace is C:\Users\someone\Documents\Sidekix"), "workspace is Sidekix");
        assert_eq!(scrub_paths("opened c:/Users/someone/a.txt (ok)"), "opened a.txt (ok)");
        assert_eq!(scrub_paths(r"share \\server\files\q3\plan.xlsx done"), "share plan.xlsx done");
        assert_eq!(scrub_paths(r"drive C:\ only"), "drive <path> only");
        assert_eq!(scrub_paths(r#"Could not read "C:\Users\someone\x y.txt": Access is denied"#), r#"Could not read "x y.txt": Access is denied"#);
        // Not paths: left alone.
        assert_eq!(scrub_paths("hotkey registered: Ctrl+Alt+A at 12:30:45"), "hotkey registered: Ctrl+Alt+A at 12:30:45");
        assert_eq!(scrub_paths("https://example.com/a/b and a:b"), "https://example.com/a/b and a:b");
    }

    #[test]
    fn a_crash_line_has_no_user_path() {
        let line = crash_line("0.8.27", 1, "main", r"C:\Users\someone\.cargo\registry\src\x\lib.rs:10", r"failed to open C:\Users\someone\AppData\settings.json: gone");
        assert!(!line.contains("Users") && !line.contains("someone"));
        assert!(line.contains("lib.rs:10") && line.contains("settings.json"));
        assert!(line.starts_with("1 Sidekix 0.8.27 crashed in thread main"));
    }

    #[test]
    fn the_crash_log_is_written_and_capped() {
        let dir = std::env::temp_dir().join(format!("orb-crash-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        write_crash(&dir, "first");
        write_crash(&dir, "second");
        assert_eq!(std::fs::read_to_string(dir.join("crash.log")).unwrap(), "first\nsecond\n");
        std::fs::write(dir.join("crash.log"), "x".repeat(CRASH_CAP as usize + 1)).unwrap();
        write_crash(&dir, "fresh");
        assert_eq!(std::fs::read_to_string(dir.join("crash.log")).unwrap(), "fresh\n");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
