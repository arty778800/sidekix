//! Local fast-path for "play <song>" / "put on <song>" / "open YT Music and play <song>" in
//! SuperGrok CLI mode. The CLI agent takes ~10 seconds to find and start a song (process scans,
//! waits, screenshots); Sidekix instead looks the song up itself (~0.5 s) and opens
//! https://music.youtube.com/watch?v=<id> straight in the installed YouTube Music web app.
//!
//! The matcher is deliberately strict: game / video / "play it" style requests and anything
//! multi-step return None and go to the CLI as before.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayRequest {
    /// What to search for.
    pub query: String,
    /// The song as the user said it (for the reply).
    pub label: String,
}

const LEAD_INS: &[&str] = &[
    "hey grok",
    "hey sidekix",
    "ok grok",
    "okay grok",
    "grok",
    "please",
    "can you",
    "could you",
    "would you",
    "will you",
    "can u",
    "pls",
    "plz",
    "i want you to",
    "i need you to",
    "go ahead and",
];

/// Trailing "on YT Music" style targets that still mean YouTube Music.
const YTM_TAILS: &[&str] = &[
    " on yt music",
    " on youtube music",
    " in yt music",
    " in youtube music",
    " on the yt music app",
    " on the youtube music app",
    " on yt music app",
    " with yt music",
    " with youtube music",
    " using yt music",
    " using youtube music",
    " on ytmusic",
];

/// "open <yt music> and play ..." prefixes.
const OPEN_AND_PLAY: &[&str] = &[
    "open yt music and play ",
    "open youtube music and play ",
    "open the yt music app and play ",
    "open the youtube music app and play ",
    "open yt music app and play ",
    "open youtube music app and play ",
    "open up yt music and play ",
    "open up youtube music and play ",
    "launch yt music and play ",
    "launch youtube music and play ",
    "open yt music and put on ",
    "open youtube music and put on ",
    "open my yt music and play ",
    "open my youtube music and play ",
];

/// Words that mean the request is not about playing music (games, video, media keys, ...).
const NON_MUSIC_WORDS: &[&str] = &[
    "game", "games", "geoguessr", "geoguesser", "chess", "piano", "video", "videos", "movie", "movies",
    "clip", "episode", "show", "trailer", "recording", "podcast", "audiobook", "voicemail", "message",
    "animation", "gif", "sound", "role", "along", "pause", "paused", "resume", "stop", "next",
    "previous", "prev", "again", "button", "it", "that", "this", "them", "those", "these", "one",
    "and", "then", "minecraft", "fortnite", "roblox", "tetris", "pacman", "snake", "wordle", "trivia",
    "puzzle", "puzzles", "simulator", "clicker", "driving", "cards", "poker", "solitaire", "sudoku",
    "golf", "football", "basketball", "soccer", "baseball", "fifa", "mario", "zelda", "doom",
    "level", "match", "round", "turn", "dice", "roulette", "slots", "lotto", "lottery", "back",
    "file", "files", "folder", "app", "website", "site", "from", "with", "without", "while",
    "dead", "gta", "halo", "skyrim", "sims", "among", "us?", "kahoot", "quiz", "arcade", "steam",
];

const NON_MUSIC_PHRASES: &[&str] = &[
    "play back", "fair play", "power point", "powerpoint",
];

