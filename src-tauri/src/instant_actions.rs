//! Repeatable, SQLite-backed Instant Actions layer for Sidekix.
//!
//! Replaces one-off hardcoded fast paths with a data-driven table in `sidekix.db`:
//! triggers (exact or `{query}` wildcard), target type (`native_app`, `web_app`, `url`,
//! `applescript`, `browser_js`, `hotkey`, `command`), server-enforced permission tier
//! (`instant`, `ask_first`, `ai`), telemetry (hits + estimated ms saved), app discovery,
//! and one-click site recipe packs.

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, WebviewWindow};

pub const EVENT_CHANGED: &str = "instant-actions-changed";
pub const EST_LLM_ROUNDTRIP_MS: i64 = 2200;

pub const TIER_INSTANT: &str = "instant";
pub const TIER_ASK_FIRST: &str = "ask_first";
pub const TIER_AI: &str = "ai";

pub const TARGET_NATIVE_APP: &str = "native_app";
pub const TARGET_WEB_APP: &str = "web_app";
pub const TARGET_URL: &str = "url";
pub const TARGET_APPLESCRIPT: &str = "applescript";
pub const TARGET_BROWSER_JS: &str = "browser_js";
pub const TARGET_HOTKEY: &str = "hotkey";
pub const TARGET_COMMAND: &str = "command";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct InstantAction {
    pub id: String,
    pub title: String,
    pub triggers: Vec<String>,
    pub target_type: String,
    pub target_value: String,
    pub app_name: Option<String>,
    pub permission_tier: String,
    pub enabled: bool,
    pub source: String,
    pub hit_count: i64,
    pub last_used_ms: Option<i64>,
    pub est_ms_saved: i64,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstantActionInput {
    pub id: Option<String>,
    pub title: String,
    pub triggers: Vec<String>,
    pub target_type: String,
    pub target_value: String,
    pub app_name: Option<String>,
    pub permission_tier: Option<String>,
    pub enabled: Option<bool>,
    pub source: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstantActionStats {
    pub total_actions: i64,
    pub active_instant: i64,
    pub ask_first_count: i64,
    pub ai_count: i64,
    pub total_hits: i64,
    pub total_ms_saved: i64,
    pub llm_calls_skipped: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredApp {
    pub name: String,
    pub path: String,
    pub kind: String,
    pub already_added: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstantRecipe {
    pub id: String,
    pub pack: String,
    pub pack_title: String,
    pub title: String,
    pub description: String,
    pub triggers: Vec<String>,
    pub target_type: String,
    pub target_value: String,
    pub app_name: String,
    pub permission_tier: String,
    pub installed: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstantRunResult {
    pub matched: bool,
    pub executed: bool,
    pub needs_approval: bool,
    pub fallback_to_llm: bool,
    pub action_id: Option<String>,
    pub action_title: Option<String>,
    pub tier: Option<String>,
    pub reply: Option<String>,
    pub elapsed_ms: u64,
    pub est_ms_saved: i64,
    pub error: Option<String>,
    /// Number of chained steps executed (1 for a single action, 2+ for "X and Y").
    #[serde(default)]
    pub step_count: usize,
    /// Ids of every action executed (chain order).
    #[serde(default)]
    pub action_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromoteToolInput {
    pub tool_name: String,
    pub args: Option<serde_json::Value>,
    pub label: String,
    pub trigger: Option<String>,
    pub title: Option<String>,
    pub permission_tier: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolUseRecord {
    pub signature: String,
    pub tool_name: String,
    pub sample_label: String,
    pub count: i64,
    pub last_used_ms: i64,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn slugify(value: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in value.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    out.trim_matches('-').to_string()
}

/// Idempotent schema creation for `instant_actions`, `instant_actions_meta`, and `tool_usage_counts`.
pub fn ensure_tables(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS instant_actions (
            id TEXT PRIMARY KEY,
            title TEXT NOT NULL,
            triggers_json TEXT NOT NULL,
            target_type TEXT NOT NULL,
            target_value TEXT NOT NULL,
            app_name TEXT,
            permission_tier TEXT NOT NULL DEFAULT 'instant',
            enabled INTEGER NOT NULL DEFAULT 1,
            source TEXT NOT NULL DEFAULT 'user',
            hit_count INTEGER NOT NULL DEFAULT 0,
            last_used_ms INTEGER,
            est_ms_saved INTEGER NOT NULL DEFAULT 0,
            created_at_ms INTEGER NOT NULL,
            updated_at_ms INTEGER NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_instant_actions_enabled_tier
            ON instant_actions(enabled, permission_tier);

        CREATE TABLE IF NOT EXISTS instant_actions_meta (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS tool_usage_counts (
            signature TEXT PRIMARY KEY,
            tool_name TEXT NOT NULL,
            sample_label TEXT NOT NULL,
            sample_args_json TEXT NOT NULL DEFAULT '{}',
            count INTEGER NOT NULL DEFAULT 0,
            last_used_ms INTEGER NOT NULL
        );",
    )
    .map_err(|e| format!("Could not ensure instant_actions tables: {e}"))
}

const LEAD_INS: &[&str] = &[
    "hey sidekix",
    "hey grok",
    "ok sidekix",
    "okay sidekix",
    "ok grok",
    "okay grok",
    "sidekix",
    "grok",
    "please",
    "can you",
    "could you",
    "would you",
    "will you",
    "can u",
    "pls",
    "plz",
    "go ahead and",
];

/// Normalize a trigger phrase or user prompt for matching while preserving `{query}` placeholders.
pub fn normalize_trigger(raw: &str) -> String {
    let mut s = raw
        .trim()
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c.is_whitespace() || c == '{' || c == '}' {
                c
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");

    loop {
        let before = s.clone();
        for lead in LEAD_INS {
            if let Some(rest) = s.strip_prefix(lead) {
                if rest.is_empty() || rest.starts_with(' ') {
                    s = rest.trim().to_string();
                }
            }
        }
        if s == before {
            break;
        }
    }

    s.trim().to_string()
}

/// Drop optional English articles ("a", "an", "the", "my") so "open a new tab" matches the
/// stored trigger "open new tab". Applied to BOTH the prompt and fixed (non-{query}) triggers,
/// never to a captured {query}.
pub fn strip_optional_articles(norm: &str) -> String {
    norm.split_whitespace()
        .filter(|w| !matches!(*w, "a" | "an" | "the" | "my"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn find_exact<'a>(
    actions: &'a [InstantAction],
    key: &str,
    article_insensitive: bool,
) -> Option<&'a InstantAction> {
    if key.is_empty() {
        return None;
    }
    for action in actions {
        if !action.enabled || action.permission_tier == TIER_AI {
            continue;
        }
        for trigger in &action.triggers {
            if trigger.contains("{query}") {
                continue;
            }
            let nt = normalize_trigger(trigger);
            let hit = if article_insensitive {
                !nt.is_empty() && strip_optional_articles(&nt) == key
            } else {
                !nt.is_empty() && nt == key
            };
            if hit {
                return Some(action);
            }
        }
    }
    None
}

const ARTICLES: &[&str] = &["a", "an", "the", "my"];

fn find_query_template(actions: &[InstantAction], norm: &str) -> Option<(InstantAction, String)> {
    let mut best: Option<(usize, InstantAction, String)> = None;
    for action in actions {
        if !action.enabled || action.permission_tier == TIER_AI {
            continue;
        }
        for trigger in &action.triggers {
            if !trigger.contains("{query}") {
                continue;
            }
            let nt = normalize_trigger(trigger);
            let parts: Vec<&str> = nt.split("{query}").collect();
            if parts.len() != 2 {
                continue;
            }
            let prefix = parts[0].trim();
            let suffix = parts[1].trim();
            if prefix.is_empty() && suffix.is_empty() {
                continue;
            }
            let mut candidate = norm;
            if !prefix.is_empty() {
                let Some(rest) = candidate.strip_prefix(prefix) else {
                    continue;
                };
                if !rest.starts_with(' ') {
                    continue;
                }
                candidate = rest.trim();
            }
            if !suffix.is_empty() {
                let Some(rest) = candidate.strip_suffix(suffix) else {
                    continue;
                };
                if !rest.ends_with(' ') {
                    continue;
                }
                candidate = rest.trim();
            }
            let captured = candidate.trim();
            if captured.is_empty() || is_ambiguous_or_complex(captured) {
                continue;
            }
            let specificity = prefix.len() + suffix.len();
            if best.as_ref().map(|(s, _, _)| specificity > *s).unwrap_or(true) {
                best = Some((specificity, action.clone(), captured.to_string()));
            }
        }
    }
    best.map(|(_, action, q)| (action, q))
}

/// Multi-clause or reasoning phrases that must fall through to the LLM rather than firing a fast path.
const COMPLEX_PHRASES: &[&str] = &[
    " and then ",
    " then ",
    " because ",
    " summarize ",
    " summarise ",
    " write ",
    " draft ",
    " explain ",
    " compare ",
    " analyze ",
    " analyse ",
    " email ",
    " send ",
    " buy ",
    " purchase ",
    " delete ",
    " remove ",
    " uninstall ",
];

const COMPLEX_PREFIXES: &[&str] = &[
    "summarize ",
    "summarise ",
    "write ",
    "draft ",
    "explain ",
    "compare ",
    "analyze ",
    "analyse ",
    "email ",
    "send ",
    "buy ",
    "purchase ",
    "delete ",
    "remove ",
    "uninstall ",
    "how do i ",
    "why does ",
    "what is ",
    "what are ",
    "who is ",
];

pub fn is_ambiguous_or_complex(norm: &str) -> bool {
    if norm.is_empty() {
        return true;
    }
    let padded = format!(" {norm} ");
    for phrase in COMPLEX_PHRASES {
        if padded.contains(phrase) {
            return true;
        }
    }
    for prefix in COMPLEX_PREFIXES {
        if norm.starts_with(prefix) {
            return true;
        }
    }
    false
}

const RISKY_KEYWORDS: &[&str] = &[
    "delete",
    "remove",
    "trash",
    "rm ",
    "rm -",
    "send",
    "email",
    "mail ",
    "post ",
    "tweet",
    "reply",
    "dm ",
    "message ",
    "buy",
    "purchase",
    "checkout",
    "pay ",
    "payment",
    "transfer",
    "install",
    "uninstall",
    "sudo",
    "shutdown",
    "reboot",
    "kill ",
    "chmod",
    "chown",
    "write_file",
    "edit_file",
    "replace_file",
    "run_command",
    "shell",
    "bash",
];

/// Returns true if the target represents a risky action that MUST NOT auto-run as `instant`.
pub fn is_risky_target(
    target_type: &str,
    target_value: &str,
    title: &str,
    triggers: &[String],
) -> bool {
    let tt = target_type.trim().to_ascii_lowercase();
    if tt == TARGET_COMMAND {
        return true;
    }
    let tv_lower = target_value.to_ascii_lowercase();
    // Safe built-in media/scroll tokens and simple app/URL opens are never risky by themselves.
    if tv_lower.starts_with("__media__:") || tv_lower.starts_with("__scroll__:") {
        return false;
    }
    let mut haystack = String::new();
    haystack.push_str(&title.to_ascii_lowercase());
    haystack.push(' ');
    haystack.push_str(&tv_lower);
    for t in triggers {
        haystack.push(' ');
        haystack.push_str(&t.to_ascii_lowercase());
    }
    if tt == TARGET_NATIVE_APP || tt == TARGET_WEB_APP {
        // Launching a native or web app (even Mail or Messages) just focuses/opens the app.
        return false;
    }
    RISKY_KEYWORDS.iter().any(|kw| haystack.contains(kw))
}

pub fn normalize_target_type(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "native_app" | "app" => TARGET_NATIVE_APP.to_string(),
        "web_app" | "webapp" => TARGET_WEB_APP.to_string(),
        "url" | "link" => TARGET_URL.to_string(),
        "applescript" | "script" => TARGET_APPLESCRIPT.to_string(),
        "browser_js" | "js" => TARGET_BROWSER_JS.to_string(),
        "hotkey" | "shortcut" => TARGET_HOTKEY.to_string(),
        "command" | "cmd" | "shell" => TARGET_COMMAND.to_string(),
        _ => TARGET_URL.to_string(),
    }
}

pub fn enforce_tier(
    requested: &str,
    target_type: &str,
    target_value: &str,
    title: &str,
    triggers: &[String],
) -> String {
    let normalized = match requested.trim().to_ascii_lowercase().as_str() {
        "instant" => TIER_INSTANT,
        "ask_first" | "ask" | "ask first" => TIER_ASK_FIRST,
        "ai" | "llm" => TIER_AI,
        _ => TIER_INSTANT,
    };
    if normalized == TIER_INSTANT && is_risky_target(target_type, target_value, title, triggers) {
        TIER_ASK_FIRST.to_string()
    } else {
        normalized.to_string()
    }
}

/// Match user text against enabled actions (ignoring `ai` tier).
/// Exact trigger matches take priority over parameterized `{query}` matches.
pub fn match_action(
    actions: &[InstantAction],
    raw_input: &str,
) -> Option<(InstantAction, Option<String>)> {
    let norm = normalize_trigger(raw_input);
    if norm.is_empty() {
        return None;
    }

    // Pass 1: exact normalized trigger match.
    if let Some(action) = find_exact(actions, &norm, false) {
        return Some((action.clone(), None));
    }

    // Pass 1b: article-insensitive exact match ("open a new tab" -> "open new tab"),
    // ranked after true exact matches.
    let stripped = strip_optional_articles(&norm);
    if stripped != norm {
        if let Some(action) = find_exact(actions, &stripped, true) {
            return Some((action.clone(), None));
        }
    }

    // Guard before parameterized matching: reject long or ambiguous/multi-clause prompts.
    if norm.len() > 80 || is_ambiguous_or_complex(&norm) {
        return None;
    }

    // Pass 2: parameterized {query} template match. The captured query stays exact.
    if let Some((action, q)) = find_query_template(actions, &norm) {
        return Some((action, Some(q)));
    }

    // Pass 2b: article-insensitive template prefix; the query is re-captured from the
    // ORIGINAL prompt so articles inside it survive ("search the google for a cat" -> "a cat").
    let words: Vec<&str> = norm.split_whitespace().collect();
    let mut best: Option<(usize, InstantAction, String)> = None;
    for action in actions {
        if !action.enabled || action.permission_tier == TIER_AI {
            continue;
        }
        for trigger in &action.triggers {
            if !trigger.contains("{query}") {
                continue;
            }
            let nt = normalize_trigger(trigger);
            let parts: Vec<&str> = nt.split("{query}").collect();
            if parts.len() != 2 {
                continue;
            }
            let pre: Vec<&str> = parts[0].split_whitespace().filter(|w| !ARTICLES.contains(w)).collect();
            let suf: Vec<&str> = parts[1].split_whitespace().filter(|w| !ARTICLES.contains(w)).collect();
            if pre.is_empty() && suf.is_empty() {
                continue;
            }
            let mut i = 0usize;
            let mut ok = true;
            for pw in &pre {
                while i < words.len() && ARTICLES.contains(&words[i]) {
                    i += 1;
                }
                if i < words.len() && words[i] == *pw {
                    i += 1;
                } else {
                    ok = false;
                    break;
                }
            }
            if !ok {
                continue;
            }
            let mut j = words.len();
            for sw in suf.iter().rev() {
                while j > i && ARTICLES.contains(&words[j - 1]) {
                    j -= 1;
                }
                if j > i && words[j - 1] == *sw {
                    j -= 1;
                } else {
                    ok = false;
                    break;
                }
            }
            if !ok || j <= i {
                continue;
            }
            let captured = words[i..j].join(" ");
            if captured.is_empty() || is_ambiguous_or_complex(&captured) {
                continue;
            }
            let specificity = pre.iter().map(|w| w.len()).sum::<usize>() + suf.iter().map(|w| w.len()).sum::<usize>();
            if best.as_ref().map(|(s, _, _)| specificity > *s).unwrap_or(true) {
                best = Some((specificity, action.clone(), captured));
            }
        }
    }
    best.map(|(_, action, q)| (action, Some(q)))
}

// ---------------------------------------------------------------------------
// Safe multi-step chaining ("open google and open a new tab")
// ---------------------------------------------------------------------------

pub const MAX_CHAIN_STEPS: usize = 4;

const CHAIN_BLOCK_WORDS: &[&str] = &[
    "write", "summarize", "summarise", "draft", "explain", "email", "send", "delete", "remove",
    "buy", "pay", "install", "because", "compare", "analyze", "analyse", "purchase", "uninstall",
];

/// Split a prompt into candidate chain clauses on safe conjunctions. None when there is no
/// conjunction at all.
pub fn split_chain_clauses(raw: &str) -> Option<Vec<String>> {
    let lower = raw.trim().to_lowercase();
    if lower.is_empty() {
        return None;
    }
    let mut text = lower.replace(',', " , ");
    for sep in [" and then ", " then ", " and "] {
        text = text.replace(sep, " | ");
    }
    text = text.replace(" , ", " | ");
    if !text.contains('|') {
        return None;
    }
    Some(
        text.split('|')
            .map(|c| c.trim().to_string())
            .filter(|c| !c.is_empty())
            .collect(),
    )
}

fn chain_clause_blocked(clause_norm: &str) -> bool {
    let padded = format!(" {clause_norm} ");
    CHAIN_BLOCK_WORDS
        .iter()
        .any(|w| padded.contains(&format!(" {w} ")))
}

/// Match a prompt as a chain of enabled instant actions. Only exact / article-insensitive exact
/// trigger matches count for a clause. Every clause must match; otherwise None (LLM handles it).
pub fn match_chain(actions: &[InstantAction], raw_input: &str) -> Option<Vec<InstantAction>> {
    let clauses = split_chain_clauses(raw_input)?;
    if clauses.len() < 2 || clauses.len() > MAX_CHAIN_STEPS {
        return None;
    }
    let whole = normalize_trigger(raw_input);
    if chain_clause_blocked(&whole) {
        return None;
    }
    let mut out = Vec::new();
    for clause in &clauses {
        let norm = normalize_trigger(clause);
        if norm.is_empty() || chain_clause_blocked(&norm) || is_ambiguous_or_complex(&norm) {
            return None;
        }
        let stripped = strip_optional_articles(&norm);
        let found = find_exact(actions, &norm, false)
            .or_else(|| find_exact(actions, &stripped, true))?;
        if found.permission_tier != TIER_INSTANT {
            return None;
        }
        if stripped.is_empty() {
            return None;
        }
        out.push(found.clone());
    }
    Some(out)
}

fn default_seed_actions() -> Vec<InstantActionInput> {
    vec![
        InstantActionInput {
            id: Some("seed-open-google".into()),
            title: "Open Google".into(),
            triggers: vec!["open google".into(), "go to google".into()],
            target_type: TARGET_URL.into(),
            target_value: "https://www.google.com".into(),
            app_name: Some("Google Chrome".into()),
            permission_tier: Some(TIER_INSTANT.into()),
            enabled: Some(true),
            source: Some("seed".into()),
        },
        InstantActionInput {
            id: Some("seed-open-chrome".into()),
            title: "Open Google Chrome".into(),
            triggers: vec![
                "open chrome".into(),
                "open google chrome".into(),
                "launch chrome".into(),
            ],
            target_type: TARGET_NATIVE_APP.into(),
            target_value: "Google Chrome".into(),
            app_name: Some("Google Chrome".into()),
            permission_tier: Some(TIER_INSTANT.into()),
            enabled: Some(true),
            source: Some("seed".into()),
        },
        InstantActionInput {
            id: Some("seed-open-yt-music".into()),
            title: "Open YouTube Music".into(),
            triggers: vec![
                "open youtube music".into(),
                "open yt music".into(),
                "launch youtube music".into(),
            ],
            target_type: TARGET_WEB_APP.into(),
            target_value: "YT Music|YouTube Music|https://music.youtube.com".into(),
            app_name: Some("YouTube Music".into()),
            permission_tier: Some(TIER_INSTANT.into()),
            enabled: Some(true),
            source: Some("seed".into()),
        },
        InstantActionInput {
            id: Some("seed-open-x".into()),
            title: "Open X".into(),
            triggers: vec!["open x".into(), "open twitter".into(), "go to x".into()],
            target_type: TARGET_WEB_APP.into(),
            target_value: "X|https://x.com".into(),
            app_name: Some("X".into()),
            permission_tier: Some(TIER_INSTANT.into()),
            enabled: Some(true),
            source: Some("seed".into()),
        },
        InstantActionInput {
            id: Some("seed-media-play".into()),
            title: "Play Music".into(),
            triggers: vec!["play music".into(), "resume music".into()],
            target_type: TARGET_APPLESCRIPT.into(),
            target_value: "__media__:toggle".into(),
            app_name: Some("YouTube Music".into()),
            permission_tier: Some(TIER_INSTANT.into()),
            enabled: Some(true),
            source: Some("seed".into()),
        },
        InstantActionInput {
            id: Some("seed-media-pause".into()),
            title: "Pause Music".into(),
            triggers: vec!["pause music".into(), "stop music".into()],
            target_type: TARGET_APPLESCRIPT.into(),
            target_value: "__media__:toggle".into(),
            app_name: Some("YouTube Music".into()),
            permission_tier: Some(TIER_INSTANT.into()),
            enabled: Some(true),
            source: Some("seed".into()),
        },
        InstantActionInput {
            id: Some("seed-media-next".into()),
            title: "Next Track".into(),
            triggers: vec![
                "next track".into(),
                "next song".into(),
                "skip track".into(),
                "skip song".into(),
            ],
            target_type: TARGET_APPLESCRIPT.into(),
            target_value: "__media__:next".into(),
            app_name: Some("YouTube Music".into()),
            permission_tier: Some(TIER_INSTANT.into()),
            enabled: Some(true),
            source: Some("seed".into()),
        },
        InstantActionInput {
            id: Some("seed-media-prev".into()),
            title: "Previous Track".into(),
            triggers: vec![
                "previous track".into(),
                "previous song".into(),
                "prev track".into(),
                "last song".into(),
            ],
            target_type: TARGET_APPLESCRIPT.into(),
            target_value: "__media__:prev".into(),
            app_name: Some("YouTube Music".into()),
            permission_tier: Some(TIER_INSTANT.into()),
            enabled: Some(true),
            source: Some("seed".into()),
        },
        InstantActionInput {
            id: Some("seed-scroll-down".into()),
            title: "Scroll Down".into(),
            triggers: vec![
                "scroll down".into(),
                "scroll this page".into(),
                "scroll the page".into(),
            ],
            target_type: TARGET_APPLESCRIPT.into(),
            target_value: "__scroll__:down".into(),
            app_name: Some("macOS".into()),
            permission_tier: Some(TIER_INSTANT.into()),
            enabled: Some(true),
            source: Some("seed".into()),
        },
        InstantActionInput {
            id: Some("seed-scroll-up".into()),
            title: "Scroll Up".into(),
            triggers: vec![
                "scroll up".into(),
                "scroll this page up".into(),
                "scroll the page up".into(),
            ],
            target_type: TARGET_APPLESCRIPT.into(),
            target_value: "__scroll__:up".into(),
            app_name: Some("macOS".into()),
            permission_tier: Some(TIER_INSTANT.into()),
            enabled: Some(true),
            source: Some("seed".into()),
        },
    ]
}

/// Idempotently seed core proven Instant Actions once per database.
pub fn seed_defaults_conn(conn: &Connection) -> Result<usize, String> {
    ensure_tables(conn)?;
    let seeded: Option<String> = conn
        .query_row(
            "SELECT value FROM instant_actions_meta WHERE key = 'seeded_v1'",
            [],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| format!("Could not read instant_actions_meta: {e}"))?;
    if seeded.is_some() {
        return Ok(0);
    }

    let mut inserted = 0usize;
    for seed in default_seed_actions() {
        let id = seed.id.clone().unwrap_or_default();
        let exists: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM instant_actions WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .unwrap_or(0);
        if exists == 0 {
            let _ = upsert_action_conn(conn, seed)?;
            inserted += 1;
        }
    }
    conn.execute(
        "INSERT OR REPLACE INTO instant_actions_meta(key, value) VALUES ('seeded_v1', ?1)",
        params![now_ms().to_string()],
    )
    .map_err(|e| format!("Could not write seeded_v1 marker: {e}"))?;
    Ok(inserted)
}

pub fn seed_defaults_if_needed() {
    let _ = crate::db::with_conn(|conn| seed_defaults_conn(conn));
}

fn row_to_action(row: &rusqlite::Row<'_>) -> rusqlite::Result<InstantAction> {
    let triggers_raw: String = row.get(2)?;
    let triggers: Vec<String> = serde_json::from_str(&triggers_raw).unwrap_or_default();
    let enabled_i: i64 = row.get(7)?;
    Ok(InstantAction {
        id: row.get(0)?,
        title: row.get(1)?,
        triggers,
        target_type: row.get(3)?,
        target_value: row.get(4)?,
        app_name: row.get(5)?,
        permission_tier: row.get(6)?,
        enabled: enabled_i != 0,
        source: row.get(8)?,
        hit_count: row.get(9)?,
        last_used_ms: row.get(10)?,
        est_ms_saved: row.get(11)?,
        created_at_ms: row.get(12)?,
        updated_at_ms: row.get(13)?,
    })
}

pub fn list_actions_conn(conn: &Connection) -> Result<Vec<InstantAction>, String> {
    ensure_tables(conn)?;
    let mut stmt = conn
        .prepare(
            "SELECT id, title, triggers_json, target_type, target_value, app_name,
                    permission_tier, enabled, source, hit_count, last_used_ms,
                    est_ms_saved, created_at_ms, updated_at_ms
             FROM instant_actions
             ORDER BY hit_count DESC, updated_at_ms DESC, title ASC",
        )
        .map_err(|e| format!("Could not query instant_actions: {e}"))?;
    let rows = stmt
        .query_map([], row_to_action)
        .map_err(|e| format!("Could not map instant_actions: {e}"))?;
    let mut out = Vec::new();
    for row in rows {
        if let Ok(item) = row {
            out.push(item);
        }
    }
    Ok(out)
}

pub fn get_action_conn(conn: &Connection, id: &str) -> Result<Option<InstantAction>, String> {
    ensure_tables(conn)?;
    conn.query_row(
        "SELECT id, title, triggers_json, target_type, target_value, app_name,
                permission_tier, enabled, source, hit_count, last_used_ms,
                est_ms_saved, created_at_ms, updated_at_ms
         FROM instant_actions
         WHERE id = ?1",
        params![id],
        row_to_action,
    )
    .optional()
    .map_err(|e| format!("Could not read instant action {id}: {e}"))
}

pub fn upsert_action_conn(
    conn: &Connection,
    input: InstantActionInput,
) -> Result<InstantAction, String> {
    ensure_tables(conn)?;
    let title = input.title.trim().to_string();
    if title.is_empty() {
        return Err("Action title cannot be empty.".into());
    }
    let mut triggers: Vec<String> = Vec::new();
    let mut seen = HashSet::new();
    for raw in input.triggers {
        let norm = normalize_trigger(&raw);
        if !norm.is_empty() && seen.insert(norm.clone()) {
            triggers.push(norm);
        }
    }
    if triggers.is_empty() {
        return Err("Add at least one trigger phrase.".into());
    }

    let target_type = normalize_target_type(&input.target_type);
    let target_value = input.target_value.trim().to_string();
    if target_value.is_empty() {
        return Err("Target value cannot be empty.".into());
    }

    let requested_tier = input.permission_tier.as_deref().unwrap_or(TIER_INSTANT);
    let permission_tier = enforce_tier(requested_tier, &target_type, &target_value, &title, &triggers);
    let enabled = input.enabled.unwrap_or(true);
    let source = input
        .source
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("user")
        .to_string();
    let app_name = input
        .app_name
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let ts = now_ms();
    let id = input
        .id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            let base = slugify(&title);
            let prefix = if base.is_empty() { "action" } else { base.as_str() };
            format!("ia-{prefix}-{ts}")
        });

    let triggers_json = serde_json::to_string(&triggers)
        .map_err(|e| format!("Could not serialize triggers: {e}"))?;

    let existing = get_action_conn(conn, &id)?;
    let (hit_count, last_used_ms, est_ms_saved, created_at_ms) = if let Some(ex) = existing {
        (ex.hit_count, ex.last_used_ms, ex.est_ms_saved, ex.created_at_ms)
    } else {
        (0, None, 0, ts)
    };

    conn.execute(
        "INSERT INTO instant_actions(
            id, title, triggers_json, target_type, target_value, app_name,
            permission_tier, enabled, source, hit_count, last_used_ms,
            est_ms_saved, created_at_ms, updated_at_ms
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
         ON CONFLICT(id) DO UPDATE SET
            title = excluded.title,
            triggers_json = excluded.triggers_json,
            target_type = excluded.target_type,
            target_value = excluded.target_value,
            app_name = excluded.app_name,
            permission_tier = excluded.permission_tier,
            enabled = excluded.enabled,
            updated_at_ms = excluded.updated_at_ms",
        params![
            id,
            title,
            triggers_json,
            target_type,
            target_value,
            app_name,
            permission_tier,
            if enabled { 1i64 } else { 0i64 },
            source,
            hit_count,
            last_used_ms,
            est_ms_saved,
            created_at_ms,
            ts,
        ],
    )
    .map_err(|e| format!("Could not save instant action: {e}"))?;

    get_action_conn(conn, &id)?
        .ok_or_else(|| "Saved instant action could not be reloaded.".to_string())
}

pub fn delete_action_conn(conn: &Connection, id: &str) -> Result<bool, String> {
    ensure_tables(conn)?;
    let n = conn
        .execute("DELETE FROM instant_actions WHERE id = ?1", params![id])
        .map_err(|e| format!("Could not delete instant action: {e}"))?;
    Ok(n > 0)
}

pub fn set_enabled_conn(
    conn: &Connection,
    id: &str,
    enabled: bool,
) -> Result<InstantAction, String> {
    ensure_tables(conn)?;
    conn.execute(
        "UPDATE instant_actions SET enabled = ?1, updated_at_ms = ?2 WHERE id = ?3",
        params![if enabled { 1i64 } else { 0i64 }, now_ms(), id],
    )
    .map_err(|e| format!("Could not update enabled state: {e}"))?;
    get_action_conn(conn, id)?.ok_or_else(|| format!("Instant action '{id}' not found."))
}

pub fn set_tier_conn(conn: &Connection, id: &str, tier: &str) -> Result<InstantAction, String> {
    ensure_tables(conn)?;
    let current =
        get_action_conn(conn, id)?.ok_or_else(|| format!("Instant action '{id}' not found."))?;
    let enforced = enforce_tier(
        tier,
        &current.target_type,
        &current.target_value,
        &current.title,
        &current.triggers,
    );
    conn.execute(
        "UPDATE instant_actions SET permission_tier = ?1, updated_at_ms = ?2 WHERE id = ?3",
        params![enforced, now_ms(), id],
    )
    .map_err(|e| format!("Could not update permission tier: {e}"))?;
    get_action_conn(conn, id)?.ok_or_else(|| format!("Instant action '{id}' not found."))
}

pub fn record_hit_conn(conn: &Connection, id: &str, elapsed_ms: u64) -> Result<i64, String> {
    ensure_tables(conn)?;
    let saved = (EST_LLM_ROUNDTRIP_MS - elapsed_ms as i64).max(0);
    conn.execute(
        "UPDATE instant_actions
         SET hit_count = hit_count + 1,
             last_used_ms = ?1,
             est_ms_saved = est_ms_saved + ?2
         WHERE id = ?3",
        params![now_ms(), saved, id],
    )
    .map_err(|e| format!("Could not record instant action hit: {e}"))?;
    Ok(saved)
}

pub fn stats_conn(conn: &Connection) -> Result<InstantActionStats, String> {
    ensure_tables(conn)?;
    let actions = list_actions_conn(conn)?;
    let mut stats = InstantActionStats::default();
    stats.total_actions = actions.len() as i64;
    for a in actions {
        if a.enabled && a.permission_tier == TIER_INSTANT {
            stats.active_instant += 1;
        }
        if a.permission_tier == TIER_ASK_FIRST {
            stats.ask_first_count += 1;
        }
        if a.permission_tier == TIER_AI {
            stats.ai_count += 1;
        }
        stats.total_hits += a.hit_count;
        stats.total_ms_saved += a.est_ms_saved;
    }
    stats.llm_calls_skipped = stats.total_hits;
    Ok(stats)
}

pub fn tool_signature(tool_name: &str, label: &str) -> String {
    let t = normalize_trigger(tool_name);
    let l = normalize_trigger(label);
    if t.is_empty() {
        l
    } else if l.is_empty() || l == t {
        t
    } else {
        format!("{t}:{l}")
    }
}

pub fn record_tool_use_conn(
    conn: &Connection,
    tool_name: &str,
    label: &str,
    args_json: &str,
) -> Result<ToolUseRecord, String> {
    ensure_tables(conn)?;
    let sig = tool_signature(tool_name, label);
    if sig.is_empty() {
        return Err("Empty tool signature.".into());
    }
    let ts = now_ms();
    conn.execute(
        "INSERT INTO tool_usage_counts(signature, tool_name, sample_label, sample_args_json, count, last_used_ms)
         VALUES (?1, ?2, ?3, ?4, 1, ?5)
         ON CONFLICT(signature) DO UPDATE SET
            sample_label = excluded.sample_label,
            sample_args_json = excluded.sample_args_json,
            count = tool_usage_counts.count + 1,
            last_used_ms = excluded.last_used_ms",
        params![sig, tool_name.trim(), label.trim(), args_json, ts],
    )
    .map_err(|e| format!("Could not record tool use: {e}"))?;

    conn.query_row(
        "SELECT signature, tool_name, sample_label, count, last_used_ms
         FROM tool_usage_counts WHERE signature = ?1",
        params![sig],
        |row| {
            Ok(ToolUseRecord {
                signature: row.get(0)?,
                tool_name: row.get(1)?,
                sample_label: row.get(2)?,
                count: row.get(3)?,
                last_used_ms: row.get(4)?,
            })
        },
    )
    .map_err(|e| format!("Could not read tool use record: {e}"))
}

pub fn list_tool_counts_conn(conn: &Connection) -> Result<Vec<ToolUseRecord>, String> {
    ensure_tables(conn)?;
    let mut stmt = conn
        .prepare(
            "SELECT signature, tool_name, sample_label, count, last_used_ms
             FROM tool_usage_counts
             ORDER BY count DESC, last_used_ms DESC
             LIMIT 200",
        )
        .map_err(|e| format!("Could not query tool_usage_counts: {e}"))?;
    let rows = stmt
        .query_map([], |row| {
            Ok(ToolUseRecord {
                signature: row.get(0)?,
                tool_name: row.get(1)?,
                sample_label: row.get(2)?,
                count: row.get(3)?,
                last_used_ms: row.get(4)?,
            })
        })
        .map_err(|e| format!("Could not map tool_usage_counts: {e}"))?;
    let mut out = Vec::new();
    for r in rows {
        if let Ok(item) = r {
            out.push(item);
        }
    }
    Ok(out)
}

/// Record a tool step label from Rust (best-effort, non-blocking). Returns updated count if available.
/// Internal / non-repeatable tool steps that should never be offered as "Make Instant".
pub fn is_noise_tool_step(label: &str) -> bool {
    let l = label.trim().to_lowercase();
    if l.is_empty() {
        return true;
    }
    let bare = l.trim_end_matches(['.', '…', ' ']);
    const META: &[&str] = &[
        "sending to grok", "thinking", "writing answer", "writing", "using tool", "read_file",
        "read file", "list_dir", "list dir", "grep", "search_files", "run_terminal_command",
        "researching", "sending",
    ];
    if META.contains(&bare) {
        return true;
    }
    if l.contains("/.grok/") || l.contains(".grok/memory") || l.contains("memory-v2") {
        return true;
    }
    false
}

pub fn record_tool_step_best_effort(label: &str) -> i64 {
    let trimmed = label.trim();
    if trimmed.is_empty() || is_noise_tool_step(trimmed) {
        return 0;
    }
    crate::db::with_conn(|conn| {
        let rec = record_tool_use_conn(conn, "tool_step", trimmed, "{}")?;
        Ok(rec.count)
    })
    .unwrap_or(0)
}

/// Discover installed top-level native apps in `/Applications` and Chrome web apps in
/// `~/Applications/Chrome Apps.localized`.
pub fn discover_apps(existing: &[InstantAction]) -> Vec<DiscoveredApp> {
    let mut added_names: HashSet<String> = HashSet::new();
    for a in existing {
        if a.target_type == TARGET_NATIVE_APP || a.target_type == TARGET_WEB_APP {
            for part in a.target_value.split('|') {
                let n = part.trim().to_ascii_lowercase();
                if !n.is_empty() && !n.starts_with("http") {
                    added_names.insert(n);
                }
            }
            if let Some(app) = &a.app_name {
                added_names.insert(app.trim().to_ascii_lowercase());
            }
        }
    }

    let mut out: Vec<DiscoveredApp> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    let mut scan_dir = |dir: PathBuf, kind: &str| {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("app") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let name = stem.trim().to_string();
            if name.is_empty() || name.eq_ignore_ascii_case("Sidekix") {
                continue;
            }
            let key = format!("{kind}:{}", name.to_ascii_lowercase());
            if !seen.insert(key) {
                continue;
            }
            let already_added = added_names.contains(&name.to_ascii_lowercase());
            out.push(DiscoveredApp {
                name,
                path: path.display().to_string(),
                kind: kind.to_string(),
                already_added,
            });
        }
    };

    if let Ok(home) = std::env::var("HOME") {
        scan_dir(
            PathBuf::from(&home).join("Applications/Chrome Apps.localized"),
            TARGET_WEB_APP,
        );
    }
    scan_dir(PathBuf::from("/Applications"), TARGET_NATIVE_APP);

    out.sort_by(|a, b| {
        let kind_ord = (a.kind != TARGET_WEB_APP).cmp(&(b.kind != TARGET_WEB_APP));
        kind_ord.then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });
    out
}

/// Pre-built site recipe packs (YouTube Music, X, Google / Chrome).
pub fn recipe_catalog(existing: &[InstantAction]) -> Vec<InstantRecipe> {
    let existing_ids: HashSet<String> = existing.iter().map(|a| a.id.clone()).collect();
    let existing_triggers: HashSet<String> = existing
        .iter()
        .flat_map(|a| a.triggers.iter().map(|t| normalize_trigger(t)))
        .collect();

    let raw_recipes = vec![
        // YouTube Music pack
        (
            "recipe-ytm-open",
            "yt-music",
            "YouTube Music",
            "Open / Focus YouTube Music",
            "Launch or focus the YouTube Music web app instantly.",
            vec!["open youtube music", "focus youtube music", "open yt music"],
            TARGET_WEB_APP,
            "YT Music|YouTube Music|https://music.youtube.com",
            "YouTube Music",
            TIER_INSTANT,
        ),
        (
            "recipe-ytm-toggle",
            "yt-music",
            "YouTube Music",
            "Play / Pause YouTube Music",
            "Toggle playback in your YouTube Music tab.",
            vec!["toggle youtube music", "play pause music", "play music", "pause music"],
            TARGET_APPLESCRIPT,
            "__media__:ytm:toggle",
            "YouTube Music",
            TIER_INSTANT,
        ),
        (
            "recipe-ytm-next",
            "yt-music",
            "YouTube Music",
            "Next Track (YouTube Music)",
            "Skip to the next song in YouTube Music.",
            vec!["next track", "next song", "skip song"],
            TARGET_APPLESCRIPT,
            "__media__:ytm:next",
            "YouTube Music",
            TIER_INSTANT,
        ),
        (
            "recipe-ytm-prev",
            "yt-music",
            "YouTube Music",
            "Previous Track (YouTube Music)",
            "Jump back to the previous track in YouTube Music.",
            vec!["previous track", "previous song", "prev track"],
            TARGET_APPLESCRIPT,
            "__media__:ytm:prev",
            "YouTube Music",
            TIER_INSTANT,
        ),
        (
            "recipe-ytm-search",
            "yt-music",
            "YouTube Music",
            "Search YouTube Music",
            "Open YouTube Music search results for any artist or song.",
            vec![
                "search youtube music for {query}",
                "search yt music for {query}",
                "find song {query}",
            ],
            TARGET_URL,
            "https://music.youtube.com/search?q={query}",
            "YouTube Music",
            TIER_INSTANT,
        ),
        // X pack
        (
            "recipe-x-open",
            "x",
            "X",
            "Open / Focus X",
            "Launch or focus the X web app or x.com.",
            vec!["open x", "focus x", "open twitter"],
            TARGET_WEB_APP,
            "X|https://x.com",
            "X",
            TIER_INSTANT,
        ),
        (
            "recipe-x-home",
            "x",
            "X",
            "X Home Feed",
            "Jump straight to your X Home timeline.",
            vec!["x home", "open x home", "x feed"],
            TARGET_URL,
            "https://x.com/home",
            "X",
            TIER_INSTANT,
        ),
        (
            "recipe-x-search",
            "x",
            "X",
            "Search X",
            "Search X posts and accounts for any topic.",
            vec!["search x for {query}", "search twitter for {query}"],
            TARGET_URL,
            "https://x.com/search?q={query}",
            "X",
            TIER_INSTANT,
        ),
        (
            "recipe-x-scroll-down",
            "x",
            "X",
            "Scroll X Feed Down",
            "Smoothly glide down your current feed.",
            vec!["scroll x down", "scroll feed down", "scroll down"],
            TARGET_APPLESCRIPT,
            "__scroll__:down",
            "X",
            TIER_INSTANT,
        ),
        (
            "recipe-x-scroll-up",
            "x",
            "X",
            "Scroll X Feed Up",
            "Smoothly glide back up your current feed.",
            vec!["scroll x up", "scroll feed up", "scroll up"],
            TARGET_APPLESCRIPT,
            "__scroll__:up",
            "X",
            TIER_INSTANT,
        ),
        // Google / Chrome pack
        (
            "recipe-chrome-google",
            "google-chrome",
            "Google / Chrome",
            "Open Google",
            "Open google.com instantly without an LLM round-trip.",
            vec!["open google", "go to google"],
            TARGET_URL,
            "https://www.google.com",
            "Google Chrome",
            TIER_INSTANT,
        ),
        (
            "recipe-chrome-search",
            "google-chrome",
            "Google / Chrome",
            "Search Google",
            "Run a Google search right in your browser.",
            vec!["search google for {query}", "google {query}"],
            TARGET_URL,
            "https://www.google.com/search?q={query}",
            "Google Chrome",
            TIER_INSTANT,
        ),
        (
            "recipe-chrome-focus",
            "google-chrome",
            "Google / Chrome",
            "Focus Google Chrome",
            "Bring Google Chrome to the front.",
            vec!["focus chrome", "open chrome", "switch to chrome"],
            TARGET_NATIVE_APP,
            "Google Chrome",
            "Google Chrome",
            TIER_INSTANT,
        ),
        (
            "recipe-chrome-new-tab",
            "google-chrome",
            "Google / Chrome",
            "New Chrome Tab",
            "Open a fresh tab in Google Chrome.",
            vec!["new tab", "new chrome tab", "open new tab"],
            TARGET_APPLESCRIPT,
            r#"tell application "Google Chrome"
    activate
    if (count of windows) = 0 then
        make new window
    else
        make new tab at end of tabs of front window
    end if
end tell"#,
            "Google Chrome",
            TIER_INSTANT,
        ),
        (
            "recipe-chrome-scroll-down",
            "google-chrome",
            "Google / Chrome",
            "Scroll Page Down",
            "Start smooth downward scrolling on the active page.",
            vec!["scroll page down", "scroll down"],
            TARGET_APPLESCRIPT,
            "__scroll__:down",
            "Google Chrome",
            TIER_INSTANT,
        ),
        (
            "recipe-chrome-scroll-up",
            "google-chrome",
            "Google / Chrome",
            "Scroll Page Up",
            "Start smooth upward scrolling on the active page.",
            vec!["scroll page up", "scroll up"],
            TARGET_APPLESCRIPT,
            "__scroll__:up",
            "Google Chrome",
            TIER_INSTANT,
        ),
        // macOS / Productivity pack (safe app launches only)
        (
            "recipe-mac-finder",
            "macos",
            "macOS / Productivity",
            "Open Finder",
            "Open a Finder window instantly.",
            vec!["open finder", "launch finder"],
            TARGET_NATIVE_APP,
            "Finder",
            "Finder",
            TIER_INSTANT,
        ),
        (
            "recipe-mac-notes",
            "macos",
            "macOS / Productivity",
            "Open Notes",
            "Open the Notes app.",
            vec!["open notes", "launch notes"],
            TARGET_NATIVE_APP,
            "Notes",
            "Notes",
            TIER_INSTANT,
        ),
        (
            "recipe-mac-terminal",
            "macos",
            "macOS / Productivity",
            "Open Terminal",
            "Open the Terminal app.",
            vec!["open terminal", "launch terminal"],
            TARGET_NATIVE_APP,
            "Terminal",
            "Terminal",
            TIER_INSTANT,
        ),
        (
            "recipe-mac-system-settings",
            "macos",
            "macOS / Productivity",
            "Open System Settings",
            "Open macOS System Settings.",
            vec!["open system settings", "open settings app"],
            TARGET_NATIVE_APP,
            "System Settings",
            "System Settings",
            TIER_INSTANT,
        ),
    ];

    raw_recipes
        .into_iter()
        .map(
            |(id, pack, pack_title, title, desc, triggers, target_type, target_value, app_name, tier)| {
                let trig_vec: Vec<String> = triggers.into_iter().map(String::from).collect();
                let installed = existing_ids.contains(id)
                    || trig_vec
                        .first()
                        .map(|t| existing_triggers.contains(&normalize_trigger(t)))
                        .unwrap_or(false);
                InstantRecipe {
                    id: id.to_string(),
                    pack: pack.to_string(),
                    pack_title: pack_title.to_string(),
                    title: title.to_string(),
                    description: desc.to_string(),
                    triggers: trig_vec,
                    target_type: target_type.to_string(),
                    target_value: target_value.to_string(),
                    app_name: app_name.to_string(),
                    permission_tier: tier.to_string(),
                    installed,
                }
            },
        )
        .collect()
}

fn url_encode_query(q: &str) -> String {
    let mut out = String::with_capacity(q.len() * 2);
    for b in q.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(target_os = "macos")]
fn run_osascript_timeout(script: &str, timeout: Duration) -> Result<String, String> {
    let mut child = Command::new("osascript")
        .arg("-e")
        .arg(script)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Could not start osascript: {e}"))?;

    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let output = child
                    .wait_with_output()
                    .map_err(|e| format!("Could not read osascript output: {e}"))?;
                let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
                let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
                if status.success() {
                    return Ok(stdout);
                }
                return Err(if stderr.is_empty() {
                    format!("osascript exited with {status}")
                } else {
                    stderr
                });
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("AppleScript timed out.".into());
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(e) => return Err(format!("osascript wait failed: {e}")),
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn run_osascript_timeout(_script: &str, _timeout: Duration) -> Result<String, String> {
    Err("AppleScript is only available on macOS.".into())
}

#[cfg(target_os = "macos")]
fn run_media_token(token: &str) -> Result<String, String> {
    // Supports "__media__:toggle|next|prev" and "__media__:ytm:toggle|next|prev".
    let rest = token.strip_prefix("__media__:").unwrap_or("toggle");
    let (only_ytm, action) = if let Some(a) = rest.strip_prefix("ytm:") {
        (true, a)
    } else {
        (false, rest)
    };
    let (ytm_sel, label) = match action {
        "next" => (".next-button", "Skipped to next track."),
        "prev" => (".previous-button", "Went to previous track."),
        _ => ("#play-pause-button", "Toggled playback."),
    };

    let ytm_script = format!(
        r#"
if application "Google Chrome" is running then
    tell application "Google Chrome"
        repeat with w in windows
            repeat with t in tabs of w
                if URL of t contains "music.youtube.com" then
                    execute t javascript "var b=document.querySelector('ytmusic-player-bar {ytm_sel}'); if(b) {{ b.click(); 'OK'; }} else {{ 'NO_BTN'; }}"
                    return "OK"
                end if
            end repeat
        end repeat
    end tell
end if
return "NO_TAB"
"#
    );

    if let Ok(out) = run_osascript_timeout(&ytm_script, Duration::from_millis(1600)) {
        if out == "OK" {
            return Ok(label.to_string());
        }
    }

    if only_ytm {
        return Err("No YouTube Music tab found or Chrome JS Apple Events is disabled.".into());
    }

    // Fallback to Apple Music / Spotify if running.
    let (music_cmd, spotify_cmd) = match action {
        "next" => ("next track", "next track"),
        "prev" => ("previous track", "previous track"),
        _ => ("playpause", "playpause"),
    };
    let fallback_script = format!(
        r#"
if application "Music" is running then
    tell application "Music" to {music_cmd}
    return "OK"
end if
if application "Spotify" is running then
    tell application "Spotify" to {spotify_cmd}
    return "OK"
end if
return "NO_PLAYER"
"#
    );
    let out = run_osascript_timeout(&fallback_script, Duration::from_millis(1400))?;
    if out == "OK" {
        Ok(label.to_string())
    } else {
        Err("No active media player found.".into())
    }
}

#[cfg(not(target_os = "macos"))]
fn run_media_token(_token: &str) -> Result<String, String> {
    Err("Media controls require macOS.".into())
}

#[cfg(target_os = "macos")]
async fn run_scroll_token(token: &str, caller_owner: &str, scroll_speed: f64) -> Result<String, String> {
    let dir = token.strip_prefix("__scroll__:").unwrap_or("down");
    if dir == "stop" {
        let mut target = crate::latch::anchor_for(caller_owner);
        if target == 0 || !crate::winctx::exists(target) {
            target = crate::latch::meld_work_area_for(caller_owner)
                .first()
                .copied()
                .unwrap_or(0);
        }
        let was = crate::fast_scroll::stop_routed(caller_owner, target).await;
        return Ok(if was {
            "Scroll paused.".into()
        } else {
            "Nothing is scrolling right now.".into()
        });
    }
    let down = dir != "up";
    let mut target = crate::latch::anchor_for(caller_owner);
    if target == 0 || !crate::winctx::exists(target) {
        target = crate::latch::meld_work_area_for(caller_owner)
            .first()
            .copied()
            .unwrap_or(0);
    }
    if target == 0 || !crate::winctx::exists(target) {
        target = crate::macos_win::front_target_skipping(&[]).unwrap_or(0);
    }
    if target == 0 {
        return Err("No target window found to scroll.".into());
    }
    let speed = if scroll_speed > 5.0 {
        scroll_speed
    } else {
        crate::fast_scroll::DEFAULT_PX_PER_SEC
    };
    let (title, _via) = crate::fast_scroll::start_routed(caller_owner, target, down, speed).await?;
    let name = if title.trim().is_empty() {
        "the page".to_string()
    } else {
        title
    };
    let label = if down { "down" } else { "up" };
    Ok(format!(
        r#"Scrolling {name} {label} smoothly at {} px/s. Say "pause scroll" to stop."#,
        speed.round() as i64
    ))
}

#[cfg(not(target_os = "macos"))]
async fn run_scroll_token(_token: &str, _caller_owner: &str, _scroll_speed: f64) -> Result<String, String> {
    Err("Smooth scroll requires macOS.".into())
}

fn run_hotkey_spec(spec: &str) -> Result<String, String> {
    let parts: Vec<String> = spec
        .split('+')
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() {
        return Err("Empty hotkey spec.".into());
    }
    let key = parts.last().cloned().unwrap_or_default();
    let mut mods: Vec<&str> = Vec::new();
    for m in &parts[..parts.len().saturating_sub(1)] {
        match m.as_str() {
            "cmd" | "command" | "meta" => mods.push("command down"),
            "shift" => mods.push("shift down"),
            "alt" | "opt" | "option" => mods.push("option down"),
            "ctrl" | "control" => mods.push("control down"),
            _ => {}
        }
    }
    let using_clause = if mods.is_empty() {
        String::new()
    } else {
        format!(" using {{{}}}", mods.join(", "))
    };
    let action = match key.as_str() {
        "space" => format!("key code 49{using_clause}"),
        "return" | "enter" => format!("key code 36{using_clause}"),
        "esc" | "escape" => format!("key code 53{using_clause}"),
        "tab" => format!("key code 48{using_clause}"),
        "up" => format!("key code 126{using_clause}"),
        "down" => format!("key code 125{using_clause}"),
        "left" => format!("key code 123{using_clause}"),
        "right" => format!("key code 124{using_clause}"),
        k if k.len() == 1 && k.chars().all(|c| c.is_ascii_alphanumeric()) => {
            format!(r#"keystroke "{k}"{using_clause}"#)
        }
        _ => return Err(format!("Unsupported hotkey '{spec}'.")),
    };
    let script = format!(r#"tell application "System Events" to {action}"#);
    run_osascript_timeout(&script, Duration::from_millis(1600))?;
    Ok(format!("Pressed {spec}."))
}

// ---------------------------------------------------------------------------
// Chrome profile handling ("Who's using Chrome?" picker)
// ---------------------------------------------------------------------------

/// Chrome profile directory names are short safe tokens ("Default", "Profile 1", "Guest Profile").
/// Anything else is rejected so no arbitrary characters ever reach Chrome's arguments.
pub fn valid_chrome_profile_dir(raw: &str) -> Option<String> {
    let t = raw.trim();
    if t.is_empty() || t.len() > 64 {
        return None;
    }
    if t.chars().all(|c| c.is_ascii_alphanumeric() || c == ' ' || c == '-' || c == '_') {
        Some(t.to_string())
    } else {
        None
    }
}

/// Build the argument list for launching Chrome (optionally into a profile) at a URL.
/// Returned as argv pieces for Command, never a shell string.
pub fn chrome_launch_args(profile_dir: Option<&str>, url: Option<&str>) -> Vec<String> {
    let mut args: Vec<String> = vec!["-a".into(), "Google Chrome".into()];
    let profile = profile_dir.and_then(valid_chrome_profile_dir);
    if profile.is_some() || url.is_some() {
        args.push("--args".into());
    }
    if let Some(p) = profile {
        args.push(format!("--profile-directory={p}"));
    }
    if let Some(u) = url {
        args.push(u.to_string());
    }
    args
}

fn configured_chrome_profile(app: &AppHandle) -> Option<String> {
    crate::settings::load(app)
        .ok()
        .and_then(|s| valid_chrome_profile_dir(&s.chrome_profile_dir))
}

#[cfg(target_os = "macos")]
fn chrome_is_running() -> bool {
    Command::new("pgrep")
        .args(["-x", "Google Chrome"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|st| st.success())
        .unwrap_or(false)
}

/// Number of normal Chrome browser windows (the "Who's using Chrome?" picker exposes none).
#[cfg(target_os = "macos")]
fn chrome_window_count() -> i64 {
    if !chrome_is_running() {
        return 0;
    }
    run_osascript_timeout(
        r#"if application "Google Chrome" is running then
    tell application "Google Chrome" to return (count of windows)
else
    return 0
end if"#,
        Duration::from_millis(1500),
    )
    .ok()
    .and_then(|o| o.trim().parse::<i64>().ok())
    .unwrap_or(0)
}

#[cfg(target_os = "macos")]
fn chrome_open(profile: Option<&str>, url: Option<&str>) -> Result<(), String> {
    let status = Command::new("open")
        .args(chrome_launch_args(profile, url))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("macOS couldn't open Google Chrome: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("macOS couldn't open Google Chrome ({status})."))
    }
}

fn targets_chrome(action: &InstantAction) -> bool {
    let app = action.app_name.as_deref().unwrap_or("").to_ascii_lowercase();
    app.contains("chrome")
        || (action.target_type == TARGET_NATIVE_APP
            && action.target_value.to_ascii_lowercase().contains("google chrome"))
}

fn is_chrome_new_tab(action: &InstantAction) -> bool {
    action.target_type == TARGET_APPLESCRIPT
        && action.target_value.contains("Google Chrome")
        && action.target_value.contains("make new tab")
}

fn chrome_script_targets_chrome(action: &InstantAction) -> bool {
    matches!(action.target_type.as_str(), TARGET_APPLESCRIPT | TARGET_BROWSER_JS)
        && (action.target_value.contains("Google Chrome") || targets_chrome(action))
}

fn launches_app_or_browser(action: &InstantAction) -> bool {
    matches!(
        action.target_type.as_str(),
        TARGET_NATIVE_APP | TARGET_WEB_APP | TARGET_URL
    )
}

/// Execute with Chrome-profile awareness. Falls back to the plain runner for everything else.
async fn execute_action_chrome_aware(
    action: &InstantAction,
    query: Option<&str>,
    caller_owner: &str,
    scroll_speed: f64,
    profile: Option<&str>,
) -> Result<String, String> {
    if action.permission_tier != TIER_INSTANT {
        return execute_action(action, query, caller_owner, scroll_speed).await;
    }
    #[cfg(target_os = "macos")]
    {
        // URL actions that belong to Google Chrome: open the URL directly in Chrome.
        if action.target_type == TARGET_URL && targets_chrome(action) {
            let raw = if let Some(q) = query {
                action.target_value.replace("{query}", &url_encode_query(q))
            } else {
                action.target_value.clone()
            };
            if raw.contains("{query}") {
                return Err("Missing search query for URL template.".into());
            }
            if !crate::apps::is_safe_http_url(&raw) {
                return Err("Target URL must be a valid http(s) URL.".into());
            }
            if let Some(p) = profile {
                if chrome_window_count() > 0 {
                    // Chrome already has a normal window: open a new tab there.
                    let script = format!(
                        r#"tell application "Google Chrome"
    activate
    tell front window to make new tab with properties {{URL:"{url}"}}
end tell"#,
                        url = raw.replace('"', "")
                    );
                    if run_osascript_timeout(&script, Duration::from_millis(2500)).is_err() {
                        chrome_open(Some(p), Some(&raw))?;
                    }
                } else {
                    chrome_open(Some(p), Some(&raw))?;
                }
            } else {
                chrome_open(None, Some(&raw))?;
            }
            return Ok(match query {
                Some(q) => format!(r#"Opened {} for "{q}"."#, action.title),
                None => format!("Opened {raw}."),
            });
        }

        // "Open Google Chrome" itself, with a chosen profile.
        if action.target_type == TARGET_NATIVE_APP
            && action.target_value.to_ascii_lowercase().contains("google chrome")
        {
            if let Some(p) = profile {
                if chrome_window_count() == 0 {
                    chrome_open(Some(p), None)?;
                } else {
                    crate::apps::open_app("Google Chrome")?;
                }
                return Ok(format!("Opened {}.", action.title));
            }
        }

        // New Chrome Tab recipe: handle the profile picker / zero-window case gracefully.
        if is_chrome_new_tab(action) {
            let windows = chrome_window_count();
            if windows > 0 {
                let out = run_osascript_timeout(
                    r#"tell application "Google Chrome"
    activate
    tell front window to make new tab
    return "ok"
end tell"#,
                    Duration::from_millis(2500),
                );
                if matches!(&out, Ok(o) if o.trim() == "ok") {
                    return Ok("Opened a new Chrome tab.".into());
                }
            }
            if let Some(p) = profile {
                chrome_open(Some(p), Some("chrome://newtab"))?;
                return Ok("Opened a new Chrome tab.".into());
            }
            if !chrome_is_running() {
                chrome_open(None, Some("chrome://newtab"))?;
                return Ok("Opened a new Chrome tab.".into());
            }
            return Err(
                "Chrome has no normal window open (it may be showing \"Who's using Chrome?\"). Pick a profile in Settings > Instant Actions > Chrome profile, or choose one in Chrome."
                    .into(),
            );
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = profile;
    }
    execute_action(action, query, caller_owner, scroll_speed).await
}

/// Execute an instant action locally. Returns Err on any failure so the caller falls back to the LLM.
pub async fn execute_action(
    action: &InstantAction,
    query: Option<&str>,
    caller_owner: &str,
    scroll_speed: f64,
) -> Result<String, String> {
    if action.permission_tier != TIER_INSTANT {
        return Err(format!(
            "Action '{}' requires tier '{}' and cannot auto-run.",
            action.title, action.permission_tier
        ));
    }

    match action.target_type.as_str() {
        TARGET_NATIVE_APP => {
            crate::apps::open_app(&action.target_value)?;
            Ok(format!("Opened {}.", action.title))
        }
        TARGET_WEB_APP => {
            let mut fallback_url: Option<String> = None;
            for part in action.target_value.split('|').map(str::trim).filter(|s| !s.is_empty()) {
                if part.starts_with("http://") || part.starts_with("https://") {
                    fallback_url = Some(part.to_string());
                    continue;
                }
                if let Some(exact) = crate::fast_open::installed_app_exact(part) {
                    crate::apps::open_app(&exact)?;
                    return Ok(format!("Opened {exact}."));
                }
            }
            if let Some(url) = fallback_url {
                let final_url = if let Some(q) = query {
                    url.replace("{query}", &url_encode_query(q))
                } else {
                    url
                };
                if !crate::apps::is_safe_http_url(&final_url) {
                    return Err("Unsafe fallback URL.".into());
                }
                crate::apps::open_url(&final_url)?;
                return Ok(format!("Opened {}.", action.title));
            }
            // Last resort: try opening the first segment as an app name.
            let first = action.target_value.split('|').next().unwrap_or("").trim();
            if !first.is_empty() {
                crate::apps::open_app(first)?;
                return Ok(format!("Opened {first}."));
            }
            Err(format!("Could not find web app for '{}'.", action.title))
        }
        TARGET_URL => {
            let raw = if let Some(q) = query {
                action.target_value.replace("{query}", &url_encode_query(q))
            } else {
                action.target_value.clone()
            };
            if raw.contains("{query}") {
                return Err("Missing search query for URL template.".into());
            }
            if !crate::apps::is_safe_http_url(&raw) {
                return Err("Target URL must be a valid http(s) URL.".into());
            }
            crate::apps::open_url(&raw)?;
            if let Some(q) = query {
                Ok(format!(r#"Opened {} for "{q}"."#, action.title))
            } else {
                Ok(format!("Opened {raw}."))
            }
        }
        TARGET_APPLESCRIPT => {
            if action.target_value.starts_with("__media__:") {
                return run_media_token(&action.target_value);
            }
            if action.target_value.starts_with("__scroll__:") {
                return run_scroll_token(&action.target_value, caller_owner, scroll_speed).await;
            }
            let script = if let Some(q) = query {
                action
                    .target_value
                    .replace("{query}", &q.replace('"', "\\\""))
            } else {
                action.target_value.clone()
            };
            let out = run_osascript_timeout(&script, Duration::from_millis(2500))?;
            if out.is_empty() {
                Ok(format!("Ran {}.", action.title))
            } else {
                Ok(out)
            }
        }
        TARGET_BROWSER_JS => {
            let js = if let Some(q) = query {
                action
                    .target_value
                    .replace("{query}", &q.replace('\'', "\\'").replace('"', "\\\""))
            } else {
                action.target_value.clone()
            };
            let escaped_js = js.replace('\\', "\\\\").replace('"', "\\\"");
            let script = format!(
                r#"tell application "Google Chrome"
    if (count of windows) = 0 then error "No Chrome window open."
    execute active tab of front window javascript "{escaped_js}"
end tell"#
            );
            let out = run_osascript_timeout(&script, Duration::from_millis(2500))?;
            if out.is_empty() {
                Ok(format!("Ran {}.", action.title))
            } else {
                Ok(out)
            }
        }
        TARGET_HOTKEY => run_hotkey_spec(&action.target_value),
        TARGET_COMMAND => Err("Shell commands require Ask first approval.".into()),
        other => Err(format!("Unsupported target type '{other}'.")),
    }
}

/// Record an executed instant turn in sidekix.db messages so history stays accurate.
fn record_instant_history(caller_id: &str, user_text: &str, reply: &str) {
    static SEQ: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let rid = 900_000_000u32.wrapping_add(n);
    let companion = if caller_id == "main" { None } else { Some(caller_id) };
    if let Some(id) = crate::db::record_turn_start("default", companion, user_text, rid) {
        crate::db::record_turn_finish(&id, reply, "done");
    }
}

fn island_instant_label(title: &str) -> String {
    format!("⚡ {title}")
}

async fn settle_after_launch(next: &InstantAction) {
    // Give a freshly launched browser/app a moment before driving it with AppleScript / JS.
    #[cfg(target_os = "macos")]
    {
        if chrome_script_targets_chrome(next) {
            let deadline = Instant::now() + Duration::from_millis(1200);
            tokio::time::sleep(Duration::from_millis(250)).await;
            while Instant::now() < deadline {
                if chrome_window_count() > 0 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(120)).await;
            }
            return;
        }
    }
    tokio::time::sleep(Duration::from_millis(250)).await;
}

/// Core entry point used by both the chat command and the instant_actions_try_run Tauri command.
pub async fn try_run_internal(
    app: &AppHandle,
    text: &str,
    caller_id: &str,
    scroll_speed: f64,
) -> InstantRunResult {
    let started = Instant::now();
    let actions = match crate::db::with_conn(|conn| list_actions_conn(conn)) {
        Ok(list) => list,
        Err(e) => {
            return InstantRunResult {
                fallback_to_llm: true,
                error: Some(e),
                ..Default::default()
            }
        }
    };
    let profile = configured_chrome_profile(app);

    // 1) Whole input as ONE action first (so "search google for cats and dogs" stays one search).
    if let Some((action, query)) = match_action(&actions, text) {
        if action.permission_tier == TIER_ASK_FIRST {
            return InstantRunResult {
                matched: true,
                executed: false,
                needs_approval: true,
                fallback_to_llm: true,
                action_id: Some(action.id),
                action_title: Some(action.title),
                tier: Some(action.permission_tier),
                ..Default::default()
            };
        }
        if action.permission_tier != TIER_INSTANT {
            return InstantRunResult {
                matched: false,
                fallback_to_llm: true,
                ..Default::default()
            };
        }
        crate::island::buddy_set_active(app, caller_id, "working", &island_instant_label(&action.title));
        return match execute_action_chrome_aware(
            &action,
            query.as_deref(),
            caller_id,
            scroll_speed,
            profile.as_deref(),
        )
        .await
        {
            Ok(reply) => {
                let elapsed_ms = started.elapsed().as_millis() as u64;
                let est_saved =
                    crate::db::with_conn(|conn| record_hit_conn(conn, &action.id, elapsed_ms))
                        .unwrap_or((EST_LLM_ROUNDTRIP_MS - elapsed_ms as i64).max(0));
                crate::island::buddy_set_active(app, caller_id, "done", &reply);
                let _ = app.emit(EVENT_CHANGED, ());
                record_instant_history(caller_id, text, &reply);
                InstantRunResult {
                    matched: true,
                    executed: true,
                    needs_approval: false,
                    fallback_to_llm: false,
                    action_id: Some(action.id.clone()),
                    action_title: Some(action.title),
                    tier: Some(action.permission_tier),
                    reply: Some(reply),
                    elapsed_ms,
                    est_ms_saved: est_saved,
                    error: None,
                    step_count: 1,
                    action_ids: vec![action.id],
                }
            }
            Err(err) => InstantRunResult {
                matched: true,
                executed: false,
                needs_approval: false,
                fallback_to_llm: true,
                action_id: Some(action.id),
                action_title: Some(action.title),
                tier: Some(action.permission_tier),
                reply: None,
                elapsed_ms: started.elapsed().as_millis() as u64,
                est_ms_saved: 0,
                error: Some(err),
                step_count: 0,
                action_ids: vec![],
            },
        };
    }

    // 2) Safe chain of instant actions.
    let Some(chain) = match_chain(&actions, text) else {
        return InstantRunResult {
            matched: false,
            fallback_to_llm: true,
            ..Default::default()
        };
    };

    let titles: Vec<String> = chain.iter().map(|a| a.title.clone()).collect();
    let combined_title = titles.join(" → ");
    crate::island::buddy_set_active(app, caller_id, "working", &island_instant_label(&combined_title));
    let mut replies: Vec<String> = Vec::new();
    let mut ids: Vec<String> = Vec::new();
    let mut total_saved: i64 = 0;
    let mut prev_launched = false;
    for (i, action) in chain.iter().enumerate() {
        if i > 0
            && prev_launched
            && matches!(action.target_type.as_str(), TARGET_APPLESCRIPT | TARGET_BROWSER_JS | TARGET_HOTKEY)
        {
            settle_after_launch(action).await;
        }
        let step_started = Instant::now();
        match execute_action_chrome_aware(action, None, caller_id, scroll_speed, profile.as_deref()).await {
            Ok(reply) => {
                let step_ms = step_started.elapsed().as_millis() as u64;
                let saved = crate::db::with_conn(|conn| record_hit_conn(conn, &action.id, step_ms))
                    .unwrap_or((EST_LLM_ROUNDTRIP_MS - step_ms as i64).max(0));
                total_saved += saved;
                replies.push(reply);
                ids.push(action.id.clone());
                prev_launched = launches_app_or_browser(action);
            }
            Err(err) => {
                // Earlier steps already ran; report what happened instead of re-running via the LLM.
                let elapsed_ms = started.elapsed().as_millis() as u64;
                let _ = app.emit(EVENT_CHANGED, ());
                if ids.is_empty() {
                    return InstantRunResult {
                        matched: true,
                        executed: false,
                        fallback_to_llm: true,
                        action_id: Some(action.id.clone()),
                        action_title: Some(combined_title),
                        error: Some(err),
                        elapsed_ms,
                        ..Default::default()
                    };
                }
                let reply = format!("{} Then \"{}\" couldn't finish: {}", replies.join(" "), action.title, err);
                crate::island::buddy_set_active(app, caller_id, "done", &reply);
                record_instant_history(caller_id, text, &reply);
                return InstantRunResult {
                    matched: true,
                    executed: true,
                    action_id: ids.first().cloned(),
                    action_title: Some(combined_title),
                    tier: Some(TIER_INSTANT.into()),
                    reply: Some(reply),
                    elapsed_ms,
                    est_ms_saved: total_saved,
                    error: Some(err),
                    step_count: ids.len(),
                    action_ids: ids,
                    ..Default::default()
                };
            }
        }
    }
    let elapsed_ms = started.elapsed().as_millis() as u64;
    let reply = replies.join(" ");
    crate::island::buddy_set_active(app, caller_id, "done", &reply);
    let _ = app.emit(EVENT_CHANGED, ());
    record_instant_history(caller_id, text, &reply);
    InstantRunResult {
        matched: true,
        executed: true,
        needs_approval: false,
        fallback_to_llm: false,
        action_id: ids.first().cloned(),
        action_title: Some(combined_title),
        tier: Some(TIER_INSTANT.into()),
        reply: Some(reply),
        elapsed_ms,
        est_ms_saved: total_saved,
        error: None,
        step_count: ids.len(),
        action_ids: ids,
    }
}

/// Infer a clean InstantActionInput from a promoted chat tool call.
pub fn build_promoted_input(input: PromoteToolInput) -> InstantActionInput {
    let tool = input.tool_name.trim().to_ascii_lowercase();
    let label = input.label.trim().to_string();
    let args = input.args.unwrap_or(serde_json::Value::Null);

    let (target_type, target_value, app_name, default_trigger) = if tool.contains("open_url")
        || label.to_ascii_lowercase().contains("http://")
        || label.to_ascii_lowercase().contains("https://")
    {
        let url = args
            .get("url")
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .or_else(|| {
                label
                    .split_whitespace()
                    .find(|w| w.starts_with("http://") || w.starts_with("https://"))
                    .map(|w| w.trim_end_matches(&['.', ',', ')'][..]).to_string())
            })
            .unwrap_or_else(|| "https://www.google.com".into());
        (TARGET_URL.to_string(), url, Some("Google Chrome".into()), normalize_trigger(&label))
    } else if tool.contains("open_app") || label.to_ascii_lowercase().starts_with("opening ") {
        let app = args
            .get("name")
            .or_else(|| args.get("app"))
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .unwrap_or_else(|| {
                label
                    .trim_start_matches("Opening ")
                    .trim_start_matches("opening ")
                    .trim_end_matches('…')
                    .trim_end_matches("...")
                    .trim()
                    .to_string()
            });
        let trig = format!("open {}", app.to_ascii_lowercase());
        (TARGET_NATIVE_APP.to_string(), app.clone(), Some(app), trig)
    } else if label.to_ascii_lowercase().contains("scroll") {
        let val = if label.to_ascii_lowercase().contains("up") {
            "__scroll__:up"
        } else {
            "__scroll__:down"
        };
        (
            TARGET_APPLESCRIPT.to_string(),
            val.to_string(),
            Some("macOS".into()),
            normalize_trigger(&label),
        )
    } else {
        // Generic tool promotion defaults to command/ask_first so risky tools never bypass approval.
        let val = if let Some(cmd) = args.get("command").and_then(|v| v.as_str()) {
            cmd.to_string()
        } else {
            label.clone()
        };
        (TARGET_COMMAND.to_string(), val, None, normalize_trigger(&label))
    };

    let title = input
        .title
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            if label.is_empty() {
                format!("Run {}", input.tool_name)
            } else {
                label.clone()
            }
        });

    let trigger_phrase = input
        .trigger
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            if default_trigger.is_empty() {
                normalize_trigger(&title)
            } else {
                default_trigger
            }
        });

    let triggers: Vec<String> = trigger_phrase
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();

    let requested_tier = input.permission_tier.unwrap_or_else(|| {
        if is_risky_target(&target_type, &target_value, &title, &triggers) {
            TIER_ASK_FIRST.to_string()
        } else {
            TIER_INSTANT.to_string()
        }
    });

    InstantActionInput {
        id: None,
        title,
        triggers,
        target_type,
        target_value,
        app_name,
        permission_tier: Some(requested_tier),
        enabled: Some(true),
        source: Some("promoted".into()),
    }
}

// ---------------------------------------------------------------------------
// Tauri commands
// ---------------------------------------------------------------------------

#[tauri::command]
pub fn instant_actions_list() -> Result<Vec<InstantAction>, String> {
    crate::db::with_conn(|conn| list_actions_conn(conn))
}

#[tauri::command]
pub fn instant_actions_upsert(
    app: AppHandle,
    input: InstantActionInput,
) -> Result<InstantAction, String> {
    let saved = crate::db::with_conn(|conn| upsert_action_conn(conn, input))?;
    let _ = app.emit(EVENT_CHANGED, ());
    Ok(saved)
}

#[tauri::command]
pub fn instant_actions_delete(app: AppHandle, id: String) -> Result<bool, String> {
    let deleted = crate::db::with_conn(|conn| delete_action_conn(conn, &id))?;
    if deleted {
        let _ = app.emit(EVENT_CHANGED, ());
    }
    Ok(deleted)
}

#[tauri::command]
pub fn instant_actions_set_enabled(
    app: AppHandle,
    id: String,
    enabled: bool,
) -> Result<InstantAction, String> {
    let updated = crate::db::with_conn(|conn| set_enabled_conn(conn, &id, enabled))?;
    let _ = app.emit(EVENT_CHANGED, ());
    Ok(updated)
}

#[tauri::command]
pub fn instant_actions_set_tier(
    app: AppHandle,
    id: String,
    tier: String,
) -> Result<InstantAction, String> {
    let updated = crate::db::with_conn(|conn| set_tier_conn(conn, &id, &tier))?;
    let _ = app.emit(EVENT_CHANGED, ());
    Ok(updated)
}

#[tauri::command]
pub fn instant_actions_stats() -> Result<InstantActionStats, String> {
    crate::db::with_conn(|conn| stats_conn(conn))
}

#[tauri::command]
pub fn instant_actions_discover_apps() -> Result<Vec<DiscoveredApp>, String> {
    let existing = crate::db::with_conn(|conn| list_actions_conn(conn))?;
    Ok(discover_apps(&existing))
}

#[tauri::command]
pub fn instant_actions_recipes() -> Result<Vec<InstantRecipe>, String> {
    let existing = crate::db::with_conn(|conn| list_actions_conn(conn))?;
    Ok(recipe_catalog(&existing))
}

#[tauri::command]
pub fn instant_actions_install_recipe(
    app: AppHandle,
    recipe_id: String,
) -> Result<InstantAction, String> {
    let existing = crate::db::with_conn(|conn| list_actions_conn(conn))?;
    let catalog = recipe_catalog(&existing);
    let recipe = catalog
        .into_iter()
        .find(|r| r.id == recipe_id)
        .ok_or_else(|| format!("Recipe '{recipe_id}' not found."))?;
    let saved = crate::db::with_conn(|conn| {
        upsert_action_conn(
            conn,
            InstantActionInput {
                id: Some(recipe.id),
                title: recipe.title,
                triggers: recipe.triggers,
                target_type: recipe.target_type,
                target_value: recipe.target_value,
                app_name: Some(recipe.app_name),
                permission_tier: Some(recipe.permission_tier),
                enabled: Some(true),
                source: Some("recipe".into()),
            },
        )
    })?;
    let _ = app.emit(EVENT_CHANGED, ());
    Ok(saved)
}

#[tauri::command]
pub fn instant_actions_promote_tool(
    app: AppHandle,
    input: PromoteToolInput,
) -> Result<InstantAction, String> {
    let action_input = build_promoted_input(input);
    let saved = crate::db::with_conn(|conn| upsert_action_conn(conn, action_input))?;
    let _ = app.emit(EVENT_CHANGED, ());
    Ok(saved)
}

#[tauri::command]
pub async fn instant_actions_try_run(
    app: AppHandle,
    window: WebviewWindow,
    text: String,
    caller_label: Option<String>,
) -> Result<InstantRunResult, String> {
    let label = caller_label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| window.label());
    let caller_id = crate::buddies::buddy_id_for_window(label);
    let speed = crate::settings::load(&app)
        .map(|s| crate::fast_scroll::speed_from_about_me(&s.about_me))
        .unwrap_or(crate::fast_scroll::DEFAULT_PX_PER_SEC);
    Ok(try_run_internal(&app, &text, &caller_id, speed).await)
}

#[tauri::command]
pub fn instant_actions_record_tool_use(
    tool_name: String,
    label: String,
    args: Option<serde_json::Value>,
) -> Result<ToolUseRecord, String> {
    let args_json = args
        .map(|v| v.to_string())
        .unwrap_or_else(|| "{}".to_string());
    crate::db::with_conn(|conn| record_tool_use_conn(conn, &tool_name, &label, &args_json))
}

#[tauri::command]
pub fn instant_actions_tool_counts() -> Result<Vec<ToolUseRecord>, String> {
    crate::db::with_conn(|conn| list_tool_counts_conn(conn))
}

/// Run one saved action from Settings (the row's Test button). Runs the action as stored,
/// records the hit, and reports timing. Ask first / AI / command actions are not run here.
#[tauri::command]
pub async fn instant_actions_test(
    app: AppHandle,
    window: WebviewWindow,
    id: String,
) -> Result<InstantRunResult, String> {
    let started = Instant::now();
    let Some(action) = crate::db::with_conn(|conn| get_action_conn(conn, &id))? else {
        return Err("That action no longer exists.".into());
    };
    if action.target_type == TARGET_COMMAND {
        return Err("Shell commands stay on Ask first and can't be tested from here.".into());
    }
    if action.permission_tier != TIER_INSTANT {
        return Err(format!("\"{}\" is set to {} — switch it to Instant to test it.", action.title, action.permission_tier.replace('_', " ")));
    }
    if action.target_value.contains("{query}") {
        return Err("This action needs a search phrase — try it from chat, e.g. \"search google for cats\".".into());
    }
    let mut runnable = action.clone();
    runnable.enabled = true;
    let caller_id = crate::buddies::buddy_id_for_window(window.label());
    let settings = crate::settings::load(&app).ok();
    let speed = settings
        .as_ref()
        .map(|st| crate::fast_scroll::speed_from_about_me(&st.about_me))
        .unwrap_or(crate::fast_scroll::DEFAULT_PX_PER_SEC);
    let profile = settings.and_then(|st| valid_chrome_profile_dir(&st.chrome_profile_dir));
    match execute_action_chrome_aware(&runnable, None, &caller_id, speed, profile.as_deref()).await {
        Ok(reply) => {
            let elapsed_ms = started.elapsed().as_millis() as u64;
            let saved = crate::db::with_conn(|conn| record_hit_conn(conn, &action.id, elapsed_ms))
                .unwrap_or((EST_LLM_ROUNDTRIP_MS - elapsed_ms as i64).max(0));
            let _ = app.emit(EVENT_CHANGED, ());
            Ok(InstantRunResult {
                matched: true,
                executed: true,
                action_id: Some(action.id.clone()),
                action_title: Some(action.title),
                tier: Some(action.permission_tier),
                reply: Some(reply),
                elapsed_ms,
                est_ms_saved: saved,
                step_count: 1,
                action_ids: vec![action.id],
                ..Default::default()
            })
        }
        Err(err) => Ok(InstantRunResult {
            matched: true,
            executed: false,
            fallback_to_llm: false,
            action_id: Some(action.id),
            action_title: Some(action.title),
            elapsed_ms: started.elapsed().as_millis() as u64,
            error: Some(err),
            ..Default::default()
        }),
    }
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn mem_conn() -> Connection {
        let conn = Connection::open_in_memory().expect("open in-memory sqlite");
        ensure_tables(&conn).expect("ensure_tables");
        conn
    }

    #[test]
    fn normalizes_triggers_and_lead_ins() {
        assert_eq!(normalize_trigger("  Hey Sidekix, please Open Google! "), "open google");
        assert_eq!(normalize_trigger("OK Grok, can you play music?"), "play music");
        assert_eq!(
            normalize_trigger("Search YouTube Music for {query}"),
            "search youtube music for {query}"
        );
    }

    #[test]
    fn matches_exact_and_parameterized_query() {
        let conn = mem_conn();
        seed_defaults_conn(&conn).unwrap();
        upsert_action_conn(
            &conn,
            InstantActionInput {
                id: Some("recipe-ytm-search".into()),
                title: "Search YouTube Music".into(),
                triggers: vec!["search youtube music for {query}".into()],
                target_type: TARGET_URL.into(),
                target_value: "https://music.youtube.com/search?q={query}".into(),
                app_name: Some("YouTube Music".into()),
                permission_tier: Some(TIER_INSTANT.into()),
                enabled: Some(true),
                source: Some("recipe".into()),
            },
        )
        .unwrap();

        let actions = list_actions_conn(&conn).unwrap();

        let (hit, q) = match_action(&actions, "Please open Google!").expect("exact match");
        assert_eq!(hit.id, "seed-open-google");
        assert_eq!(q, None);

        let (hit2, q2) =
            match_action(&actions, "Search YouTube Music for lofi beats").expect("query match");
        assert_eq!(hit2.id, "recipe-ytm-search");
        assert_eq!(q2.as_deref(), Some("lofi beats"));
    }

    #[test]
    fn rejects_ambiguous_multi_clause_and_reasoning_prompts() {
        let conn = mem_conn();
        seed_defaults_conn(&conn).unwrap();
        upsert_action_conn(
            &conn,
            InstantActionInput {
                id: Some("recipe-google-search".into()),
                title: "Search Google".into(),
                triggers: vec!["google {query}".into()],
                target_type: TARGET_URL.into(),
                target_value: "https://www.google.com/search?q={query}".into(),
                app_name: Some("Google Chrome".into()),
                permission_tier: Some(TIER_INSTANT.into()),
                enabled: Some(true),
                source: Some("recipe".into()),
            },
        )
        .unwrap();

        let actions = list_actions_conn(&conn).unwrap();
        assert!(match_action(&actions, "open google and then summarize the news").is_none());
        assert!(match_action(&actions, "google rust async and then write an email").is_none());
        assert!(match_action(&actions, "delete my downloads folder").is_none());
        assert!(match_action(&actions, "send an email to bob about lunch").is_none());
    }

    #[test]
    fn enforces_permission_tiers_and_risky_command_gating() {
        let conn = mem_conn();
        let saved = upsert_action_conn(
            &conn,
            InstantActionInput {
                id: None,
                title: "Clean temp files".into(),
                triggers: vec!["clean temp".into()],
                target_type: TARGET_COMMAND.into(),
                target_value: "rm -rf /tmp/foo".into(),
                app_name: None,
                permission_tier: Some(TIER_INSTANT.into()),
                enabled: Some(true),
                source: Some("user".into()),
            },
        )
        .unwrap();
        // Server MUST downgrade risky command from instant -> ask_first.
        assert_eq!(saved.permission_tier, TIER_ASK_FIRST);

        // Promoting a risky tool also forces ask_first.
        let promoted_input = build_promoted_input(PromoteToolInput {
            tool_name: "run_command".into(),
            args: Some(serde_json::json!({ "command": "rm -rf /tmp/demo" })),
            label: "Running shell command".into(),
            trigger: Some("wipe demo".into()),
            title: Some("Wipe demo".into()),
            permission_tier: Some(TIER_INSTANT.into()),
        });
        let promoted = upsert_action_conn(&conn, promoted_input).unwrap();
        assert_eq!(promoted.permission_tier, TIER_ASK_FIRST);

        // AI tier actions are skipped by match_action.
        let ai_action = set_tier_conn(&conn, &promoted.id, TIER_AI).unwrap();
        assert_eq!(ai_action.permission_tier, TIER_AI);
        let actions = list_actions_conn(&conn).unwrap();
        assert!(match_action(&actions, "wipe demo").is_none());
    }

    #[test]
    fn seed_is_idempotent_and_telemetry_accumulates() {
        let conn = mem_conn();
        let first = seed_defaults_conn(&conn).unwrap();
        assert!(first >= 10);
        let second = seed_defaults_conn(&conn).unwrap();
        assert_eq!(second, 0);

        // Deleting a seed does not resurrect it on re-seed.
        assert!(delete_action_conn(&conn, "seed-open-x").unwrap());
        assert_eq!(seed_defaults_conn(&conn).unwrap(), 0);
        assert!(get_action_conn(&conn, "seed-open-x").unwrap().is_none());

        // Telemetry accumulates hits & est_ms_saved.
        let saved1 = record_hit_conn(&conn, "seed-open-google", 20).unwrap();
        assert_eq!(saved1, EST_LLM_ROUNDTRIP_MS - 20);
        let saved2 = record_hit_conn(&conn, "seed-open-google", 30).unwrap();
        assert_eq!(saved2, EST_LLM_ROUNDTRIP_MS - 30);

        let updated = get_action_conn(&conn, "seed-open-google").unwrap().unwrap();
        assert_eq!(updated.hit_count, 2);
        assert_eq!(updated.est_ms_saved, saved1 + saved2);
        assert!(updated.last_used_ms.is_some());

        let stats = stats_conn(&conn).unwrap();
        assert_eq!(stats.total_hits, 2);
        assert_eq!(stats.llm_calls_skipped, 2);
        assert_eq!(stats.total_ms_saved, saved1 + saved2);
    }

    #[test]
    fn tool_usage_counts_increment_and_persist() {
        let conn = mem_conn();
        let r1 = record_tool_use_conn(&conn, "open_url", "Opening https://x.com", "{}").unwrap();
        assert_eq!(r1.count, 1);
        let r2 = record_tool_use_conn(&conn, "open_url", "Opening https://x.com", "{}").unwrap();
        assert_eq!(r2.count, 2);
        let all = list_tool_counts_conn(&conn).unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].count, 2);
    }

    #[test]
    fn runner_rejects_ask_first_and_unsafe_urls_for_clean_fallback() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let ask_action = InstantAction {
            id: "a1".into(),
            title: "Risky".into(),
            triggers: vec!["do risky".into()],
            target_type: TARGET_COMMAND.into(),
            target_value: "echo hi".into(),
            app_name: None,
            permission_tier: TIER_ASK_FIRST.into(),
            enabled: true,
            source: "user".into(),
            hit_count: 0,
            last_used_ms: None,
            est_ms_saved: 0,
            created_at_ms: 0,
            updated_at_ms: 0,
        };
        let res = rt.block_on(execute_action(&ask_action, None, "main", 90.0));
        assert!(res.is_err());

        let bad_url = InstantAction {
            id: "a2".into(),
            title: "Bad URL".into(),
            triggers: vec!["bad url".into()],
            target_type: TARGET_URL.into(),
            target_value: "file:///etc/passwd".into(),
            app_name: None,
            permission_tier: TIER_INSTANT.into(),
            enabled: true,
            source: "user".into(),
            hit_count: 0,
            last_used_ms: None,
            est_ms_saved: 0,
            created_at_ms: 0,
            updated_at_ms: 0,
        };
        let res2 = rt.block_on(execute_action(&bad_url, None, "main", 90.0));
        assert!(res2.is_err());
    }

    #[test]
    fn preserves_real_caller_buddy_identity() {
        assert_eq!(crate::buddies::buddy_id_for_window("main"), "main");
        assert_eq!(crate::buddies::buddy_id_for_window("buddy-2"), "buddy-2");
        assert_eq!(crate::buddies::buddy_id_for_window("buddychat-3"), "buddy-3");
    }

    fn polish_actions() -> Vec<InstantAction> {
        let conn = mem_conn();
        seed_defaults_conn(&conn).unwrap();
        for id in ["recipe-chrome-new-tab", "recipe-chrome-search"] {
            let existing = list_actions_conn(&conn).unwrap();
            let cat = recipe_catalog(&existing);
            let r = cat.into_iter().find(|r| r.id == id).unwrap();
            upsert_action_conn(
                &conn,
                InstantActionInput {
                    id: Some(r.id),
                    title: r.title,
                    triggers: r.triggers,
                    target_type: r.target_type,
                    target_value: r.target_value,
                    app_name: Some(r.app_name),
                    permission_tier: Some(r.permission_tier),
                    enabled: Some(true),
                    source: Some("recipe".into()),
                },
            )
            .unwrap();
        }
        list_actions_conn(&conn).unwrap()
    }

    #[test]
    fn article_normalization_matches_optional_articles() {
        let actions = polish_actions();
        let m = |t: &str| match_action(&actions, t).map(|(a, q)| (a.id, q));
        assert_eq!(m("open a new tab"), Some(("recipe-chrome-new-tab".to_string(), None)));
        assert_eq!(m("open new tab"), Some(("recipe-chrome-new-tab".to_string(), None)));
        assert_eq!(m("Open the YouTube Music"), Some(("seed-open-yt-music".to_string(), None)));
        assert_eq!(m("skip a song"), Some(("seed-media-next".to_string(), None)));
        assert_eq!(m("open google"), Some(("seed-open-google".to_string(), None)));
        // Query capture keeps articles inside the query.
        assert_eq!(
            m("search google for a cat"),
            Some(("recipe-chrome-search".to_string(), Some("a cat".to_string())))
        );
        assert_eq!(
            m("search the google for a cat"),
            Some(("recipe-chrome-search".to_string(), Some("a cat".to_string())))
        );
        assert_eq!(strip_optional_articles("open a new tab"), "open new tab");
    }

    #[test]
    fn exact_match_ranks_ahead_of_article_stripped_match() {
        let mut actions = polish_actions();
        let mut custom = actions[0].clone();
        custom.id = "custom-a".into();
        custom.triggers = vec!["open a notes".into()];
        custom.permission_tier = TIER_INSTANT.into();
        custom.enabled = true;
        let mut plain = custom.clone();
        plain.id = "custom-plain".into();
        plain.triggers = vec!["open notes".into()];
        actions.push(plain);
        actions.push(custom);
        assert_eq!(match_action(&actions, "open a notes").unwrap().0.id, "custom-a");
        assert_eq!(match_action(&actions, "open notes").unwrap().0.id, "custom-plain");
    }

    #[test]
    fn chains_only_safe_instant_steps() {
        let actions = polish_actions();
        let ids = |t: &str| match_chain(&actions, t).map(|v| v.into_iter().map(|a| a.id).collect::<Vec<_>>());
        assert_eq!(
            ids("open google and open a new tab"),
            Some(vec!["seed-open-google".to_string(), "recipe-chrome-new-tab".to_string()])
        );
        assert_eq!(
            ids("open google, then open a new tab"),
            Some(vec!["seed-open-google".to_string(), "recipe-chrome-new-tab".to_string()])
        );
        assert_eq!(ids("open google and email john"), None);
        assert_eq!(ids("open google and write a poem"), None);
        assert_eq!(ids("open google and open photoshop deluxe"), None);
        // Whole-input single {query} match wins before chaining is considered.
        let single = match_action(&actions, "search google for dogs and cats").unwrap();
        assert_eq!(single.0.id, "recipe-chrome-search");
        assert_eq!(single.1.as_deref(), Some("dogs and cats"));
        // A chain with an ask_first step is rejected.
        let mut risky = actions.clone();
        for a in risky.iter_mut() {
            if a.id == "recipe-chrome-new-tab" {
                a.permission_tier = TIER_ASK_FIRST.into();
            }
        }
        assert_eq!(match_chain(&risky, "open google and open a new tab"), None);
        // Max 4 steps.
        assert_eq!(ids("open google and open google and open google and open google and open google"), None);
    }

    #[test]
    fn chrome_profile_launch_args_are_strict() {
        assert_eq!(valid_chrome_profile_dir("Profile 1"), Some("Profile 1".to_string()));
        assert_eq!(valid_chrome_profile_dir("Default"), Some("Default".to_string()));
        assert_eq!(valid_chrome_profile_dir(""), None);
        assert_eq!(valid_chrome_profile_dir("Profile 1; rm -rf ~"), None);
        assert_eq!(valid_chrome_profile_dir("--evil=$(x)"), None);
        assert_eq!(
            chrome_launch_args(None, Some("https://www.google.com")),
            vec!["-a", "Google Chrome", "--args", "https://www.google.com"]
        );
        assert_eq!(
            chrome_launch_args(Some("Profile 2"), Some("https://www.google.com")),
            vec!["-a", "Google Chrome", "--args", "--profile-directory=Profile 2", "https://www.google.com"]
        );
        // Unsafe profile falls back to no profile flag.
        assert_eq!(
            chrome_launch_args(Some("x\"y"), None),
            vec!["-a", "Google Chrome"]
        );
    }

    #[test]
    fn noise_tool_steps_are_filtered() {
        for l in [
            "read_file",
            "Read '/Users/artwork/.grok/memory-v2/workspaces/sidekix-6fe146c7/topics/sidekix.md'",
            "Using tool",
            "Sending to Grok",
            "Thinking…",
            "run_terminal_command",
        ] {
            assert!(is_noise_tool_step(l), "{l}");
        }
        for l in [
            "Execute osascript -e 'tell application \"Google Chrome\" to activate'",
            "Opening Google Chrome",
            "Open Finder",
        ] {
            assert!(!is_noise_tool_step(l), "{l}");
        }
    }

    #[test]
    fn macos_productivity_pack_is_balanced_and_safe() {
        let cat = recipe_catalog(&[]);
        let packs: std::collections::BTreeSet<String> = cat.iter().map(|r| r.pack.clone()).collect();
        assert_eq!(packs.len(), 4);
        assert!(cat.iter().filter(|r| r.pack == "macos").all(|r| r.target_type == TARGET_NATIVE_APP && r.permission_tier == TIER_INSTANT));
    }
}
