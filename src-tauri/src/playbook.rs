//! v0.9.5.2: playbook memory.
//!
//! After a window-engagement task succeeds (for example playing a C major scale on epiano.org),
//! Sidekix saves a compact playbook in <workspace>/playbooks/<slug>.json: the site, the
//! key-to-coordinate map read by the piano text-map pass, the tools used, and the sequence of
//! window_act steps that worked. When a later request names the same site (or has the same
//! intent on a site already seen), window_look on that site adds the saved playbook to its
//! text, so Grok can reuse the key map and the winning steps instead of working them out again.
//!
//! Playbooks are hints only. They never click anything, never change a permission, and a
//! window_act still asks the user exactly as before.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use serde::{Deserialize, Serialize};

const DIR: &str = "playbooks";
/// Most actions kept in one playbook.
const MAX_ACTIONS: usize = 200;
/// Most keys kept in one playbook's key map.
const MAX_KEYS: usize = 96;
/// v0.9.5.5: most steps of the full sequence kept in one playbook.
const MAX_STEPS: usize = 300;
/// Longest stored argument text for one step.
const MAX_ARGS_CHARS: usize = 1500;
/// Most playbooks loaded at once.
const MAX_PLAYBOOKS: usize = 200;

/// One key of a saved key map, in the picture pixels window_act uses.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KeyCoord {
    /// Note name ("C4", "C#4") or keycap label ("key 'a'").
    pub key: String,
    pub x: i32,
    pub y: i32,
}

/// One step that worked.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlaybookAction {
    /// click, right-click, double-click, drag, move, type, key, scroll or wait.
    pub kind: String,
    /// Key of the key map under the click point, typed text, or key combo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<i32>,
    /// Wait or hold in ms (for wait steps, the wait itself).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_ms: Option<u64>,
}

/// v0.9.5.5: which part of the task a recorded step belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaybookStepKind {
    /// Going to the page: browser_navigate, browser_navigate_back/forward, browser_reload, open_url.
    Navigate,
    /// Setup on the page before the action loop: snapshots, looks, finding or opening the
    /// interactive element (for example the piano keyboard or a song in the library).
    UiOpen,
    /// The action loop itself: window_act batches, browser_evaluate clicks, typing, key presses.
    Act,
}

impl PlaybookStepKind {
    /// Replay order: navigation, then UI-open steps, then the action loop.
    pub fn rank(self) -> u8 {
        match self {
            PlaybookStepKind::Navigate => 0,
            PlaybookStepKind::UiOpen => 1,
            PlaybookStepKind::Act => 2,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            PlaybookStepKind::Navigate => "navigate",
            PlaybookStepKind::UiOpen => "ui_open",
            PlaybookStepKind::Act => "act",
        }
    }
}

/// v0.9.5.5: one step of the full ordered task sequence.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlaybookStep {
    pub kind: PlaybookStepKind,
    /// Tool that ran the step ("browser_navigate", "browser_evaluate", "window_act", ...).
    #[serde(default)]
    pub tool: String,
    /// Short human-readable description of the step.
    #[serde(default)]
    pub summary: String,
    /// Page address for navigation steps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_url: Option<String>,
    /// Element ref, selector or label the step worked on, when the call named one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selector: Option<String>,
    /// Compact JSON of the call's arguments (capped), so the step can be repeated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Playbook {
    /// Slug from host + intent; also the file name.
    pub id: String,
    pub site_url: String,
    /// Normalized lowercase host without "www.".
    pub host: String,
    /// Normalized task keywords.
    pub intent: String,
    #[serde(default)]
    pub key_map: Vec<KeyCoord>,
    /// Picture size the key map and coordinates were read in.
    #[serde(default)]
    pub picture: Option<(u32, u32)>,
    #[serde(default)]
    pub unlocked_tools: Vec<String>,
    #[serde(default)]
    pub actions: Vec<PlaybookAction>,
    /// v0.9.5.5: the full ordered task sequence (navigation, UI-open steps, action loop).
    /// Missing in playbooks saved by 0.9.5.2-0.9.5.4, which then load with an empty list.
    #[serde(default)]
    pub steps: Vec<PlaybookStep>,
    #[serde(default)]
    pub created_at_ms: u64,
    #[serde(default)]
    pub updated_at_ms: u64,
    #[serde(default)]
    pub success_count: u32,
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn playbooks_dir(workspace: &Path) -> PathBuf {
    workspace.join(DIR)
}

/// Lowercase host without scheme, port, path or a leading "www.". Accepts a bare host too.
pub fn normalize_host(site_url_or_host: &str) -> String {
    let mut s = site_url_or_host.trim().to_lowercase();
    if let Some((_, rest)) = s.split_once("://") {
        s = rest.to_string();
    }
    let s = s.trim_start_matches('/');
    let s = s.split(['/', '?', '#']).next().unwrap_or("");
    let s = s.rsplit('@').next().unwrap_or("");
    let s = s.split(':').next().unwrap_or("");
    s.strip_prefix("www.").unwrap_or(s).trim_matches('.').to_string()
}

/// Hosts named in free text, including spoken "epiano dot org".
#[allow(dead_code)]
pub fn hosts_in_text(text: &str) -> Vec<String> {
    let lowered = text.to_lowercase().replace(" dot ", ".");
    let mut out = Vec::new();
    for raw in lowered.split(|c: char| c.is_whitespace() || matches!(c, ',' | '"' | '\'' | '(' | ')' | '<' | '>' | ';' | '!' | '?')) {
        let token = raw.trim_matches(|c: char| matches!(c, '.' | ':'));
        if token.is_empty() {
            continue;
        }
        let host = normalize_host(token);
        let Some((name, tld)) = host.rsplit_once('.') else { continue };
        let tld_ok = (2..=12).contains(&tld.len()) && tld.chars().all(|c| c.is_ascii_alphabetic());
        let name_ok = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'));
        // Skip things like "0.9.5" or file names such as "notes.txt".
        const FILE_EXT: &[&str] = &["txt", "md", "pdf", "json", "png", "jpg", "docx", "csv", "exe", "rs", "ts", "tsx", "js", "py", "zip", "log"];
        if tld_ok && name_ok && !FILE_EXT.contains(&tld) && !out.contains(&host) {
            out.push(host);
        }
    }
    out
}