fn strip_lead_ins(mut s: &str) -> &str {
    loop {
        let before = s;
        for lead in LEAD_INS {
            if let Some(rest) = s.strip_prefix(lead) {
                if let Some(rest) = rest.strip_prefix(' ').or_else(|| rest.strip_prefix(',')) {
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

fn norm(prompt: &str) -> Option<String> {
    let raw = prompt.trim();
    if raw.is_empty() || raw.len() > 160 || raw.contains('\n') {
        return None;
    }
    let mut s = raw.to_lowercase().replace(['\u{2019}', '\u{2018}'], "'");
    if s.contains('?') && !s.ends_with('?') {
        return None;
    }
    s = s.trim_end_matches(['.', '!', '?', ' ']).to_string();
    if s.contains('?') || s.contains(';') {
        return None;
    }
    let mut s = strip_lead_ins(s.trim()).to_string();
    if let Some(rest) = s.strip_prefix(',') {
        s = strip_lead_ins(rest.trim_start()).to_string();
    }
    if s.contains(',') {
        return None;
    }
    for tail in [" please", " for me", " now"] {
        if let Some(rest) = s.strip_suffix(tail) {
            s = rest.trim_end().to_string();
        }
    }
    Some(s)
}

/// Match a plain "play <song>" request.
pub fn match_play(prompt: &str) -> Option<PlayRequest> {
    let s = norm(prompt)?;
    let mut rest: Option<String> = None;
    for p in OPEN_AND_PLAY {
        if let Some(r) = s.strip_prefix(p) {
            rest = Some(r.to_string());
            break;
        }
    }
    if rest.is_none() {
        for p in ["play ", "put on "] {
            if let Some(r) = s.strip_prefix(p) {
                rest = Some(r.to_string());
                break;
            }
        }
    }
    let mut q = rest?.trim().to_string();
    let mut explicit_ytm = false;
    for tail in YTM_TAILS {
        if let Some(r) = q.strip_suffix(tail) {
            q = r.trim_end().to_string();
            explicit_ytm = true;
            break;
        }
    }
    // Other services ("on spotify", "on apple music") are left to the AI.
    if q.contains(" on ") || q.contains(" in ") {
        return None;
    }
    for lead in ["this ", "that ", "some ", "the song ", "a song ", "song ", "me ", "a "] {
        if let Some(r) = q.strip_prefix(lead) {
            q = r.trim_start().to_string();
            break;
        }
    }
    q = q
        .trim_matches(|c| c == '"' || c == '\u{201c}' || c == '\u{201d}' || c == '<' || c == '>')
        .trim()
        .to_string();
    if q.is_empty() || q.split_whitespace().count() > 12 {
        return None;
    }
    if !q.chars().any(|c| c.is_alphanumeric()) {
        return None;
    }
    let words: Vec<String> = q
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_string())
        .collect();
    // Bare "play music" / "play a song" is a media key / vague request, not a song search,
    // unless the user named YT Music.
    let generic = ["music", "song", "songs", "something", "anything", "tunes", "the", "a", "some"];
    if !explicit_ytm && words.iter().all(|w| generic.contains(&w.as_str())) {
        return None;
    }
    for p in NON_MUSIC_PHRASES {
        if q.contains(p) {
            return None;
        }
    }
    for w in &words {
        if NON_MUSIC_WORDS.contains(&w.as_str()) {
            return None;
        }
        // URLs / domains are not song names.
        if w.contains('.') || w.contains('/') {
            return None;
        }
    }
    Some(PlayRequest { query: q.clone(), label: q })
}

fn urlencode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn valid_id(id: &str) -> bool {
    id.len() == 11 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn collect_items<'a>(v: &'a serde_json::Value, key: &str, out: &mut Vec<&'a serde_json::Value>) {
    match v {
        serde_json::Value::Object(m) => {
            if let Some(item) = m.get(key) {
                out.push(item);
                return;
            }
            for child in m.values() {
                collect_items(child, key, out);
            }
        }
        serde_json::Value::Array(a) => {
            for child in a {
                collect_items(child, key, out);
            }
        }
        _ => {}
    }
}

fn find_video_id(v: &serde_json::Value) -> Option<String> {
    match v {
        serde_json::Value::Object(m) => {
            if let Some(serde_json::Value::String(id)) = m.get("videoId") {
                if valid_id(id) {
                    return Some(id.clone());
                }
            }
            m.values().find_map(find_video_id)
        }
        serde_json::Value::Array(a) => a.iter().find_map(find_video_id),
        _ => None,
    }
}

fn runs_text(v: &serde_json::Value) -> String {
    v.get("runs")
        .and_then(|r| r.as_array())
        .map(|runs| {
            runs.iter()
                .filter_map(|r| r.get("text").and_then(|t| t.as_str()))
                .collect::<String>()
        })
        .unwrap_or_default()
}

/// First song result from a YouTube Music "songs" search response: (video id, "Title by Artist").
pub fn parse_ytmusic(body: &str) -> Option<(String, String)> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    let mut items = Vec::new();
    collect_items(&v, "musicResponsiveListItemRenderer", &mut items);
    for item in items {
        let Some(id) = find_video_id(item) else { continue };
        let cols = item.get("flexColumns").and_then(|c| c.as_array()).cloned().unwrap_or_default();
        let col = |i: usize| -> String {
            cols.get(i)
                .and_then(|c| c.get("musicResponsiveListItemFlexColumnRenderer"))
                .and_then(|c| c.get("text"))
                .map(runs_text)
                .unwrap_or_default()
        };
        let title = col(0);
        let artist = col(1).split(" \u{2022} ").next().unwrap_or("").trim().to_string();
        let label = if title.is_empty() {
            String::new()
        } else if artist.is_empty() {
            title
        } else {
            format!("{title} by {artist}")
        };
        return Some((id, label));
    }
    None
}

/// First regular video result from a YouTube results page: (video id, title).
pub fn parse_youtube(html: &str) -> Option<(String, String)> {
    let start = html.find("var ytInitialData = ")? + "var ytInitialData = ".len();
    let rest = &html[start..];
    let end = rest.find(";</script>")?;
    let v: serde_json::Value = serde_json::from_str(&rest[..end]).ok()?;
    let mut items = Vec::new();
    collect_items(&v, "videoRenderer", &mut items);
    for item in items {
        if let Some(id) = item.get("videoId").and_then(|i| i.as_str()) {
            if valid_id(id) {
                let title = item.get("title").map(runs_text).unwrap_or_default();
                return Some((id.to_string(), title));
            }
        }
    }
    None
}

const UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36";

/// Look up the top song for a query. YouTube Music songs search first, YouTube results as backup.
pub async fn resolve_song(query: &str) -> Option<(String, String)> {
    let client = reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(3))
        .timeout(std::time::Duration::from_secs(4))
        .build()
        .ok()?;
    // Strip a trailing/leading "song" so "a drake song" searches "drake".
    let mut q = query.trim().to_string();
    if let Some(r) = q.strip_suffix(" song") {
        if !r.trim().is_empty() {
            q = r.trim().to_string();
        }
    }
    if let Some(r) = q.strip_suffix(" songs") {
        if !r.trim().is_empty() {
            q = r.trim().to_string();
        }
    }
    let body = serde_json::json!({
        "context": {"client": {"clientName": "WEB_REMIX", "clientVersion": "1.20241201.01.00", "hl": "en", "gl": "US"}},
        "query": q,
        // Filter: Songs.
        "params": "EgWKAQIIAWoKEAoQAxAEEAkQBQ==",
    });
    if let Ok(resp) = client
        .post("https://music.youtube.com/youtubei/v1/search?prettyPrint=false")
        .header("user-agent", UA)
        .header("origin", "https://music.youtube.com")
        .json(&body)
        .send()
        .await
    {
        if resp.status().is_success() {
            if let Ok(text) = resp.text().await {
                if let Some(hit) = parse_ytmusic(&text) {
                    return Some(hit);
                }
            }
        }
    }
    let url = format!(
        "https://www.youtube.com/results?search_query={}",
        urlencode(&format!("{q} song"))
    );
    let resp = client
        .get(url)
        .header("user-agent", UA)
        .header("accept-language", "en-US,en;q=0.9")
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    parse_youtube(&resp.text().await.ok()?)
}

/// The installed YouTube Music web app (Safari "Add to Dock" or Chrome app), if any.
#[cfg(target_os = "macos")]
pub fn yt_music_app() -> Option<std::path::PathBuf> {
    let mut roots = vec![std::path::PathBuf::from("/Applications")];
    if let Some(home) = std::env::var_os("HOME") {
        roots.push(std::path::PathBuf::from(home).join("Applications"));
    }
    let wanted = ["yt music", "youtube music", "ytmusic", "youtube music app", "yt music app"];
    let mut dirs = Vec::new();
    for root in &roots {
        dirs.push(root.clone());
        if let Ok(entries) = std::fs::read_dir(root) {
            for e in entries.flatten() {
                let p = e.path();
                if p.is_dir() && p.extension().and_then(|x| x.to_str()) != Some("app") {
                    dirs.push(p);
                }
            }
        }
    }
    let mut found = Vec::new();
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for e in entries.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("app") {
                continue;
            }
            let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("").trim().to_lowercase();
            if wanted.contains(&stem.as_str()) {
                found.push(p);
            }
        }
    }
    // Prefer a Chrome YouTube Music app over a Safari one, then the exact Dock name "YT Music".
    found.sort_by_key(|p| {
        let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("").trim().to_lowercase();
        let chrome = if web_app_kind(p) == WebAppKind::ChromePwa { 0 } else { 1 };
        (chrome, if stem == "yt music" { 0 } else { 1 })
    });
    found.into_iter().next()
}

