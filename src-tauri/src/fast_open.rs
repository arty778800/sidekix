//! Local fast-path for simple, unambiguous "open a website / open an app" requests in
//! SuperGrok CLI mode. The Grok CLI agent spends many seconds reasoning and searching its
//! tools before it opens anything; when the request is plainly just "pull up Tesla's
//! website" or "open Safari", Sidekix opens it natively instead and replies right away.
//!
//! The matcher is deliberately strict: anything that looks like a question, a search, a
//! coding task, or a multi-step instruction returns None and goes to the CLI as before.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FastOpen {
    Url(String),
    App(String),
    SidekixChrome(Option<String>),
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

/// (verb, app_ok): verbs that may also mean an app launch.
const VERBS: &[(&str, bool)] = &[
    ("pull up", false),
    ("bring up", false),
    ("open up", true),
    ("open", true),
    ("launch", true),
    ("start", true),
    ("go to", false),
    ("goto", false),
    ("navigate to", false),
    ("take me to", false),
    ("visit", false),
    ("show me", false),
    ("load", false),
];

const SITE_SUFFIXES: &[&str] = &[" website", " web site", " site", " webpage", " web page", " homepage", " home page"];
const APP_SUFFIXES: &[&str] = &[" app", " application"];

/// Any of these words in the sentence means the prompt is more than a plain open request.
const BLOCKERS: &[&str] = &[
    "and", "then", "search", "find", "look", "tell", "check", "what", "whats", "how", "why", "who",
    "when", "where", "which", "price", "about", "summarize", "summarise", "read", "download", "buy",
    "compare", "explain", "after", "before", "also", "plus", "or", "if", "but", "with", "for", "in",
    "on", "it", "that", "this", "them", "there", "file", "folder", "document", "tab", "window", "chat",
    "settings", "menu", "panel", "code", "script", "run", "write", "make", "create",
    "close", "email", "news", "weather", "stock", "login", "log", "sign",
];

/// Spoken aliases for installed apps whose bundle name differs from what people say.
/// Each alias maps to candidate bundle names, tried in order.
const APP_ALIASES: &[(&str, &[&str])] = &[
    ("yt music", &["YT Music", "YouTube Music"]),
    ("youtube music", &["YT Music", "YouTube Music"]),
    ("ytmusic", &["YT Music", "YouTube Music"]),
    ("yt", &["YT Music", "YouTube Music"]),
    ("chrome", &["Google Chrome"]),
    ("settings", &["System Settings", "System Preferences"]),
    ("system settings", &["System Settings", "System Preferences"]),
    ("preferences", &["System Settings", "System Preferences"]),
    ("gmail", &["GMAIL & CHAT", "Gmail"]),
    ("gmail and chat", &["GMAIL & CHAT"]),
    ("google drive", &["Google Drive"]),
    ("drive", &["Google Drive"]),
    ("claude", &["Claude", "Claude Team"]),
    ("robinhood", &["Robinhood Legend", "Robinhood"]),
    ("webull", &["Webull Desktop", "Webull"]),
    ("calc", &["Calculator"]),
    ("vscode", &["Visual Studio Code"]),
    ("vs code", &["Visual Studio Code"]),
    ("texts", &["Messages"]),
    ("imessage", &["Messages"]),
    ("app store", &["App Store"]),
];

fn alias_candidates(name: &str) -> Option<&'static [&'static str]> {
    let n = name.replace('&', "and");
    let n = n.split_whitespace().collect::<Vec<_>>().join(" ");
    APP_ALIASES.iter().find(|(k, _)| *k == n).map(|(_, v)| *v)
}

const KNOWN_SITES: &[(&str, &str)] = &[
    ("tesla", "https://www.tesla.com"),
    ("youtube", "https://www.youtube.com"),
    ("google", "https://www.google.com"),
    ("gmail", "https://mail.google.com"),
    ("google maps", "https://maps.google.com"),
    ("google drive", "https://drive.google.com"),
    ("github", "https://github.com"),
    ("x", "https://x.com"),
    ("twitter", "https://x.com"),
    ("reddit", "https://www.reddit.com"),
    ("amazon", "https://www.amazon.com"),
    ("wikipedia", "https://www.wikipedia.org"),
    ("facebook", "https://www.facebook.com"),
    ("instagram", "https://www.instagram.com"),
    ("linkedin", "https://www.linkedin.com"),
    ("netflix", "https://www.netflix.com"),
    ("chatgpt", "https://chatgpt.com"),
    ("apple", "https://www.apple.com"),
    ("yahoo", "https://www.yahoo.com"),
    ("bing", "https://www.bing.com"),
    ("ebay", "https://www.ebay.com"),
    ("twitch", "https://www.twitch.tv"),
    ("outlook", "https://outlook.live.com"),
    ("hugging face", "https://huggingface.co"),
    ("huggingface", "https://huggingface.co"),
    ("stackoverflow", "https://stackoverflow.com"),
    ("stack overflow", "https://stackoverflow.com"),
    ("robinhood", "https://robinhood.com"),
    ("tradingview", "https://www.tradingview.com"),
    ("coinbase", "https://www.coinbase.com"),
];