const STOP: &[&str] = &[
    "the", "a", "an", "and", "or", "to", "of", "in", "on", "at", "for", "from", "with", "please", "can", "you", "me", "my",
    "this", "that", "it", "is", "be", "then", "using", "use", "browser", "open", "go", "allow", "tools", "tool", "task",
    "interaction", "each", "one", "per", "dot", "org", "com", "net", "www", "https", "http", "sidekix", "grok", "now",
];

/// Task keywords: lowercase words, stop words and hosts removed, simple plural trimmed.
pub fn intent_keywords(text: &str) -> Vec<String> {
    let lowered = text.to_lowercase().replace(" dot ", ".");
    let mut out: Vec<String> = Vec::new();
    for raw in lowered.split(|c: char| !(c.is_alphanumeric() || c == '#')) {
        let mut w = raw.trim_matches('#').to_string();
        if raw.contains('#') && raw.len() <= 4 {
            w = raw.to_string();
        }
        if w.len() < 2 && !w.chars().all(|c| c.is_ascii_digit()) || w.is_empty() {
            continue;
        }
        if STOP.contains(&w.as_str()) || w.contains('.') {
            continue;
        }
        if w.len() > 4 && w.ends_with('s') && !w.ends_with("ss") {
            w.pop();
        }
        if !out.contains(&w) {
            out.push(w);
        }
    }
    out
}

pub fn normalize_intent(text: &str) -> String {
    intent_keywords(text).join(" ")
}

fn slugify(s: &str) -> String {
    let mut out = String::new();
    for c in s.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').chars().take(80).collect()
}

pub fn playbook_id(host: &str, intent: &str) -> String {
    let id = slugify(&format!("{} {}", normalize_host(host), intent_keywords(intent).join(" ")));
    if id.is_empty() { "playbook".into() } else { id }
}

fn safe_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 120 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Write a playbook to <workspace>/playbooks/<id>.json (temp file + rename). If a playbook with
/// the same id exists, keeps its created time and adds to its success count.
pub fn save_playbook(workspace: &Path, playbook: &Playbook) -> Result<PathBuf, String> {
    if !safe_id(&playbook.id) {
        return Err("Bad playbook id.".into());
    }
    let dir = playbooks_dir(workspace);
    std::fs::create_dir_all(&dir).map_err(|e| format!("Could not create the playbooks folder: {e}"))?;
    let path = dir.join(format!("{}.json", playbook.id));
    let mut pb = playbook.clone();
    if let Some(old) = std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str::<Playbook>(&t).ok()) {
        pb.created_at_ms = old.created_at_ms;
        pb.success_count = old.success_count.saturating_add(pb.success_count.max(1));
    }
    pb.key_map.truncate(MAX_KEYS);
    pb.actions.truncate(MAX_ACTIONS);
    pb.steps.truncate(MAX_STEPS);
    let json = serde_json::to_string_pretty(&pb).map_err(|e| e.to_string())?;
    let tmp = dir.join(format!("{}.json.tmp", playbook.id));
    std::fs::write(&tmp, json).map_err(|e| format!("Could not write the playbook: {e}"))?;
    if path.exists() {
        let _ = std::fs::remove_file(&path);
    }
    std::fs::rename(&tmp, &path).map_err(|e| format!("Could not save the playbook: {e}"))?;
    Ok(path)
}

/// Every readable playbook. A missing folder gives an empty list; unreadable or corrupt files are skipped.
pub fn load_playbooks(workspace: &Path) -> Vec<Playbook> {
    let Ok(entries) = std::fs::read_dir(playbooks_dir(workspace)) else { return Vec::new() };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        if let Some(pb) = std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str::<Playbook>(&t).ok()) {
            if safe_id(&pb.id) {
                out.push(pb);
            }
        }
        if out.len() >= MAX_PLAYBOOKS {
            break;
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

pub fn delete_playbook_file(workspace: &Path, id: &str) -> Result<bool, String> {
    if !safe_id(id) {
        return Err("Bad playbook id.".into());
    }
    let path = playbooks_dir(workspace).join(format!("{id}.json"));
    if !path.exists() {
        return Ok(false);
    }
    std::fs::remove_file(&path).map(|_| true).map_err(|e| format!("Could not delete the playbook: {e}"))
}

fn overlap(a: &[String], b: &[String]) -> f32 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let common = a.iter().filter(|w| b.contains(w)).count() as f32;
    common / (a.len().min(b.len()) as f32)
}

/// Best playbook for a request. With a site: same host, and intent overlap at least 0.34 (or the
/// request has no keywords). Without a site: intent overlap at least 0.75 and at least two shared
/// keywords, so an unrelated request never picks up a playbook.
pub fn match_playbook<'a>(playbooks: &'a [Playbook], site_url_or_host: Option<&str>, intent: &str) -> Option<&'a Playbook> {
    let host = site_url_or_host.map(normalize_host).filter(|h| !h.is_empty());
    let words = intent_keywords(intent);
    let mut best: Option<(f32, &Playbook)> = None;
    for pb in playbooks {
        let pb_words = intent_keywords(&pb.intent);
        let score = match &host {
            Some(h) => {
                if normalize_host(&pb.host) != *h {
                    continue;
                }
                let o = overlap(&words, &pb_words);
                if !(words.is_empty() || pb_words.is_empty() || o >= 0.34) {
                    continue;
                }
                1.0 + o
            }
            None => {
                let o = overlap(&words, &pb_words);
                let shared = words.iter().filter(|w| pb_words.contains(w)).count();
                if o < 0.75 || shared < 2 {
                    continue;
                }
                o
            }
        };
        let better = match best {
            None => true,
            Some((s, b)) => score > s + 1e-6 || ((score - s).abs() <= 1e-6 && pb.success_count > b.success_count),
        };
        if better {
            best = Some((score, pb));
        }
    }
    best.map(|(_, pb)| pb)
}