#[cfg(not(target_os = "macos"))]
pub fn yt_music_app() -> Option<std::path::PathBuf> {
    None
}

/// What kind of installed web app an `.app` bundle is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WebAppKind {
    /// Chrome "Install app" / shortcut bundle (has `CrAppModeShortcutID`, usually under
    /// `~/Applications/Chrome Apps.localized`).
    ChromePwa,
    /// Safari "Add to Dock" web app (`com.apple.Safari.WebApp.*`).
    SafariWebApp,
    Unknown,
}

/// Classify a web-app bundle from its path and its `Contents/Info.plist` bytes (XML or binary).
pub fn classify_web_app(path: &std::path::Path, info_plist: Option<&[u8]>) -> WebAppKind {
    let contains = |needle: &str| {
        info_plist
            .map(|b| b.windows(needle.len()).any(|w| w == needle.as_bytes()))
            .unwrap_or(false)
    };
    let in_chrome_apps = path
        .components()
        .any(|c| c.as_os_str().to_string_lossy() == "Chrome Apps.localized");
    if in_chrome_apps || contains("CrAppModeShortcutID") || contains("com.google.Chrome.app.") {
        WebAppKind::ChromePwa
    } else if contains("com.apple.Safari.WebApp") {
        WebAppKind::SafariWebApp
    } else {
        WebAppKind::Unknown
    }
}