fn strip_lead_ins(mut s: &str) -> &str {
    loop {
        let before = s;
        for lead in LEAD_INS {
            if let Some(rest) = s.strip_prefix(lead) {
                if let Some(rest) = rest.strip_prefix(' ') {
                    s = rest.trim_start();
                    break;
                } else if let Some(rest) = rest.strip_prefix(',') {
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

/// Explicit addresses only: "github.com", "www.tesla.com/models", "https://example.org/a".
fn explicit_url(target: &str) -> Option<String> {
    let t = target.trim().trim_end_matches('/');
    if t.is_empty() || t.contains(' ') {
        return None;
    }
    let rest = t
        .strip_prefix("https://")
        .or_else(|| t.strip_prefix("http://"))
        .unwrap_or(t);
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    if !host.contains('.') || host.starts_with('.') || host.ends_with('.') || host.contains("..") {
        return None;
    }
    if !host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') {
        return None;
    }
    let tld = host.rsplit('.').next().unwrap_or("");
    if tld.len() < 2 || !tld.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    if !rest.chars().all(|c| c.is_ascii_graphic()) {
        return None;
    }
    Some(if t.starts_with("http://") || t.starts_with("https://") {
        t.to_string()
    } else {
        format!("https://{t}")
    })
}

fn known_site(name: &str) -> Option<String> {
    KNOWN_SITES
        .iter()
        .find(|(k, _)| *k == name)
        .map(|(_, url)| url.to_string())
}

/// The user's own words: stuck-window / screenshot prompts wrap the question and end with
/// "My question: <words>" (or "My question about it: <words>").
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
    let s = s.trim();
    s.strip_suffix("Answer that, using what's on screen.").unwrap_or(s).trim()
}

/// Match a request to open / launch Sidekix Chrome (the managed CDP Chrome).
/// Returns Some(url) when it matches (url is the optional "... to <url>" target).
/// Case-insensitive; ignores lead-ins ("hey grok", "please", ...), trailing "please" / "for me",
/// and the stuck-window / screenshot context wrapper added while SIDEKIX is melded.
/// Checked before any installed-app lookup so "Sidekix chrome" is never treated as Sidekix.app.
pub fn match_sidekix_chrome(prompt: &str) -> Option<Option<String>> {
    let raw = user_words(prompt);
    if raw.is_empty() || raw.len() > 300 || raw.contains('\n') {
        return None;
    }
    let mut s = raw.to_lowercase().replace(['\u{2019}', '\u{2018}'], "'");
    s = s.trim_matches(|c: char| c == '"' || c == '\u{201c}' || c == '\u{201d}').trim().to_string();
    s = s.trim_end_matches(['.', '!', '?', ' ']).to_string();
    let mut s = strip_lead_ins(s.trim()).to_string();
    if let Some(rest) = s.strip_prefix(',') {
        s = strip_lead_ins(rest.trim_start()).to_string();
    }
    for tail in [" please", " for me", " now"] {
        if let Some(rest) = s.strip_suffix(tail) {
            s = rest.trim_end().to_string();
        }
    }
    s = s.trim_end_matches(['.', '!', '?', ' ']).to_string();
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");

    // Optional "... to <url>" target.
    let (head, url) = match s.split_once(" to ") {
        Some((h, u)) => {
            let u = u.trim();
            (h.trim().to_string(), if u.is_empty() { None } else { Some(u.to_string()) })
        }
        None => (s.clone(), None),
    };
    let toks: Vec<&str> = head.split(' ').filter(|t| !t.is_empty()).collect();
    if toks.is_empty() {
        return None;
    }
    let mut i = 0;
    let two = |a: &str, b: &str| toks.first() == Some(&a) && toks.get(1) == Some(&b);
    if two("open", "up") || two("pull", "up") || two("bring", "up") || two("show", "me") {
        i = 2;
    } else if matches!(toks[0], "open" | "launch" | "start" | "show" | "load" | "new" | "create") {
        i = 1;
    } else {
        return None;
    }
    while i < toks.len() && matches!(toks[i], "a" | "the" | "new" | "another") {
        i += 1;
    }
    if toks.get(i) != Some(&"sidekix") {
        return None;
    }
    i += 1;
    if !matches!(toks.get(i), Some(&"chrome") | Some(&"browser")) {
        return None;
    }
    i += 1;
    if matches!(toks.get(i), Some(&"window") | Some(&"app")) {
        i += 1;
    }
    if i != toks.len() {
        return None;
    }
    Some(url)
}

/// Match a plain one-shot open request. The installed_app callback answers whether a name is an
/// installed app (exact, case-insensitive) and returns its display name.
pub fn match_fast_open(prompt: &str, installed_app: &dyn Fn(&str) -> Option<String>) -> Option<FastOpen> {
    if let Some(url) = match_sidekix_chrome(prompt) {
        return Some(FastOpen::SidekixChrome(url));
    }
    let raw = prompt.trim();
    if raw.is_empty() || raw.len() > 120 || raw.contains('\n') {
        return None;
    }
    let mut s = raw.to_lowercase().replace(['\u{2019}', '\u{2018}'], "'");
    if s.contains('?') && !s.ends_with('?') {
        return None;
    }
    s = s.trim_end_matches(['.', '!', '?', ' ']).to_string();
    if s.contains('?') || (s.contains(',') && !s.starts_with("grok,")) || s.contains(';') {
        return None;
    }
    if s.contains(':') && !s.contains("://") {
        return None;
    }
    let mut s = strip_lead_ins(s.trim()).to_string();
    if let Some(rest) = s.strip_suffix(" please") {
        s = rest.trim_end().to_string();
    }
    if let Some(rest) = s.strip_suffix(" for me") {
        s = rest.trim_end().to_string();
    }

    let (verb_app_ok, mut target) = VERBS.iter().find_map(|(verb, app_ok)| {
        s.strip_prefix(verb)
            .and_then(|rest| rest.strip_prefix(' '))
            .map(|rest| (*app_ok, rest.trim().to_string()))
    })?;

    let mut wants_site = false;
    let mut wants_app = false;
    for suf in SITE_SUFFIXES {
        if let Some(rest) = target.strip_suffix(suf) {
            target = rest.trim_end().to_string();
            wants_site = true;
            break;
        }
    }
    if !wants_site {
        for suf in APP_SUFFIXES {
            if let Some(rest) = target.strip_suffix(suf) {
                target = rest.trim_end().to_string();
                wants_app = true;
                break;
            }
        }
    }
    for art in ["the ", "my "] {
        if let Some(rest) = target.strip_prefix(art) {
            target = rest.trim_start().to_string();
            break;
        }
    }
    let target = target
        .trim_matches(|c| c == '"' || c == '\'' || c == '<' || c == '>')
        .to_string();
    if target.is_empty() || target.split_whitespace().count() > 3 {
        return None;
    }

    let words: Vec<String> = s
        .replace('\'', "")
        .split(|c: char| c.is_whitespace())
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_string())
        .collect();
    let alias_target = alias_candidates(&target).is_some();
    for b in BLOCKERS {
        // "open settings" names the System Settings app; other uses of the word stay blocked.
        if alias_target && *b == "settings" && target == "settings" {
            continue;
        }
        if b.contains(' ') {
            if s.contains(b) {
                return None;
            }
        } else if words.iter().any(|w| w == b) {
            return None;
        }
    }

    if wants_site || !wants_app {
        if let Some(url) = explicit_url(&target) {
            return Some(FastOpen::Url(url));
        }
        let site_name = target.strip_suffix("'s").unwrap_or(&target).to_string();
        if let Some(url) = known_site(&site_name) {
            return Some(FastOpen::Url(url));
        }
    }
    if wants_site {
        return None;
    }
    // Possessives are never app names.
    if target.contains('\'') {
        return None;
    }
    if verb_app_ok || wants_app {
        if let Some(cands) = alias_candidates(&target) {
            for c in cands {
                if let Some(name) = installed_app(&c.to_lowercase()) {
                    return Some(FastOpen::App(name));
                }
            }
        }
        if target
            .chars()
            .all(|c| c.is_alphanumeric() || c == ' ' || c == '-' || c == '.' || c == '+' || c == '&')
        {
            if let Some(name) = installed_app(&target) {
                return Some(FastOpen::App(name));
            }
            // Trailing spaces in bundle names ("GMAIL & CHAT ") and case are ignored by the lookup.
        }
    }
    None
}

/// Exact (case-insensitive) installed macOS app lookup. Unlike the fuzzy app matcher, this never
/// fuzzy-matches, so "open google" is not treated as "Google Chrome".
#[cfg(target_os = "macos")]
pub fn installed_app_exact(name: &str) -> Option<String> {
    let want = name.trim().to_lowercase();
    if want.is_empty() {
        return None;
    }
    let mut roots = vec![
        std::path::PathBuf::from("/Applications"),
        std::path::PathBuf::from("/System/Applications"),
        std::path::PathBuf::from("/System/Applications/Utilities"),
        std::path::PathBuf::from("/Applications/Utilities"),
    ];
    if let Some(home) = std::env::var_os("HOME") {
        roots.push(std::path::PathBuf::from(home).join("Applications"));
    }
    for root in roots {
        let Ok(entries) = std::fs::read_dir(&root) else { continue };
        let mut paths: Vec<std::path::PathBuf> = entries.flatten().map(|e| e.path()).collect();
        let subdirs: Vec<std::path::PathBuf> = paths
            .iter()
            .filter(|p| p.is_dir() && p.extension().and_then(|e| e.to_str()) != Some("app"))
            .cloned()
            .collect();
        for d in subdirs {
            if let Ok(inner) = std::fs::read_dir(&d) {
                paths.extend(inner.flatten().map(|e| e.path()));
            }
        }
        for path in paths {
            if path.extension().and_then(|e| e.to_str()) != Some("app") {
                continue;
            }
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                if stem.trim().to_lowercase() == want.trim() {
                    return Some(stem.trim().to_string());
                }
            }
        }
    }
    None
}

#[cfg(not(target_os = "macos"))]
pub fn installed_app_exact(_name: &str) -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apps(name: &str) -> Option<String> {
        match name {
            "safari" => Some("Safari".into()),
            "spotify" => Some("Spotify".into()),
            "terminal" => Some("Terminal".into()),
            "google chrome" => Some("Google Chrome".into()),
            "notes" => Some("Notes".into()),
            _ => None,
        }
    }

    fn m(p: &str) -> Option<FastOpen> {
        match_fast_open(p, &apps)
    }

    fn url(u: &str) -> Option<FastOpen> {
        Some(FastOpen::Url(u.into()))
    }

    #[test]
    fn positive_website_requests() {
        assert_eq!(m("can you pull up Tesla's website?"), url("https://www.tesla.com"));
        assert_eq!(m("Can you pull up Tesla\u{2019}s website?"), url("https://www.tesla.com"));
        assert_eq!(m("pull up tesla"), url("https://www.tesla.com"));
        assert_eq!(m("Pull up the Tesla website"), url("https://www.tesla.com"));
        assert_eq!(m("open tesla.com"), url("https://tesla.com"));
        assert_eq!(m("open github.com"), url("https://github.com"));
        assert_eq!(m("go to youtube"), url("https://www.youtube.com"));
        assert_eq!(m("open Google"), url("https://www.google.com"));
        assert_eq!(m("please open https://example.org/docs"), url("https://example.org/docs"));
        assert_eq!(m("take me to reddit"), url("https://www.reddit.com"));
        assert_eq!(m("could you bring up Wikipedia please"), url("https://www.wikipedia.org"));
    }

    #[test]
    fn positive_app_requests() {
        assert_eq!(m("open Spotify"), Some(FastOpen::App("Spotify".into())));
        assert_eq!(m("launch Spotify"), Some(FastOpen::App("Spotify".into())));
        assert_eq!(m("open Safari"), Some(FastOpen::App("Safari".into())));
        assert_eq!(m("can you open the Terminal app?"), Some(FastOpen::App("Terminal".into())));
        assert_eq!(m("open Google Chrome"), Some(FastOpen::App("Google Chrome".into())));
    }

    #[test]
    fn alias_app_requests() {
        fn mac_apps(name: &str) -> Option<String> {
            match name.trim() {
                "yt music" => Some("YT Music".into()),
                "google chrome" => Some("Google Chrome".into()),
                "system settings" => Some("System Settings".into()),
                "gmail & chat" => Some("GMAIL & CHAT".into()),
                "google drive" => Some("Google Drive".into()),
                "messages" => Some("Messages".into()),
                "safari" => Some("Safari".into()),
                _ => None,
            }
        }
        let a = |p: &str| match_fast_open(p, &mac_apps);
        assert_eq!(a("open YT Music"), Some(FastOpen::App("YT Music".into())));
        assert_eq!(a("open YouTube Music"), Some(FastOpen::App("YT Music".into())));
        assert_eq!(a("launch the YT Music app"), Some(FastOpen::App("YT Music".into())));
        assert_eq!(a("open chrome"), Some(FastOpen::App("Google Chrome".into())));
        assert_eq!(a("open settings"), Some(FastOpen::App("System Settings".into())));
        assert_eq!(a("open messages"), Some(FastOpen::App("Messages".into())));
        // Aliases for apps that aren't installed are not fast-pathed.
        // Known website names still open the website, as before.
        assert_eq!(a("open robinhood"), Some(FastOpen::Url("https://robinhood.com".into())));
        // Compound requests still go to the AI.
        assert_eq!(a("open YT Music and play Drake"), None);
        assert_eq!(a("open tesla.com and compare the Model Y trims"), None);
        assert_eq!(a("open settings and turn on dark mode"), None);
    }

    #[test]
    fn negative_requests_go_to_the_cli() {
        for p in [
            "open tesla.com and check the Model Y price",
            "what is Tesla's stock price?",
            "tell me about Tesla's website",
            "pull up Tesla's website and summarize it",
            "search for tesla on google",
            "open youtube and search for cats",
            "open the file report.pdf",
            "open chat",
            "open spotify and play music",
            "write a script that opens tesla.com",
            "how do I open Safari",
            "open photoshop",
            "can you help me",
            "open it",
            "go to the next page",
            "pull up the tesla website, then log in",
        ] {
            assert_eq!(m(p), None, "should not fast-path: {p}");
        }
    }

    #[test]
    fn sidekix_chrome_shortcut_is_not_hijacked_by_sidekix_app() {
        // Pretend "Sidekix" (and even "Sidekix Chrome") are installed apps.
        fn with_sidekix(name: &str) -> Option<String> {
            match name.trim() {
                "sidekix" => Some("Sidekix".into()),
                "sidekix chrome" => Some("Sidekix".into()),
                "safari" => Some("Safari".into()),
                _ => None,
            }
        }
        let w = |p: &str| match_fast_open(p, &with_sidekix);
        let chrome = Some(FastOpen::SidekixChrome(None));
        for p in [
            "Open Sidekix chrome",
            "open sidekix chrome",
            "OPEN SIDEKIX CHROME",
            "Open Sidekix Chrome.",
            "launch sidekix chrome",
            "start sidekix chrome",
            "new sidekix chrome window",
            "open a sidekix chrome window",
            "open a new sidekix chrome window",
            "hey grok open sidekix chrome",
            "Hey Grok, open Sidekix Chrome please",
            "please open sidekix chrome for me",
            "can you open sidekix chrome?",
            "open sidekix browser",
        ] {
            assert_eq!(w(p), chrome, "should launch Sidekix Chrome: {p}");
            assert_eq!(match_sidekix_chrome(p), Some(None), "{p}");
        }
        // Melded to another window (e.g. X): the question arrives wrapped in window context.
        let melded = "I've stuck you to a window on my screen. Here is its live content. Answer my question using it; if my question isn't about these windows, just answer normally.\n\n--- Window 1 of 1: \"X\" (X)\n[No readable text; the attached picture shows this window.]\n\nMy question: Open Sidekix chrome";
        assert_eq!(w(melded), chrome);
        let shot = "This is a screenshot of the window I'm using right now.\nWindow title: X\nApp: X\n\nMy question about it: open a sidekix chrome window\nAnswer that, using what's on screen.";
        assert_eq!(w(shot), chrome);
        // "... to <url>" keeps the target.
        assert_eq!(w("open sidekix chrome to x.com"), Some(FastOpen::SidekixChrome(Some("x.com".into()))));
        // Plain "open Sidekix" still opens the Sidekix app.
        assert_eq!(w("open Sidekix"), Some(FastOpen::App("Sidekix".into())));
        // Unrelated requests are not Sidekix Chrome.
        for p in ["open chrome", "open sidekix chrome and play drake", "what is sidekix chrome", "close sidekix chrome"] {
            assert_eq!(match_sidekix_chrome(p), None, "{p}");
        }
    }
}