/// Compact context block for window_look.
pub fn format_playbook_context(playbook: &Playbook) -> String {
    let mut out = format!(
        "\nSaved playbook \"{}\" from an earlier successful run on {} (worked {} time(s)). Reuse it instead of working the page out again; coordinates are picture pixels",
        playbook.id,
        playbook.host,
        playbook.success_count.max(1)
    );
    if let Some((w, h)) = playbook.picture {
        out.push_str(&format!(" of a {w}x{h} picture, so scale them if this picture is a different size"));
    }
    out.push('.');
    if !playbook.key_map.is_empty() {
        out.push_str("\nSaved key map: ");
        let parts: Vec<String> = playbook.key_map.iter().map(|k| format!("{} @ ({}, {})", k.key, k.x, k.y)).collect();
        out.push_str(&parts.join("; "));
    }
    if !playbook.unlocked_tools.is_empty() {
        out.push_str(&format!("\nTools used then: {}", playbook.unlocked_tools.join(", ")));
    }
    if !playbook.actions.is_empty() {
        out.push_str("\nSteps that worked: ");
        let parts: Vec<String> = playbook
            .actions
            .iter()
            .take(60)
            .map(|a| {
                let mut s = a.kind.clone();
                if let Some(t) = &a.target {
                    s.push_str(&format!(" {t}"));
                }
                if let (Some(x), Some(y)) = (a.x, a.y) {
                    if a.kind != "wait" {
                        s.push_str(&format!(" @{x},{y}"));
                    }
                }
                if let Some(ms) = a.wait_ms {
                    if a.kind == "wait" {
                        s.push_str(&format!(" {ms} ms"));
                    }
                }
                s
            })
            .collect();
        out.push_str(&parts.join("; "));
        if playbook.actions.len() > 60 {
            out.push_str(&format!("; … {} more", playbook.actions.len() - 60));
        }
    }
    // v0.9.5.5: replay the full sequence in order so setup steps are not skipped.
    let replay = replay_steps(playbook);
    if !replay.is_empty() {
        out.push_str(&format_replay(&replay));
    }
    out.push_str("\nPermissions are unchanged: window_act still asks the user as usual.");
    out
}

/// v0.9.5.5: the steps to replay for a saved playbook, in phase order: every navigation step,
/// then every UI-open/setup step, then the action loop. Order inside each phase is kept.
/// An older playbook without recorded steps is rebuilt from its site address (navigation)
/// and its saved window_act actions (the action loop).
pub fn replay_steps(playbook: &Playbook) -> Vec<PlaybookStep> {
    let mut steps = playbook.steps.clone();
    if steps.is_empty() {
        if !playbook.site_url.is_empty() {
            steps.push(PlaybookStep {
                kind: PlaybookStepKind::Navigate,
                tool: "browser_navigate".into(),
                summary: format!("Open {}", playbook.site_url),
                target_url: Some(playbook.site_url.clone()),
                selector: None,
                args: None,
            });
        }
        for a in &playbook.actions {
            steps.push(PlaybookStep {
                kind: PlaybookStepKind::Act,
                tool: crate::engage::ACT.into(),
                summary: describe_action(a),
                target_url: None,
                selector: a.target.clone(),
                args: None,
            });
        }
    } else if !steps.iter().any(|s| s.kind == PlaybookStepKind::Navigate) && !playbook.site_url.is_empty() {
        steps.insert(0, PlaybookStep {
            kind: PlaybookStepKind::Navigate,
            tool: "browser_navigate".into(),
            summary: format!("Open {}", playbook.site_url),
            target_url: Some(playbook.site_url.clone()),
            selector: None,
            args: None,
        });
    }
    steps.sort_by_key(|s| s.kind.rank());
    steps
}

fn describe_action(a: &PlaybookAction) -> String {
    let mut t = a.kind.clone();
    if let Some(target) = &a.target {
        t.push_str(&format!(" {target}"));
    }
    if let (Some(x), Some(y)) = (a.x, a.y) {
        if a.kind != "wait" {
            t.push_str(&format!(" @{x},{y}"));
        }
    }
    if let Some(ms) = a.wait_ms {
        if a.kind == "wait" {
            t.push_str(&format!(" {ms} ms"));
        }
    }
    t
}

/// v0.9.5.5: numbered replay list grouped by phase.
pub fn format_replay(steps: &[PlaybookStep]) -> String {
    let mut out = String::from(
        "\nFull task sequence that worked. Replay it in this exact order and do not skip any step: navigation first, then the UI-open/setup steps, then the action loop.",
    );
    let mut phase: Option<PlaybookStepKind> = None;
    for (i, s) in steps.iter().enumerate() {
        if phase != Some(s.kind) {
            phase = Some(s.kind);
            out.push_str(match s.kind {
                PlaybookStepKind::Navigate => "\n1) Navigate:",
                PlaybookStepKind::UiOpen => "\n2) Open the UI / set up:",
                PlaybookStepKind::Act => "\n3) Action loop:",
            });
        }
        let mut line = format!("\n  {}. {} · [{}] {}", i + 1, s.kind.label(), s.tool, s.summary);
        if let Some(url) = &s.target_url {
            if !s.summary.contains(url.as_str()) {
                line.push_str(&format!(" ({url})"));
            }
        }
        if let Some(sel) = &s.selector {
            if s.kind != PlaybookStepKind::Act || !s.summary.contains(sel.as_str()) {
                line.push_str(&format!(" [element: {sel}]"));
            }
        }
        if let Some(args) = &s.args {
            if s.kind != PlaybookStepKind::Navigate {
                line.push_str(&format!(" args: {args}"));
            }
        }
        out.push_str(&line);
    }
    out
}

/// Parse the piano text-map pass output ("... C4 @ (50, 400) [..]; C#4 (key 'w') @ (x, y) ...").
pub fn parse_key_map(text: &str) -> Vec<KeyCoord> {
    let Some(start) = text.find("Piano key map") else { return Vec::new() };
    let body = &text[start..];
    let body = body.split_once("):").map(|(_, b)| b).unwrap_or(body);
    let mut out = Vec::new();
    for part in body.split(';') {
        let part = part.trim();
        let Some((name, rest)) = part.split_once(" @ (") else { continue };
        let Some((coords, _)) = rest.split_once(')') else { continue };
        let Some((x, y)) = coords.split_once(',') else { continue };
        let (Ok(x), Ok(y)) = (x.trim().parse::<i32>(), y.trim().parse::<i32>()) else { continue };
        let key = name.trim().trim_end_matches(" black").trim().to_string();
        if !key.is_empty() {
            out.push(KeyCoord { key, x, y });
        }
        if out.len() >= MAX_KEYS {
            break;
        }
    }
    out
}