pub fn web_app_kind(app: &std::path::Path) -> WebAppKind {
    let plist = std::fs::read(app.join("Contents").join("Info.plist")).ok();
    classify_web_app(app, plist.as_deref())
}

/// AppleScript: find the Chrome YouTube Music app window (a music.youtube.com window that is not a
/// regular Chrome window: app windows have no close button) and navigate it to the watch URL.
/// `open -a <Chrome PWA> <url>` ignores the URL and opens a new Home window instead.
#[cfg(target_os = "macos")]
const CHROME_PWA_NAV_SCRIPT: &str = r#"on run argv
set targetUrl to item 1 of argv
if application "Google Chrome" is not running then return "none"
tell application "Google Chrome"
repeat with w in windows
try
set u to URL of active tab of w
if u starts with "https://music.youtube.com" then
if (closeable of w is false) or (resizable of w is false) then
set URL of active tab of w to targetUrl
set index of w to 1
return "ok"
end if
end if
end try
end repeat
end tell
return "none"
end run"#;

/// Navigate the Chrome YouTube Music app window to `url`, retrying while the app starts up.
#[cfg(target_os = "macos")]
fn chrome_pwa_navigate(url: &str, attempts: u32) -> bool {
    for i in 0..attempts {
        if i > 0 {
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        let _ = CHROME_PWA_NAV_SCRIPT;
        if crate::chrome_user::navigate_yt_music_pwa(url) {
            return true;
        }
    }
    false
}

/// Open a YouTube Music watch URL in the YT Music web app (or the default browser).
/// Returns Ok(true) when it opened in the installed web app.
pub fn open_watch(video_id: &str) -> Result<bool, String> {
    let url = format!("https://music.youtube.com/watch?v={video_id}");
    #[cfg(target_os = "macos")]
    {
        if let Some(app) = yt_music_app() {
            if web_app_kind(&app) == WebAppKind::ChromePwa {
                // Reuse the running Chrome YouTube Music window when there is one.
                if chrome_pwa_navigate(&url, 1) {
                    let _ = std::process::Command::new("open").arg("-a").arg(&app).status();
                    return Ok(true);
                }
                // Not running (or no window yet): launch the app, then navigate its window.
                let launched = std::process::Command::new("open")
                    .arg("-a")
                    .arg(&app)
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false);
                if launched && chrome_pwa_navigate(&url, 24) {
                    let _ = std::process::Command::new("open").arg("-a").arg(&app).status();
                    return Ok(true);
                }
            } else {
                let ok = std::process::Command::new("open")
                    .arg("-a")
                    .arg(&app)
                    .arg(&url)
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false);
                if ok {
                    return Ok(true);
                }
            }
            // YouTube Music.app is installed. Do not open a second copy in regular Chrome.
            if web_app_kind(&app) == WebAppKind::ChromePwa {
                let _ = std::process::Command::new("open").arg("-a").arg(&app).status();
                return Err(
                    "YouTube Music is installed, but Sidekix could not reach its window in your Google Chrome."
                        .into(),
                );
            }
        }
        crate::apps::open_url(&url)?;
        Ok(false)
    }
    #[cfg(not(target_os = "macos"))]
    {
        crate::apps::open_url(&url)?;
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(p: &str) -> Option<String> {
        match_play(p).map(|r| r.query)
    }

    #[test]
    fn play_requests_match() {
        assert_eq!(q("play Drake").as_deref(), Some("drake"));
        assert_eq!(q("play Drake on YT Music").as_deref(), Some("drake"));
        assert_eq!(q("Play God's Plan on YouTube Music").as_deref(), Some("god's plan"));
        assert_eq!(q("can you play Blinding Lights please").as_deref(), Some("blinding lights"));
        assert_eq!(q("put on some jazz").as_deref(), Some("jazz"));
        assert_eq!(q("put on Drake").as_deref(), Some("drake"));
        assert_eq!(q("play this Drake song").as_deref(), Some("drake song"));
        assert_eq!(q("open YT Music and play Drake").as_deref(), Some("drake"));
        assert_eq!(q("open YouTube Music and play God's Plan").as_deref(), Some("god's plan"));
        assert_eq!(q("Hey Grok, play Not Like Us by Kendrick").as_deref(), Some("not like us by kendrick"));
    }

    #[test]
    fn non_music_requests_go_to_the_cli() {
        for p in [
            "play",
            "play music",
            "play the song",
            "play geoguessr",
            "play GeoGuessr on YT Music",
            "play piano",
            "play chess",
            "play a game",
            "play the video",
            "play this game",
            "play it",
            "play that",
            "pause",
            "play Drake and then open notes",
            "play Drake on Spotify",
            "play minecraft",
            "how do I play chess",
            "open tesla.com and play something",
            "open spotify and play Drake",
            "play youtube.com",
        ] {
            assert_eq!(q(p), None, "should not fast-path: {p}");
        }
    }

    #[test]
    fn classifies_web_apps() {
        use std::path::Path;
        let chrome_plist = br#"<plist><dict><key>CrAppModeShortcutID</key><string>cinhimbnkkaeohfgghhklpknlkffjgod</string></dict></plist>"#;
        let safari_plist = br#"<plist><dict><key>CFBundleIdentifier</key><string>com.apple.Safari.WebApp.D1A14805</string></dict></plist>"#;
        assert_eq!(
            classify_web_app(Path::new("/Users/a/Applications/Chrome Apps.localized/YouTube Music.app"), Some(chrome_plist)),
            WebAppKind::ChromePwa
        );
        // Path alone identifies Chrome apps even if the plist can't be read.
        assert_eq!(
            classify_web_app(Path::new("/Users/a/Applications/Chrome Apps.localized/YouTube Music.app"), None),
            WebAppKind::ChromePwa
        );
        assert_eq!(classify_web_app(Path::new("/Users/a/Applications/YT Music.app"), Some(chrome_plist)), WebAppKind::ChromePwa);
        assert_eq!(classify_web_app(Path::new("/Users/a/Applications/YT Music.app"), Some(safari_plist)), WebAppKind::SafariWebApp);
        assert_eq!(classify_web_app(Path::new("/Applications/Other.app"), None), WebAppKind::Unknown);
    }

    #[test]
    fn chrome_pwa_script_targets_app_windows() {
        // The navigation script must set the URL of the existing app window, never open a new one.
        #[cfg(target_os = "macos")]
        {
            assert!(CHROME_PWA_NAV_SCRIPT.contains("set URL of active tab of w to targetUrl"));
            assert!(CHROME_PWA_NAV_SCRIPT.contains("closeable of w is false"));
            assert!(!CHROME_PWA_NAV_SCRIPT.contains("make new"));
        }
    }

    #[test]
    fn parses_results() {
        let ytm = r#"{"contents":[{"musicResponsiveListItemRenderer":{"flexColumns":[
          {"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"God's Plan"}]}}},
          {"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"Drake"},{"text":" \u2022 "},{"text":"Scorpion"}]}}}],
          "playlistItemData":{"videoId":"FrsOnNxIrg8"}}}]}"#;
        assert_eq!(parse_ytmusic(ytm), Some(("FrsOnNxIrg8".into(), "God's Plan by Drake".into())));
        let yt = r#"<html><script nonce="x">var ytInitialData = {"a":[{"videoRenderer":{"videoId":"xpVfcZ0ZcFM","title":{"runs":[{"text":"Drake - God's Plan"}]}}}]};</script></html>"#;
        assert_eq!(parse_youtube(yt), Some(("xpVfcZ0ZcFM".into(), "Drake - God's Plan".into())));
    }
}