// ---------------------------------------------------------------- per-request recording

#[derive(Default)]
struct Run {
    intent: String,
    site_url: Option<String>,
    host: Option<String>,
    picture: Option<(u32, u32)>,
    key_map: Vec<KeyCoord>,
    tools: Vec<String>,
    actions: Vec<PlaybookAction>,
    /// v0.9.5.5: every recorded step of this request, in call order.
    steps: Vec<PlaybookStep>,
    acted_ok: bool,
    stopped: bool,
    used_playbook: Option<String>,
}

static RUNS: LazyLock<Mutex<BTreeMap<u32, Run>>> = LazyLock::new(Default::default);

/// chat::ask_grok: a request started.
pub fn begin_request(request_id: u32, user_text: &str) {
    let mut runs = RUNS.lock().unwrap();
    if runs.len() > 32 {
        runs.clear();
    }
    runs.insert(
        request_id,
        Run { intent: user_text.chars().take(500).collect(), ..Run::default() },
    );
}

fn note_tool(run: &mut Run, tool: &str) {
    if !run.tools.iter().any(|t| t == tool) {
        run.tools.push(tool.to_string());
    }
}

/// window_look on a window with a page address: remember the site, the key map, and return the
/// saved playbook context for this site if one matches.
pub fn on_look(request_id: u32, workspace: &Path, url: Option<&str>, look_text: &str, picture: (u32, u32)) -> String {
    let Some(url) = url.filter(|u| u.starts_with("http")) else { return String::new() };
    let host = normalize_host(url);
    if host.is_empty() {
        return String::new();
    }
    let keys = parse_key_map(look_text);
    let intent = {
        let mut runs = RUNS.lock().unwrap();
        let Some(run) = runs.get_mut(&request_id) else { return String::new() };
        // Keep the first site acted on; a look at another site later doesn't overwrite it.
        if run.host.is_none() || (run.actions.is_empty() && run.host.as_deref() != Some(host.as_str())) {
            run.host = Some(host.clone());
            run.site_url = Some(url.to_string());
            run.picture = Some(picture);
        }
        if !keys.is_empty() && run.host.as_deref() == Some(host.as_str()) {
            run.key_map = keys;
        }
        note_tool(run, crate::engage::LOOK);
        // v0.9.5.5: a look at the site is a setup step; repeated looks in a row count once.
        let repeated = run.steps.last().is_some_and(|l| l.tool == crate::engage::LOOK);
        if !repeated {
            push_step(run, PlaybookStep {
                kind: PlaybookStepKind::UiOpen,
                tool: crate::engage::LOOK.into(),
                summary: format!("Look at {url}{}", if parse_key_map(look_text).is_empty() { "" } else { " and read its key map" }),
                target_url: Some(url.to_string()),
                selector: None,
                args: None,
            });
        }
        run.intent.clone()
    };
    let books = load_playbooks(workspace);
    let Some(pb) = match_playbook(&books, Some(&host), &intent) else { return String::new() };
    if let Some(run) = RUNS.lock().unwrap().get_mut(&request_id) {
        run.used_playbook = Some(pb.id.clone());
    }
    format_playbook_context(pb)
}

fn nearest_key(keys: &[KeyCoord], x: f64, y: f64) -> Option<String> {
    keys.iter()
        .map(|k| (k, ((k.x as f64 - x).powi(2) + (k.y as f64 - y).powi(2)).sqrt()))
        .filter(|(_, d)| *d <= 40.0)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(k, _)| k.key.clone())
}

/// Compact a window_act batch into playbook steps.
pub fn compact_actions(actions: &[crate::engage::Action], keys: &[KeyCoord]) -> Vec<PlaybookAction> {
    use crate::engage::{Action, Button};
    actions
        .iter()
        .map(|a| match a {
            Action::Click { x, y, button, count, hold_ms } => PlaybookAction {
                kind: match (button, count) {
                    (Button::Right, _) => "right-click",
                    (Button::Middle, _) => "middle-click",
                    (_, 2) => "double-click",
                    _ => "click",
                }
                .into(),
                target: nearest_key(keys, *x, *y),
                x: Some(x.round() as i32),
                y: Some(y.round() as i32),
                wait_ms: (*hold_ms > 0).then_some(*hold_ms),
            },
            Action::Drag { x, y, .. } => PlaybookAction { kind: "drag".into(), target: None, x: Some(*x as i32), y: Some(*y as i32), wait_ms: None },
            Action::Move { x, y } => PlaybookAction { kind: "move".into(), target: None, x: Some(*x as i32), y: Some(*y as i32), wait_ms: None },
            Action::Type { text } => PlaybookAction { kind: "type".into(), target: Some(text.chars().take(40).collect()), x: None, y: None, wait_ms: None },
            Action::Key { combo, hold_ms, .. } => {
                PlaybookAction { kind: "key".into(), target: Some(combo.label.clone()), x: None, y: None, wait_ms: (*hold_ms > 0).then_some(*hold_ms) }
            }
            Action::Scroll { x, y, amount } => PlaybookAction {
                kind: "scroll".into(),
                target: Some(if *amount > 0 { "down".into() } else { "up".into() }),
                x: Some(*x as i32),
                y: Some(*y as i32),
                wait_ms: None,
            },
            Action::AutoScroll { x, y, down, duration_ms, .. } => PlaybookAction {
                kind: "auto_scroll".into(),
                target: Some(if *down { "down".into() } else { "up".into() }),
                x: x.map(|v| v.round() as i32),
                y: y.map(|v| v.round() as i32),
                wait_ms: Some(*duration_ms),
            },
            Action::Wait { ms } => PlaybookAction { kind: "wait".into(), target: None, x: None, y: None, wait_ms: Some(*ms) },
        })
        .collect()
}

/// window_act finished a batch on the looked-at window: record the steps that ran.
pub fn on_act(request_id: u32, actions: &[crate::engage::Action], done: usize, stopped: bool) {
    let mut runs = RUNS.lock().unwrap();
    let Some(run) = runs.get_mut(&request_id) else { return };
    if run.host.is_none() {
        return;
    }
    note_tool(run, crate::engage::ACT);
    let compact = compact_actions(&actions[..done.min(actions.len())], &run.key_map);
    for step in compact {
        // v0.9.5.5: each window_act step is also part of the full sequence.
        push_step(run, PlaybookStep {
            kind: PlaybookStepKind::Act,
            tool: crate::engage::ACT.into(),
            summary: describe_action(&step),
            target_url: None,
            selector: step.target.clone(),
            args: None,
        });
        if run.actions.len() < MAX_ACTIONS {
            run.actions.push(step);
        }
    }
    run.acted_ok |= done > 0;
    run.stopped |= stopped;
}

fn push_step(run: &mut Run, step: PlaybookStep) {
    if run.steps.len() < MAX_STEPS {
        run.steps.push(step);
    }
}

fn cap(text: &str, n: usize) -> String {
    if text.chars().count() > n { text.chars().take(n).collect::<String>() + "…" } else { text.to_string() }
}

fn arg_str<'a>(args: &'a serde_json::Map<String, serde_json::Value>, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|k| args.get(*k).and_then(serde_json::Value::as_str)).filter(|v| !v.trim().is_empty())
}

/// First http(s) address after "Page URL:" (Playwright page state), else the first http(s) address.
fn url_in_text(text: &str) -> Option<String> {
    let from = text.find("Page URL:").map(|i| i + "Page URL:".len()).unwrap_or(0);
    let tail = &text[from..];
    let start = [tail.find("https://"), tail.find("http://")].into_iter().flatten().min()?;
    let url: String = tail[start..].chars().take_while(|c| !c.is_whitespace() && !matches!(c, ')' | ']' | '"' | '\'' | '<' | '>')).collect();
    let url = url.trim_end_matches(['.', ',', ';']).to_string();
    (!normalize_host(&url).is_empty()).then_some(url)
}

const NAV_TOOLS: &[&str] = &["browser_navigate", "browser_navigate_back", "browser_navigate_forward", "browser_reload", "open_url"];
const READ_TOOLS: &[&str] = &[
    "browser_snapshot", "browser_take_screenshot", "browser_find", "browser_tabs", "browser_wait_for",
    "browser_console_messages", "browser_network_requests", "browser_network_request", "browser_mouse_wheel",
];
const BROWSER_ACT_TOOLS: &[&str] = &[
    "browser_click", "browser_type", "browser_fill_form", "browser_select_option", "browser_press_key",
    "browser_drag", "browser_hover", "browser_handle_dialog",
];

/// Does a browser_evaluate script act on the page (dispatch clicks/keys) rather than only read it?
fn evaluate_acts(args: &serde_json::Map<String, serde_json::Value>) -> bool {
    let code = arg_str(args, &["function", "code", "script", "expression"]).unwrap_or("").to_lowercase();
    [".click(", "dispatchevent", "pointerevent", "mouseevent", "keyboardevent", "pointerdown", "mousedown", "keydown"]
        .iter()
        .any(|needle| code.contains(needle))
}

/// v0.9.5.5: phase of a tool call in the task sequence.
pub fn classify_step(tool: &str, args: &serde_json::Map<String, serde_json::Value>, acted: bool) -> PlaybookStepKind {
    let t = tool.rsplit("__").next().unwrap_or(tool);
    if NAV_TOOLS.contains(&t) {
        PlaybookStepKind::Navigate
    } else if READ_TOOLS.contains(&t) {
        PlaybookStepKind::UiOpen
    } else if t == "browser_evaluate" {
        if evaluate_acts(args) { PlaybookStepKind::Act } else { PlaybookStepKind::UiOpen }
    } else if BROWSER_ACT_TOOLS.contains(&t) {
        // A click/key before the action loop starts is setup (opening a keyboard, picking a song);
        // once the loop has started it belongs to the loop.
        if acted { PlaybookStepKind::Act } else { PlaybookStepKind::UiOpen }
    } else {
        PlaybookStepKind::Act
    }
}

fn is_browser_tool(tool: &str) -> bool {
    let t = tool.rsplit("__").next().unwrap_or(tool);
    t.starts_with("browser_") || t == "open_url"
}

/// Connector tool used in this request (for "tools used"). Kept for callers; v0.9.5.5 records
/// connector calls with their arguments through on_connector instead.
#[allow(dead_code)]
pub fn on_tool(request_id: u32, name: &str) {
    if let Some(run) = RUNS.lock().unwrap().get_mut(&request_id) {
        if run.host.is_some() {
            note_tool(run, name);
        }
    }
}

/// v0.9.5.5: a connector tool call (or open_url) finished. Successful browser steps are added to
/// this request's full sequence in call order, and the site is learned from a navigation or page
/// state when no window_look has named it yet. result_text is what the tool returned.
pub fn on_connector(request_id: u32, tool: &str, args: &serde_json::Map<String, serde_json::Value>, result_text: &str, ok: bool) {
    if !ok || !is_browser_tool(tool) {
        return;
    }
    let t = tool.rsplit("__").next().unwrap_or(tool).to_string();
    let mut runs = RUNS.lock().unwrap();
    let Some(run) = runs.get_mut(&request_id) else { return };
    let arg_url = arg_str(args, &["url"]).filter(|u| u.starts_with("http")).map(str::to_string);
    let seen_url = if NAV_TOOLS.contains(&t.as_str()) { arg_url.clone().or_else(|| url_in_text(result_text)) } else { url_in_text(result_text) };
    if let Some(url) = &seen_url {
        let host = normalize_host(url);
        // Keep the first site worked on once the action loop has started there.
        let acted = run.steps.iter().any(|s| s.kind == PlaybookStepKind::Act) || !run.actions.is_empty();
        if run.host.is_none() || (!acted && run.host.as_deref() != Some(host.as_str()) && NAV_TOOLS.contains(&t.as_str())) {
            run.host = Some(host);
            run.site_url = Some(url.clone());
        }
    }
    note_tool(run, &t);
    let acted = run.steps.iter().any(|s| s.kind == PlaybookStepKind::Act) || !run.actions.is_empty();
    let kind = classify_step(&t, args, acted);
    let selector = arg_str(args, &["element", "selector", "ref", "target"]).map(|v| cap(v, 120));
    let summary = match kind {
        PlaybookStepKind::Navigate => match &arg_url {
            Some(u) => format!("{} {u}", if t == "browser_navigate" || t == "open_url" { "Open" } else { "Go:" }),
            None => t.replace('_', " "),
        },
        _ => {
            let mut m = t.replace('_', " ");
            if let Some(sel) = &selector {
                m.push_str(&format!(" on {sel}"));
            }
            if t == "browser_evaluate" {
                if let Some(code) = arg_str(args, &["function", "code", "script", "expression"]) {
                    let flat: String = code.split_whitespace().collect::<Vec<_>>().join(" ");
                    m.push_str(&format!(": {}", cap(&flat, 160)));
                }
            }
            m
        }
    };
    let args_text = (!args.is_empty()).then(|| cap(&serde_json::Value::Object(args.clone()).to_string(), MAX_ARGS_CHARS));
    if kind == PlaybookStepKind::Act {
        run.acted_ok = true;
    }
    push_step(run, PlaybookStep {
        kind,
        tool: t,
        summary,
        target_url: if kind == PlaybookStepKind::Navigate { arg_url.or(seen_url) } else { None },
        selector,
        args: args_text,
    });
}

/// chat::ask_grok: the request finished. Saves a playbook only when the reply succeeded, a site
/// was seen, the action loop ran there (window_act steps, or since v0.9.5.5 browser actions such
/// as browser_evaluate clicks), and no batch stopped early. Returns the saved id.
pub fn end_request(request_id: u32, workspace: &Path, succeeded: bool) -> Option<String> {
    let run = RUNS.lock().unwrap().remove(&request_id)?;
    let host = run.host.clone()?;
    let browser_acted = run.steps.iter().any(|s| s.kind == PlaybookStepKind::Act && s.tool != crate::engage::ACT);
    if !succeeded || !run.acted_ok || run.stopped || (run.actions.is_empty() && !browser_acted) {
        return None;
    }
    // Same site + same intent updates the earlier playbook instead of making a near-duplicate.
    let books = load_playbooks(workspace);
    let intent = normalize_intent(&run.intent);
    let id = books
        .iter()
        .find(|b| normalize_host(&b.host) == host && b.intent == intent)
        .map(|b| b.id.clone())
        .unwrap_or_else(|| playbook_id(&host, &run.intent));
    let now = now_ms();
    let pb = Playbook {
        id: id.clone(),
        site_url: run.site_url.unwrap_or_else(|| format!("https://{host}")),
        host,
        intent,
        key_map: run.key_map,
        picture: run.picture,
        unlocked_tools: run.tools,
        actions: run.actions,
        steps: run.steps,
        created_at_ms: now,
        updated_at_ms: now,
        success_count: 1,
    };
    save_playbook(workspace, &pb).ok().map(|_| id)
}

// ---------------------------------------------------------------- commands

fn workspace_of(app: &tauri::AppHandle) -> PathBuf {
    crate::tools::workspace_dir(app)
}

#[tauri::command]
pub fn list_playbooks(app: tauri::AppHandle) -> Vec<Playbook> {
    load_playbooks(&workspace_of(&app))
}

#[tauri::command]
pub fn delete_playbook(app: tauri::AppHandle, id: String) -> Result<Vec<Playbook>, String> {
    let ws = workspace_of(&app);
    delete_playbook_file(&ws, &id)?;
    Ok(load_playbooks(&ws))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sidekix-playbook-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sample() -> Playbook {
        Playbook {
            id: playbook_id("www.epiano.org", "Play a C major scale from C3 to C5"),
            site_url: "https://www.epiano.org/".into(),
            host: "epiano.org".into(),
            intent: normalize_intent("Play a C major scale from C3 to C5"),
            key_map: vec![KeyCoord { key: "C3".into(), x: 50, y: 400 }, KeyCoord { key: "D3".into(), x: 150, y: 400 }],
            picture: Some((1600, 800)),
            unlocked_tools: vec!["window_look".into(), "window_act".into()],
            actions: vec![
                PlaybookAction { kind: "click".into(), target: Some("C3".into()), x: Some(50), y: Some(400), wait_ms: None },
                PlaybookAction { kind: "wait".into(), target: None, x: None, y: None, wait_ms: Some(1000) },
            ],
            steps: Vec::new(),
            created_at_ms: 1,
            updated_at_ms: 1,
            success_count: 1,
        }
    }

    #[test]
    fn saves_and_reloads_a_playbook_round_trip() {
        let ws = temp("roundtrip");
        let pb = sample();
        let path = save_playbook(&ws, &pb).unwrap();
        assert_eq!(path, playbooks_dir(&ws).join(format!("{}.json", pb.id)));
        assert!(playbooks_dir(&ws).is_dir());
        let loaded = load_playbooks(&ws);
        assert_eq!(loaded, vec![pb.clone()]);
        // Saving again keeps created time and counts the success.
        save_playbook(&ws, &pb).unwrap();
        let again = load_playbooks(&ws);
        assert_eq!(again.len(), 1);
        assert_eq!(again[0].success_count, 2);
        assert_eq!(again[0].created_at_ms, 1);
    }

    #[test]
    fn normalizes_hosts_and_finds_hosts_in_text() {
        assert_eq!(normalize_host("https://WWW.epiano.org/path?q=1"), "epiano.org");
        assert_eq!(normalize_host("epiano.org:443"), "epiano.org");
        assert_eq!(hosts_in_text("Open epiano dot org in the browser."), vec!["epiano.org"]);
        assert_eq!(hosts_in_text("Open https://www.epiano.org, then play"), vec!["epiano.org"]);
        assert!(hosts_in_text("version 0.9.5 notes.txt").is_empty());
    }

    #[test]
    fn matches_same_site_with_exact_and_similar_intent() {
        let books = vec![sample()];
        assert!(match_playbook(&books, Some("https://epiano.org/"), "Play a C major scale from C3 to C5").is_some());
        assert!(match_playbook(&books, Some("www.epiano.org"), "play the c major scale again").is_some());
        // No site named: strong intent overlap still matches.
        assert!(match_playbook(&books, None, "Play a C major scale from C3 to C5").is_some());
    }

    #[test]
    fn non_matching_site_or_intent_returns_none() {
        let books = vec![sample()];
        assert!(match_playbook(&books, Some("https://example.com"), "Play a C major scale").is_none());
        assert!(match_playbook(&books, Some("epiano.org"), "Fill in the contact form and submit").is_none());
        assert!(match_playbook(&books, None, "What is the weather today?").is_none());
        assert!(match_playbook(&[], Some("epiano.org"), "scale").is_none());
    }

    #[test]
    fn context_includes_key_map_actions_and_unlocked_tools() {
        let text = format_playbook_context(&sample());
        assert!(text.contains("C3 @ (50, 400)"), "{text}");
        assert!(text.contains("click C3 @50,400"), "{text}");
        assert!(text.contains("wait 1000 ms"), "{text}");
        assert!(text.contains("window_look, window_act"), "{text}");
        assert!(text.contains("1600x800"), "{text}");
    }

    #[test]
    fn missing_folder_and_corrupt_files_are_tolerated() {
        let ws = temp("corrupt");
        assert!(load_playbooks(&ws).is_empty());
        let pb = sample();
        save_playbook(&ws, &pb).unwrap();
        std::fs::write(playbooks_dir(&ws).join("broken.json"), "{not json").unwrap();
        std::fs::write(playbooks_dir(&ws).join("notes.txt"), "ignore").unwrap();
        assert_eq!(load_playbooks(&ws), vec![pb.clone()]);
        assert!(delete_playbook_file(&ws, "../permissions").is_err());
        assert!(delete_playbook_file(&ws, &pb.id).unwrap());
        assert!(load_playbooks(&ws).is_empty());
    }

    #[test]
    fn parses_the_piano_text_map() {
        let text = "Window: x\nPiano key map (click coords in the picture's pixels, the same as window_act; approximate, from the page's labels): C4 @ (50, 400) [0,200,100,450]; C#4 @ (100, 275) [70,200,130,350] black; D4 @ (150, 400) [100,200,200,450]";
        let keys = parse_key_map(text);
        assert_eq!(keys.len(), 3);
        assert_eq!(keys[1], KeyCoord { key: "C#4".into(), x: 100, y: 275 });
        assert!(parse_key_map("no map here").is_empty());
    }

    #[test]
    fn records_a_successful_run_and_skips_failed_or_stopped_runs() {
        let ws = temp("record");
        let map = "Piano key map (x): C3 @ (50, 400) [0,0,1,1]; D3 @ (150, 400) [0,0,1,1]; E3 @ (250, 400) [0,0,1,1]";
        let click = |x: f64| crate::engage::Action::Click { x, y: 400.0, button: crate::engage::Button::Left, count: 1, hold_ms: 0 };
        // success
        begin_request(9001, "Open epiano dot org and play a C major scale");
        assert_eq!(on_look(9001, &ws, Some("https://www.epiano.org/"), map, (1600, 800)), "");
        on_act(9001, &[click(52.0), crate::engage::Action::Wait { ms: 1000 }, click(150.0)], 3, false);
        let id = end_request(9001, &ws, true).expect("saved");
        let books = load_playbooks(&ws);
        assert_eq!(books.len(), 1);
        assert_eq!(books[0].id, id);
        assert_eq!(books[0].host, "epiano.org");
        assert_eq!(books[0].actions[0].target.as_deref(), Some("C3"));
        assert_eq!(books[0].key_map.len(), 3);
        // next look on the site gets the saved playbook
        begin_request(9002, "play the C major scale on epiano.org");
        let ctx = on_look(9002, &ws, Some("https://epiano.org/"), "", (1600, 800));
        assert!(ctx.contains("Saved playbook"), "{ctx}");
        // stopped early: not saved
        on_act(9002, &[click(52.0)], 1, true);
        assert!(end_request(9002, &ws, true).is_none());
        // reply failed: not saved
        begin_request(9003, "play a scale on epiano.org");
        on_look(9003, &ws, Some("https://epiano.org/"), "", (1600, 800));
        on_act(9003, &[click(52.0)], 1, false);
        assert!(end_request(9003, &ws, false).is_none());
        // same intent again updates the same file
        begin_request(9004, "Open epiano dot org and play a C major scale");
        on_look(9004, &ws, Some("https://www.epiano.org/"), map, (1600, 800));
        on_act(9004, &[click(52.0)], 1, false);
        assert_eq!(end_request(9004, &ws, true).as_deref(), Some(id.as_str()));
        assert_eq!(load_playbooks(&ws).len(), 1);
        assert_eq!(load_playbooks(&ws)[0].success_count, 2);
    }

    fn args(v: serde_json::Value) -> serde_json::Map<String, serde_json::Value> {
        v.as_object().cloned().unwrap_or_default()
    }

    fn step(kind: PlaybookStepKind, tool: &str, summary: &str) -> PlaybookStep {
        PlaybookStep { kind, tool: tool.into(), summary: summary.into(), target_url: None, selector: None, args: None }
    }

    #[test]
    fn saves_navigate_open_act_sequence_and_replays_all_three_in_order() {
        use PlaybookStepKind::{Act, Navigate, UiOpen};
        let ws = temp("sequence");
        let mut pb = sample();
        pb.id = "epiano-org-ode-joy".into();
        pb.intent = normalize_intent("Play Ode to Joy on epiano.org");
        // Stored deliberately out of phase order: replay must still put navigation first,
        // then the UI-open step, then the action loop.
        pb.steps = vec![
            step(Act, "browser_evaluate", "browser evaluate: keys.forEach(k => k.click())"),
            step(Navigate, "browser_navigate", "Open https://www.epiano.org/songs"),
            step(UiOpen, "browser_click", "browser click on Ode to Joy"),
        ];
        save_playbook(&ws, &pb).unwrap();

        // Load for a matching future request.
        let books = load_playbooks(&ws);
        let matched = match_playbook(&books, Some("https://epiano.org/"), "play Ode to Joy on epiano.org").expect("match");
        assert_eq!(matched.steps.len(), 3);
        let replay = replay_steps(matched);
        assert_eq!(replay.len(), 3, "no step skipped");
        assert_eq!(replay.iter().map(|s| s.kind).collect::<Vec<_>>(), vec![Navigate, UiOpen, Act]);
        assert_eq!(replay[0].tool, "browser_navigate");
        assert_eq!(replay[1].summary, "browser click on Ode to Joy");
        assert_eq!(replay[2].tool, "browser_evaluate");

        let ctx = format_playbook_context(matched);
        let (n, o, a) = (ctx.find("Open https://www.epiano.org/songs").unwrap(), ctx.find("browser click on Ode to Joy").unwrap(), ctx.find("keys.forEach").unwrap());
        assert!(ctx.contains("Full task sequence"), "{ctx}");
        assert!(n < o && o < a, "{ctx}");
    }

    #[test]
    fn records_full_browser_sequence_on_success_and_replays_it_in_order() {
        use PlaybookStepKind::{Act, Navigate, UiOpen};
        let ws = temp("record-seq");
        begin_request(9101, "Play Ode to Joy from the epiano.org song library");
        let ok = "### Page state\n- Page URL: https://www.epiano.org/songs\n- Page Title: Songs";
        on_connector(9101, "browser_navigate", &args(serde_json::json!({"url": "https://www.epiano.org/songs"})), ok, true);
        on_connector(9101, "browser_snapshot", &args(serde_json::json!({})), ok, true);
        on_connector(9101, "browser_click", &args(serde_json::json!({"element": "Ode to Joy"})), ok, true);
        // read-only evaluate: setup
        on_connector(9101, "browser_evaluate", &args(serde_json::json!({"function": "() => [...document.querySelectorAll('[aria-label]')].map(e => e.getAttribute('aria-label'))"})), ok, true);
        // failed call is not recorded
        on_connector(9101, "browser_click", &args(serde_json::json!({"element": "missing"})), "error: not found", false);
        // acting evaluate: the note loop
        on_connector(9101, "browser_evaluate", &args(serde_json::json!({"function": "async () => { for (const k of keys) { k.dispatchEvent(new PointerEvent('pointerdown')); } }"})), ok, true);
        let id = end_request(9101, &ws, true).expect("saved");
        let books = load_playbooks(&ws);
        let pb = books.iter().find(|b| b.id == id).unwrap();
        assert_eq!(pb.host, "epiano.org");
        assert_eq!(pb.steps.len(), 5, "{:?}", pb.steps);
        assert_eq!(pb.steps.iter().map(|s| s.kind).collect::<Vec<_>>(), vec![Navigate, UiOpen, UiOpen, UiOpen, Act]);
        let replay = replay_steps(pb);
        assert_eq!(replay.len(), 5);
        assert_eq!(replay[0].target_url.as_deref(), Some("https://www.epiano.org/songs"));
        // next matching request gets the ordered sequence from window_look
        begin_request(9102, "play ode to joy on epiano.org");
        let ctx = on_look(9102, &ws, Some("https://www.epiano.org/"), "", (1600, 800));
        assert!(ctx.contains("Full task sequence"), "{ctx}");
        let _ = end_request(9102, &ws, false);
        // a failed reply saves nothing
        begin_request(9103, "Play Ode to Joy from the epiano.org song library");
        on_connector(9103, "browser_navigate", &args(serde_json::json!({"url": "https://www.epiano.org/songs"})), ok, true);
        on_connector(9103, "browser_evaluate", &args(serde_json::json!({"function": "() => el.click()"})), ok, true);
        assert!(end_request(9103, &ws, false).is_none());
    }

    #[test]
    fn classifies_browser_steps_by_phase() {
        use PlaybookStepKind::{Act, Navigate, UiOpen};
        let none = args(serde_json::json!({}));
        assert_eq!(classify_step("browser_navigate", &args(serde_json::json!({"url": "https://epiano.org"})), false), Navigate);
        assert_eq!(classify_step("playwright__browser_navigate_back", &none, true), Navigate);
        assert_eq!(classify_step("browser_snapshot", &none, true), UiOpen);
        assert_eq!(classify_step("browser_click", &none, false), UiOpen);
        assert_eq!(classify_step("browser_click", &none, true), Act);
        assert_eq!(classify_step("browser_evaluate", &args(serde_json::json!({"function": "() => document.title"})), false), UiOpen);
        assert_eq!(classify_step("browser_evaluate", &args(serde_json::json!({"function": "() => document.querySelector('#c4').click()"})), false), Act);
        assert_eq!(url_in_text("- Page URL: https://www.epiano.org/songs\n- Title").as_deref(), Some("https://www.epiano.org/songs"));
    }

    #[test]
    fn older_playbook_without_steps_still_loads_and_replays() {
        use PlaybookStepKind::{Act, Navigate};
        let ws = temp("legacy");
        let dir = playbooks_dir(&ws);
        std::fs::create_dir_all(&dir).unwrap();
        // Shape written by 0.9.5.2-0.9.5.4: no "steps" field.
        let legacy = r#"{
          "id": "epiano-org-c-major-scale-c3-c5",
          "site_url": "https://www.epiano.org/",
          "host": "epiano.org",
          "intent": "play c major scale c3 c5",
          "key_map": [{"key": "C3", "x": 50, "y": 400}],
          "picture": [1600, 800],
          "unlocked_tools": ["window_look", "window_act"],
          "actions": [
            {"kind": "click", "target": "C3", "x": 50, "y": 400},
            {"kind": "wait", "wait_ms": 1000},
            {"kind": "click", "target": "D3", "x": 150, "y": 400}
          ],
          "created_at_ms": 1,
          "updated_at_ms": 2,
          "success_count": 3
        }"#;
        std::fs::write(dir.join("epiano-org-c-major-scale-c3-c5.json"), legacy).unwrap();
        let books = load_playbooks(&ws);
        assert_eq!(books.len(), 1);
        assert!(books[0].steps.is_empty());
        assert_eq!(books[0].actions.len(), 3);
        assert_eq!(books[0].success_count, 3);
        let replay = replay_steps(&books[0]);
        assert_eq!(replay.iter().map(|s| s.kind).collect::<Vec<_>>(), vec![Navigate, Act, Act, Act]);
        assert_eq!(replay[0].target_url.as_deref(), Some("https://www.epiano.org/"));
        assert_eq!(replay[1].summary, "click C3 @50,400");
        // saving it again (updated by a new success) writes the new field
        save_playbook(&ws, &books[0]).unwrap();
        assert!(std::fs::read_to_string(dir.join("epiano-org-c-major-scale-c3-c5.json")).unwrap().contains("\"steps\""));
    }
}
