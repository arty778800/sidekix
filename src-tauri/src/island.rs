//! Native macOS Dynamic Island / Notch Companion Strip.
//!
//! Renders inside ONE fixed-size transparent non-activating `NSWindow` (560×340 pt) centered
//! flush against the top edge of the MacBook display notch (or centered top edge on non-notch
//! displays). Uses native `NSEvent::mouseLocation()` polling (~40ms cadence) to drive:
//! - True cursor-proximity auto-drop-down (with dwell + expanded-margin exit hysteresis),
//!   working even when Sidekix is unfocused and `setIgnoresMouseEvents` is `true`.
//! - Per-region click-through so 100% of menu bar clicks pass through outside the active capsule.
//! - Live `ActiveBuddy` registry so every working Sidekix (main + Desktop Crew buddies, voice,
//!   SuperGrok CLI / ACP, tools, approvals, questions) hops into the Dynamic Island in real time.
//! - Cursor-tracking eyes, click-outside collapse, drag-to-notch file drop, trackpad haptics,
//!   and real macOS Now Playing detection (Music, Spotify, Chrome YouTube Music).
//!
//! Clicking an approval indicator or buddy card ONLY opens and focuses Sidekix so the user
//! decides Allow/Deny themselves — never auto-approves.

use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

pub const ISLAND_LABEL: &str = "island";

/// Fixed logical canvas size (points) for the transparent island window.
/// Generous padding left/right/bottom ensures the roomy drop-down shelf, active buddy stage,
/// spring overshoot, concave bezel ears, and soft macOS drop shadows never clip.
pub const CANVAS_WIDTH: f64 = 560.0;
pub const CANVAS_HEIGHT: f64 = 388.0;

/// Cursor-proximity geometry & timing constants (logical points / milliseconds).
pub const PROXIMITY_X_MARGIN: f64 = 56.0;
pub const PROXIMITY_Y_BELOW_NOTCH: f64 = 26.0;
pub const PROXIMITY_DWELL_MS: u64 = 110;
pub const EXPANDED_EXIT_MARGIN: f64 = 24.0;
pub const EXPANDED_EXIT_DELAY_MS: u64 = 300;
pub const COLLAPSE_COOLDOWN_MS: u64 = 650;

/// Auto-expiry durations for terminal buddy phases and automatic peek strip.
pub const DONE_EXPIRY_MS: u64 = 4_500;
pub const ERROR_EXPIRY_MS: u64 = 6_000;
pub const STALE_ACTIVE_EXPIRY_MS: u64 = 600_000;
/// Safety watchdog: a buddy still showing a session start-up status ("Starting SuperGrok CLI
/// session…") with no follow-up update for this long is dropped, so warm-up can never pin it.
pub const WARMUP_STALE_EXPIRY_MS: u64 = 90_000;
/// Safety watchdog: a buddy waiting on the user's approval / answer with no update for this long
/// is dropped (approvals auto-deny after 30 s, so this only catches orphaned entries).
pub const STALE_WAITING_EXPIRY_MS: u64 = 300_000;
pub const PEEK_DURATION_MS: u64 = 3_500;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotchGeometry {
    pub has_notch: bool,
    pub screen_x: f64,
    pub screen_y: f64,
    pub screen_width: f64,
    pub screen_height: f64,
    pub scale_factor: f64,
    pub notch_x: f64,
    pub notch_width: f64,
    pub notch_height: f64,
    pub canvas_width: f64,
    pub canvas_height: f64,
}

impl Default for NotchGeometry {
    fn default() -> Self {
        Self {
            has_notch: false,
            screen_x: 0.0,
            screen_y: 0.0,
            screen_width: 1440.0,
            screen_height: 900.0,
            scale_factor: 2.0,
            notch_x: (1440.0 - 186.0) / 2.0,
            notch_width: 186.0,
            notch_height: 30.0,
            canvas_width: CANVAS_WIDTH,
            canvas_height: CANVAS_HEIGHT,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct IslandMedia {
    pub source: String,
    pub title: String,
    pub artist: String,
    pub playing: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct IslandBuddyMeta {
    pub id: String,
    pub name: String,
    pub skin: String,
    pub color: String,
}

impl Default for IslandBuddyMeta {
    fn default() -> Self {
        Self {
            id: "main".into(),
            name: "Grok".into(),
            skin: "inok-coral".into(),
            color: "#ff5c47".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct IslandBuddy {
    pub id: String,
    pub name: String,
    pub skin: String,
    pub color: String,
    /// "listening" | "transcribing" | "thinking" | "working" | "tool" | "speaking" | "waiting_approval" | "question" | "done" | "error"
    pub phase: String,
    pub status_text: String,
    pub started_at_ms: u64,
    pub updated_at_ms: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IslandBuddyEvent {
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub skin: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    /// "idle" clears this buddy; any active phase sets/updates it.
    pub phase: String,
    #[serde(default)]
    pub status_text: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HitRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IslandState {
    pub status: String,
    pub approvals: u32,
    pub questions: u32,
    pub unread: u32,
    pub failed: bool,
    pub working: bool,
    pub working_since_ms: Option<u64>,
    pub preview: String,
    pub expanded: bool,
    pub hover_expanded: bool,
    pub peek_active: bool,
    pub enabled: bool,
    pub idle_mode: String,
    pub media: Option<IslandMedia>,
    pub active_buddies: Vec<IslandBuddy>,
    pub primary_buddy: IslandBuddyMeta,
}

impl Default for IslandState {
    fn default() -> Self {
        Self {
            status: "idle".into(),
            approvals: 0,
            questions: 0,
            unread: 0,
            failed: false,
            working: false,
            working_since_ms: None,
            preview: String::new(),
            expanded: false,
            hover_expanded: false,
            peek_active: false,
            enabled: cfg!(target_os = "macos"),
            idle_mode: "notch".into(),
            media: None,
            active_buddies: Vec::new(),
            primary_buddy: IslandBuddyMeta::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IslandSnapshot {
    pub state: IslandState,
    pub geometry: NotchGeometry,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IslandAttentionUpdate {
    #[serde(default)]
    pub approvals: u32,
    #[serde(default)]
    pub questions: u32,
    #[serde(default)]
    pub unread: u32,
    #[serde(default)]
    pub failed: bool,
    #[serde(default)]
    pub working: bool,
    #[serde(default)]
    pub preview: String,
}

struct Store {
    state: IslandState,
    geometry: NotchGeometry,
    /// Exact active capsule bounds reported by the webview (canvas-local logical points).
    hit_rect: Option<HitRect>,
    /// True while search input is focused/non-empty or user is dragging files onto the notch.
    pinned: bool,
    /// True when the user explicitly clicked the notch open (won't auto-collapse on hover exit).
    click_expanded: bool,
    /// Brief cooldown after manual collapse so cursor sitting inside notch doesn't re-open instantly.
    collapse_cooldown_until: Option<Instant>,
    /// Deadline for the brief automatic peek strip below the notch.
    peek_until: Option<Instant>,
}

impl Default for Store {
    fn default() -> Self {
        Self {
            state: IslandState::default(),
            geometry: NotchGeometry::default(),
            hit_rect: None,
            pinned: false,
            click_expanded: false,
            collapse_cooldown_until: None,
            peek_until: None,
        }
    }
}

static STORE: LazyLock<Mutex<Store>> = LazyLock::new(|| Mutex::new(Store::default()));
static BACKGROUND_STARTED: AtomicBool = AtomicBool::new(false);
static IPC_GET_STATE_LOGGED: AtomicBool = AtomicBool::new(false);
static IPC_HIT_RECT_LOGGED: AtomicBool = AtomicBool::new(false);

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn island_log_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    let dir = PathBuf::from(home)
        .join("Library")
        .join("Application Support")
        .join("com.sidekix.app");
    let _ = std::fs::create_dir_all(&dir);
    Some(dir.join("island.log"))
}

fn log_island_line(msg: &str) {
    let redacted = crate::redact::redact_str(msg);
    eprintln!("sidekix island: {redacted}");
    if let Some(path) = island_log_path() {
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let _ = writeln!(f, "[{}] {redacted}", now_ms());
        }
    }
}

/// Redact secrets, collapse whitespace/newlines, and clamp length for island display.
pub fn sanitize_status_text(raw: &str) -> String {
    let redacted = crate::redact::redact_str(raw);
    let collapsed = redacted.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = collapsed.trim();
    if trimmed.chars().count() <= 72 {
        trimmed.to_string()
    } else {
        let mut s: String = trimmed.chars().take(71).collect();
        s.push('…');
        s
    }
}

/// Map a real Sidekix character skin id to its display name and signature hex color.
pub fn skin_default_meta(skin: &str, grokbot_color: Option<&str>) -> (String, String) {
    let custom_grok = grokbot_color
        .map(|s| s.trim())
        .filter(|s| s.starts_with('#') && (s.len() == 4 || s.len() == 7))
        .unwrap_or("#10b981")
        .to_string();
    match skin.trim() {
        "inok-coral" => ("Grok".into(), "#ff5c47".into()),
        "inok-blue" => ("Inok Blue".into(), "#3b82f6".into()),
        "inok-purple" => ("Inok Purple".into(), "#9b6bff".into()),
        "inok" => ("Inok".into(), "#f4f4f6".into()),
        "grok-white" => ("Grok White".into(), "#f4f4f6".into()),
        "grok-bot" => ("Grok".into(), custom_grok),
        "grok-green" => ("Grok Green".into(), "#10b981".into()),
        "grok-blue" => ("Grok Blue".into(), "#38bdf8".into()),
        "grok-orange" => ("Grok Orange".into(), "#f97316".into()),
        "grok-pink" => ("Grok Pink".into(), "#f472b6".into()),
        "grok-purple" => ("Grok Purple".into(), "#a855f7".into()),
        // Tama's real art is a soft light-blue fluffy orb (was a yellow #fbbf24 fallback).
        "tama" => ("Tama".into(), "#a9d4f5".into()),
        "visi" => ("Visi".into(), "#4f7fe8".into()),
        "tension" => ("Tension".into(), "#8cc63f".into()),
        "wink-beats" => ("Wink".into(), "#f472b6".into()),
        "wink-cat" => ("Wink".into(), "#fb923c".into()),
        "wink-crown" => ("Crown".into(), "#3b6fe0".into()),
        "fluffy" => ("Fluffy".into(), "#e879f9".into()),
        "cat-obsidian" => ("Obsidian Cat".into(), "#e9b53a".into()),
        "cat-tabby" => ("Ginger Cat".into(), "#f97316".into()),
        _ => ("Sidekix".into(), "#ff5c47".into()),
    }
}

fn resolve_buddy_meta(
    app: &AppHandle,
    id: &str,
    name_opt: Option<&str>,
    skin_opt: Option<&str>,
    color_opt: Option<&str>,
) -> IslandBuddyMeta {
    let settings = crate::settings::load(app).ok().map(|s| s.normalized());
    let skin = skin_opt
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| {
            if id != "main" {
                crate::buddies::skin_for(id)
            } else {
                None
            }
        })
        .or_else(|| settings.as_ref().map(|s| s.skin.clone()).filter(|s| !s.is_empty()))
        .unwrap_or_else(|| "inok-coral".into());

    let grokbot_color = settings.as_ref().map(|s| s.grokbot_color.as_str());
    let (default_name, default_color) = skin_default_meta(&skin, grokbot_color);

    let name = name_opt
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| sanitize_status_text(s))
        .unwrap_or(default_name);
    let color = color_opt
        .map(str::trim)
        .filter(|s| s.starts_with('#') && (s.len() == 4 || s.len() == 7))
        .map(ToOwned::to_owned)
        .unwrap_or(default_color);

    IslandBuddyMeta {
        id: id.to_string(),
        name,
        skin,
        color,
    }
}

pub fn is_active_work_phase(phase: &str) -> bool {
    matches!(
        phase,
        "listening" | "transcribing" | "thinking" | "working" | "tool" | "speaking"
    )
}

pub fn is_notable_peek_phase(phase: &str) -> bool {
    matches!(
        phase,
        "listening"
            | "transcribing"
            | "thinking"
            | "tool"
            | "waiting_approval"
            | "question"
            | "done"
            | "error"
    )
}

/// Pure helper: insert or update a buddy in the active list, keeping most-recently-updated first.
pub fn upsert_buddy_in_list(buddies: &mut Vec<IslandBuddy>, incoming: IslandBuddy) {
    if let Some(existing) = buddies.iter_mut().find(|b| b.id == incoming.id) {
        let keep_start = is_active_work_phase(&existing.phase) && is_active_work_phase(&incoming.phase);
        let started_at_ms = if keep_start {
            existing.started_at_ms
        } else {
            incoming.started_at_ms
        };
        *existing = IslandBuddy {
            started_at_ms,
            ..incoming
        };
    } else {
        buddies.push(incoming);
    }
    buddies.sort_by(|a, b| b.updated_at_ms.cmp(&a.updated_at_ms));
    if buddies.len() > 8 {
        buddies.truncate(8);
    }
}

/// True for CLI session start-up statuses such as "Starting SuperGrok CLI session…".
pub fn is_warmup_status(text: &str) -> bool {
    let t = text.trim().to_lowercase();
    t.starts_with("starting ") && t.contains("session")
}

/// Pure helper: prune expired terminal ("done", "error") or stale buddy entries.
/// Returns true if any entry was removed.
pub fn prune_expired_buddies(buddies: &mut Vec<IslandBuddy>, now: u64) -> bool {
    let before = buddies.len();
    buddies.retain(|b| {
        let age = now.saturating_sub(b.updated_at_ms);
        match b.phase.as_str() {
            "done" => age < DONE_EXPIRY_MS,
            "error" => age < ERROR_EXPIRY_MS,
            "waiting_approval" | "question" => age < STALE_WAITING_EXPIRY_MS,
            _ if is_warmup_status(&b.status_text) => age < WARMUP_STALE_EXPIRY_MS,
            _ => age < STALE_ACTIVE_EXPIRY_MS,
        }
    });
    buddies.len() != before
}

pub fn derive_status_from_state(state: &IslandState) -> &'static str {
    let buddy_approval = state
        .active_buddies
        .iter()
        .any(|b| b.phase == "waiting_approval");
    let buddy_question = state.active_buddies.iter().any(|b| b.phase == "question");
    let buddy_error = state.active_buddies.iter().any(|b| b.phase == "error");
    let buddy_working = state
        .active_buddies
        .iter()
        .any(|b| is_active_work_phase(&b.phase));
    let buddy_done = state.active_buddies.iter().any(|b| b.phase == "done");

    if state.approvals > 0 || buddy_approval {
        "approval"
    } else if state.questions > 0 || buddy_question {
        "question"
    } else if state.failed || buddy_error {
        "failed"
    } else if state.working || buddy_working {
        "working"
    } else if buddy_done {
        "done"
    } else if state.unread > 0 {
        "unread"
    } else {
        "idle"
    }
}

fn recompute_derived_fields(state: &mut IslandState) {
    let any_working = state.working
        || state
            .active_buddies
            .iter()
            .any(|b| is_active_work_phase(&b.phase));

    if any_working {
        if state.working_since_ms.is_none() {
            let earliest = state
                .active_buddies
                .iter()
                .filter(|b| is_active_work_phase(&b.phase))
                .map(|b| b.started_at_ms)
                .min()
                .unwrap_or_else(now_ms);
            state.working_since_ms = Some(earliest);
        }
    } else {
        state.working_since_ms = None;
    }

    state.status = derive_status_from_state(state).to_string();
}

/// Pure helper: compute fallback capsule dimensions (logical points) when the webview has not
/// yet reported its exact DOM HitRect.
pub fn compute_capsule_size(state: &IslandState, geom: &NotchGeometry) -> (f64, f64) {
    let media_playing = state.media.as_ref().map(|m| m.playing).unwrap_or(false);
    if state.expanded {
        let base_h: f64 = if geom.has_notch {
            geom.notch_height + 148.0
        } else {
            160.0
        };
        let buddy_extra = if state.active_buddies.is_empty() {
            0.0
        } else {
            (state.active_buddies.len().min(3) as f64) * 34.0
        };
        let media_extra = if state.media.is_some() { 52.0 } else { 0.0 };
        let h = (base_h + buddy_extra + media_extra).min(CANVAS_HEIGHT - 24.0);
        return (448.0, h);
    }

    let extra_buddies = state.active_buddies.len().saturating_sub(1).min(2) as f64;
    let peek_extra = if state.peek_active && !state.active_buddies.is_empty() {
        36.0
    } else {
        0.0
    };

    if geom.has_notch {
        match state.status.as_str() {
            "approval" | "question" | "failed" | "unread" => (
                (geom.notch_width + 152.0 + extra_buddies * 18.0).clamp(316.0, 444.0),
                geom.notch_height + peek_extra,
            ),
            "working" | "done" => (
                (geom.notch_width + 136.0 + extra_buddies * 20.0).clamp(300.0, 440.0),
                geom.notch_height + peek_extra,
            ),
            _ if media_playing => (
                (geom.notch_width + 124.0).clamp(284.0, 400.0),
                geom.notch_height,
            ),
            _ => (
                (geom.notch_width + 62.0).clamp(224.0, 304.0),
                geom.notch_height,
            ),
        }
    } else {
        match state.status.as_str() {
            "approval" | "question" | "failed" | "unread" => (300.0, 34.0 + peek_extra),
            "working" | "done" => (284.0 + extra_buddies * 18.0, 34.0 + peek_extra),
            _ if media_playing => (244.0, 30.0),
            _ => (190.0, 30.0),
        }
    }
}

/// Gap between the bottom of the notch (or a 32 pt top band) and the floating pill.
pub const FLOAT_GAP: f64 = 11.0;

/// Canvas-local y of the floating pill's top edge, just below the notch.
pub fn floating_pill_top(geom: &NotchGeometry) -> f64 {
    let band = if geom.has_notch { geom.notch_height } else { 32.0 };
    band + FLOAT_GAP
}

pub fn compute_default_hit_rect(state: &IslandState, geom: &NotchGeometry) -> HitRect {
    let (w, h) = compute_capsule_size(state, geom);
    let y = floating_pill_top(geom);
    HitRect {
        x: ((CANVAS_WIDTH - w) / 2.0).round(),
        y,
        width: w,
        height: h,
    }
}

/// Pure helper: compute fixed canvas origin (AppKit bottom-left) for the 560×340 transparent window.
pub fn compute_canvas_origin(geom: &NotchGeometry) -> (f64, f64) {
    let center_x = geom.notch_x + geom.notch_width / 2.0;
    let x = (center_x - CANVAS_WIDTH / 2.0).round();
    let y = (geom.screen_y + geom.screen_height - CANVAS_HEIGHT).round();
    (x, y)
}

/// Pure helper: test whether an AppKit screen point (bottom-left origin) lies inside the active
/// capsule rect (canvas-local top-left origin) with optional padding.
pub fn hit_rect_contains_screen_point(
    geom: &NotchGeometry,
    rect: HitRect,
    mouse_x: f64,
    mouse_y: f64,
    pad: f64,
) -> bool {
    let (canvas_left, _) = compute_canvas_origin(geom);
    let canvas_top = geom.screen_y + geom.screen_height;
    let local_x = mouse_x - canvas_left;
    let local_y = canvas_top - mouse_y;
    local_x >= rect.x - pad
        && local_x <= rect.x + rect.width + pad
        && local_y >= rect.y - pad
        && local_y <= rect.y + rect.height + pad
}

/// Pure helper: test whether an AppKit screen point (bottom-left origin) lies inside the
/// generous cursor-proximity drop-down entry zone around the hardware notch.
///
/// Entry zone:
/// - `x` in `[notch_x - 56, notch_x + notch_width + 56]`
/// - distance down from top edge in `[-4, notch_height + 26]`
pub fn is_in_proximity_entry_zone(geom: &NotchGeometry, mouse_x: f64, mouse_y: f64) -> bool {
    let screen_top = geom.screen_y + geom.screen_height;
    let dist_from_top = screen_top - mouse_y;
    mouse_x >= geom.notch_x - PROXIMITY_X_MARGIN
        && mouse_x <= geom.notch_x + geom.notch_width + PROXIMITY_X_MARGIN
        && dist_from_top >= -4.0
        && dist_from_top <= geom.notch_height + PROXIMITY_Y_BELOW_NOTCH
}

/// Pure helper: test whether an AppKit screen point stays inside the expanded drop-down
/// keep-open zone (active expanded rect + 24pt hysteresis margin, OR top proximity zone).
pub fn is_in_expanded_keep_zone(
    geom: &NotchGeometry,
    rect: HitRect,
    mouse_x: f64,
    mouse_y: f64,
) -> bool {
    hit_rect_contains_screen_point(geom, rect, mouse_x, mouse_y, EXPANDED_EXIT_MARGIN)
        || is_in_proximity_entry_zone(geom, mouse_x, mouse_y)
}

/// Floating pill is shown only while Sidekix is active. Passive media playback does not
/// reveal it (Halo owns music on the notch). Idle hover on the notch never shows it.
pub fn should_be_visible(state: &IslandState) -> bool {
    if !state.enabled {
        return false;
    }
    if state.expanded || state.hover_expanded {
        return true;
    }
    if state.status != "idle" || state.working || !state.active_buddies.is_empty() {
        return true;
    }
    false
}

/// Parse JSON emitted by our read-only macOS Now Playing AppleScript probe.
pub fn parse_media_json(raw: &str) -> Option<IslandMedia> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "NONE" || !trimmed.starts_with('{') {
        return None;
    }
    let val: serde_json::Value = serde_json::from_str(trimmed).ok()?;
    let title = val.get("title")?.as_str()?.trim().to_string();
    if title.is_empty() {
        return None;
    }
    let source = val
        .get("source")
        .and_then(|v| v.as_str())
        .unwrap_or("Media")
        .trim()
        .to_string();
    let artist = val
        .get("artist")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let playing = val
        .get("playing")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    Some(IslandMedia {
        source,
        title: title.chars().take(120).collect(),
        artist: artist.chars().take(120).collect(),
        playing,
    })
}

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use objc2::MainThreadMarker;
    use objc2_app_kit::{
        NSColor, NSEvent, NSHapticFeedbackManager, NSHapticFeedbackPattern,
        NSHapticFeedbackPerformanceTime, NSHapticFeedbackPerformer, NSScreen, NSWindow,
        NSWindowCollectionBehavior,
    };
    use objc2_foundation::{NSPoint, NSRect, NSSize};
    use std::process::{Command, Stdio};

    const NS_STATUS_WINDOW_LEVEL: isize = 25;

    /// Must be called on the macOS main thread.
    pub fn detect_geometry_main(mtm: MainThreadMarker) -> NotchGeometry {
        let screen = NSScreen::mainScreen(mtm)
            .or_else(|| NSScreen::screens(mtm).firstObject());
        let Some(screen) = screen else {
            return NotchGeometry::default();
        };

        let frame = screen.frame();
        let scale = screen.backingScaleFactor();
        let insets = screen.safeAreaInsets();
        let left_aux = screen.auxiliaryTopLeftArea();
        let right_aux = screen.auxiliaryTopRightArea();

        let safe_top = insets.top;
        let has_notch = safe_top > 0.0 && left_aux.size.width > 0.0 && right_aux.size.width > 0.0;

        let (notch_x, notch_width, notch_height) = if has_notch {
            let nx = left_aux.origin.x + left_aux.size.width;
            let nw = (right_aux.origin.x - nx).clamp(120.0, 320.0);
            let nh = safe_top.clamp(24.0, 48.0);
            (nx, nw, nh)
        } else {
            let nw = 186.0;
            let nh = 30.0;
            let nx = frame.origin.x + (frame.size.width - nw) / 2.0;
            (nx, nw, nh)
        };

        NotchGeometry {
            has_notch,
            screen_x: frame.origin.x,
            screen_y: frame.origin.y,
            screen_width: frame.size.width,
            screen_height: frame.size.height,
            scale_factor: scale,
            notch_x,
            notch_width,
            notch_height,
            canvas_width: CANVAS_WIDTH,
            canvas_height: CANVAS_HEIGHT,
        }
    }

    /// Configure the fixed-size 560×340 transparent NSWindow on the main thread.
    /// Never resizes during expand/collapse — only places the fixed transparent canvas.
    pub fn configure_canvas_window(
        window: &WebviewWindow,
        enabled: bool,
        geom: &NotchGeometry,
        place_frame: bool,
    ) {
        let Ok(raw) = window.ns_window() else { return };
        if raw.is_null() {
            return;
        }
        // SAFETY: Tauri guarantees `ns_window()` returns a valid `NSWindow*` for this window,
        // and we invoke this inside `app.run_on_main_thread`.
        let ns_win: &NSWindow = unsafe { &*(raw as *const NSWindow) };

        ns_win.setLevel(NS_STATUS_WINDOW_LEVEL);
        ns_win.setHasShadow(false);
        ns_win.setOpaque(false);
        ns_win.setBackgroundColor(Some(&NSColor::clearColor()));
        ns_win.setHidesOnDeactivate(false);
        ns_win.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );

        if !enabled {
            ns_win.setIgnoresMouseEvents(true);
            let _ = window.hide();
            return;
        }

        if place_frame {
            let (x, y) = compute_canvas_origin(geom);
            let rect = NSRect::new(NSPoint::new(x, y), NSSize::new(CANVAS_WIDTH, CANVAS_HEIGHT));
            ns_win.setFrame_display(rect, true);
        }

        let _ = window.show();
        ns_win.orderFrontRegardless();
    }

    pub fn set_ignores_mouse_main(window: &WebviewWindow, ignores: bool) {
        let Ok(raw) = window.ns_window() else { return };
        if raw.is_null() {
            return;
        }
        let ns_win: &NSWindow = unsafe { &*(raw as *const NSWindow) };
        ns_win.setIgnoresMouseEvents(ignores);
    }

    pub fn mouse_state() -> (f64, f64, usize) {
        let pt = NSEvent::mouseLocation();
        let btns = NSEvent::pressedMouseButtons();
        (pt.x, pt.y, btns)
    }

    pub fn perform_haptic_main(pattern: &str) {
        let pat = match pattern {
            "alignment" => NSHapticFeedbackPattern::Alignment,
            "level" => NSHapticFeedbackPattern::LevelChange,
            _ => NSHapticFeedbackPattern::Generic,
        };
        let performer = NSHapticFeedbackManager::defaultPerformer();
        performer.performFeedbackPattern_performanceTime(
            pat,
            NSHapticFeedbackPerformanceTime::Default,
        );
    }

    fn run_osascript_with_timeout(script: &str, timeout: Duration) -> Option<String> {
        let mut child = Command::new("osascript")
            .arg("-e")
            .arg(script)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;

        let deadline = Instant::now() + timeout;
        loop {
            match child.try_wait() {
                Ok(Some(_)) => {
                    let out = child.wait_with_output().ok()?;
                    return Some(String::from_utf8_lossy(&out.stdout).trim().to_string());
                }
                Ok(None) => {
                    if Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        return None;
                    }
                    std::thread::sleep(Duration::from_millis(30));
                }
                Err(_) => return None,
            }
        }
    }

    /// Read-only real macOS Now Playing probe (Music.app, Spotify.app, Chrome YouTube Music).
    /// Each app is probed independently so an uninstalled app (e.g. Spotify) never breaks
    /// AppleScript compilation for installed apps. Never launches any app and never invents tracks.
    pub fn poll_now_playing() -> Option<IslandMedia> {
        let mut paused_candidate: Option<IslandMedia> = None;

        // 1. Apple Music (built-in on macOS)
        let music_script = r#"
on jsonEscape(s)
    set s to s as text
    set AppleScript's text item delimiters to "\"
    set parts to text items of s
    set AppleScript's text item delimiters to "\\"
    set s to parts as text
    set AppleScript's text item delimiters to """
    set parts to text items of s
    set AppleScript's text item delimiters to "\""
    set s to parts as text
    set AppleScript's text item delimiters to ""
    return s
end jsonEscape
if application "Music" is running then
    try
        tell application "Music"
            set st to player state as text
            if st is "playing" or st is "paused" then
                set isPlay to "false"
                if st is "playing" then set isPlay to "true"
                return "{"source":"Music","title":"" & my jsonEscape(name of current track) & "","artist":"" & my jsonEscape(artist of current track) & "","playing":" & isPlay & "}"
            end if
        end tell
    end try
end if
return "NONE"
"#;
        if let Some(out) = run_osascript_with_timeout(music_script, Duration::from_millis(900)) {
            if let Some(m) = parse_media_json(&out) {
                if m.playing {
                    return Some(m);
                }
                paused_candidate = Some(m);
            }
        }

        // 2. Spotify (only if installed on disk so osascript never fails dictionary lookup)
        if std::path::Path::new("/Applications/Spotify.app").exists() {
            let spotify_script = r#"
on jsonEscape(s)
    set s to s as text
    set AppleScript's text item delimiters to "\"
    set parts to text items of s
    set AppleScript's text item delimiters to "\\"
    set s to parts as text
    set AppleScript's text item delimiters to """
    set parts to text items of s
    set AppleScript's text item delimiters to "\""
    set s to parts as text
    set AppleScript's text item delimiters to ""
    return s
end jsonEscape
if application "Spotify" is running then
    try
        tell application "Spotify"
            set st to player state as text
            if st is "playing" or st is "paused" then
                set isPlay to "false"
                if st is "playing" then set isPlay to "true"
                return "{"source":"Spotify","title":"" & my jsonEscape(name of current track) & "","artist":"" & my jsonEscape(artist of current track) & "","playing":" & isPlay & "}"
            end if
        end tell
    end try
end if
return "NONE"
"#;
            if let Some(out) = run_osascript_with_timeout(spotify_script, Duration::from_millis(900)) {
                if let Some(m) = parse_media_json(&out) {
                    if m.playing {
                        return Some(m);
                    }
                    if paused_candidate.is_none() {
                        paused_candidate = Some(m);
                    }
                }
            }
        }

        // 3. Google Chrome YouTube Music tab
        if std::path::Path::new("/Applications/Google Chrome.app").exists() {
            let chrome_script = r#"
if application "Google Chrome" is running then
    try
        tell application "Google Chrome"
            set pausedRes to "NONE"
            repeat with w in windows
                repeat with t in tabs of w
                    if URL of t contains "music.youtube.com" then
                        set res to "NONE"
                        try
                            set res to execute t javascript "(function(){var bar=document.querySelector('ytmusic-player-bar');var title=(bar&&bar.querySelector('.title')&&bar.querySelector('.title').textContent||'').trim();var byline=(bar&&bar.querySelector('.byline')&&bar.querySelector('.byline').textContent||'').trim();var btn=bar&&bar.querySelector('#play-pause-button');var lbl=(btn&&(btn.getAttribute('title')||btn.getAttribute('aria-label'))||'').toLowerCase();var playing=lbl.indexOf('pause')!==-1;if(!title&&navigator.mediaSession&&navigator.mediaSession.metadata){title=navigator.mediaSession.metadata.title||'';byline=navigator.mediaSession.metadata.artist||'';}if(!title)return 'NONE';return JSON.stringify({source:'YouTube Music',title:title,artist:byline,playing:playing});})()"
                        on error
                            set tabTitle to title of t
                            if tabTitle is not "" and tabTitle is not "YouTube Music" then
                                if tabTitle ends with " - YouTube Music" then
                                    set tabTitle to text 1 thru -17 of tabTitle
                                end if
                                set res to "{"source":"YouTube Music","title":"" & tabTitle & "","artist":"","playing":false}"
                            end if
                        end try
                        if res is not "NONE" and res is not "" then
                            if res contains ""playing":true" then return res
                            if pausedRes is "NONE" then set pausedRes to res
                        end if
                    end if
                end repeat
            end repeat
            return pausedRes
        end tell
    end try
end if
return "NONE"
"#;
            let _ = chrome_script;
            if let Some(out) = crate::chrome_user::yt_music_media_json() {
                if let Some(m) = parse_media_json(&out) {
                    if m.playing {
                        return Some(m);
                    }
                    if paused_candidate.is_none() {
                        paused_candidate = Some(m);
                    }
                }
            }
        }
        paused_candidate
    }

    pub fn send_media_command(source: &str, action: &str) {
        if source == "YouTube Music" {
            let _ = crate::chrome_user::yt_music_command(action);
            return;
        }
        let script = match (source, action) {
            ("Music", "prev") => r#"if application "Music" is running then tell application "Music" to previous track"#,
            ("Music", "next") => r#"if application "Music" is running then tell application "Music" to next track"#,
            ("Music", "toggle") => r#"if application "Music" is running then tell application "Music" to playpause"#,
            ("Spotify", "prev") => r#"if application "Spotify" is running then tell application "Spotify" to previous track"#,
            ("Spotify", "next") => r#"if application "Spotify" is running then tell application "Spotify" to next track"#,
            ("Spotify", "toggle") => r#"if application "Spotify" is running then tell application "Spotify" to playpause"#,
            ("YouTube Music", "prev") => r#"
if application "Google Chrome" is running then
    tell application "Google Chrome"
        repeat with w in windows
            repeat with t in tabs of w
                if URL of t contains "music.youtube.com" then
                    execute t javascript "var b=document.querySelector('ytmusic-player-bar .previous-button'); if(b) b.click();"
                    return
                end if
            end repeat
        end repeat
    end tell
end if"#,
            ("YouTube Music", "next") => r#"
if application "Google Chrome" is running then
    tell application "Google Chrome"
        repeat with w in windows
            repeat with t in tabs of w
                if URL of t contains "music.youtube.com" then
                    execute t javascript "var b=document.querySelector('ytmusic-player-bar .next-button'); if(b) b.click();"
                    return
                end if
            end repeat
        end repeat
    end tell
end if"#,
            ("YouTube Music", "toggle") => r#"
if application "Google Chrome" is running then
    tell application "Google Chrome"
        repeat with w in windows
            repeat with t in tabs of w
                if URL of t contains "music.youtube.com" then
                    execute t javascript "var b=document.querySelector('ytmusic-player-bar #play-pause-button'); if(b) b.click();"
                    return
                end if
            end repeat
        end repeat
    end tell
end if"#,
            _ => return,
        };
        let _ = run_osascript_with_timeout(script, Duration::from_millis(1600));
    }
}

pub fn trigger_haptic(app: &AppHandle, pattern: &str) {
    #[cfg(target_os = "macos")]
    {
        let pat = pattern.to_string();
        let _ = app.run_on_main_thread(move || {
            mac::perform_haptic_main(&pat);
        });
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, pattern);
    }
}

fn ensure_window(app: &AppHandle) -> Option<WebviewWindow> {
    if let Some(w) = app.get_webview_window(ISLAND_LABEL) {
        return Some(w);
    }
    #[cfg(target_os = "macos")]
    {
        match WebviewWindowBuilder::new(app, ISLAND_LABEL, WebviewUrl::default())
            .title("Sidekix Island")
            .inner_size(CANVAS_WIDTH, CANVAS_HEIGHT)
            .decorations(false)
            .transparent(true)
            .always_on_top(true)
            .resizable(false)
            .skip_taskbar(true)
            .shadow(false)
            .focused(false)
            .visible(false)
            .accept_first_mouse(true)
            .build()
        {
            Ok(win) => Some(win),
            Err(err) => {
                log_island_line(&format!("failed to create window: {err}"));
                None
            }
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = app;
        None
    }
}

fn sync_window_and_emit(app: &AppHandle, remeasure: bool) {
    #[cfg(target_os = "macos")]
    {
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            let geom_opt = if remeasure {
                objc2::MainThreadMarker::new().map(|mtm| {
                    let g = mac::detect_geometry_main(mtm);
                    log_island_line(&format!(
                        "geometry has_notch={} notch={:.0}x{:.0}pt screen={:.0}x{:.0}pt @{:.1}x canvas={:.0}x{:.0}pt",
                        g.has_notch,
                        g.notch_width,
                        g.notch_height,
                        g.screen_width,
                        g.screen_height,
                        g.scale_factor,
                        g.canvas_width,
                        g.canvas_height
                    ));
                    g
                })
            } else {
                None
            };

            let (snap, enabled) = {
                let mut guard = STORE.lock().expect("island store");
                if let Some(g) = geom_opt {
                    guard.geometry = g;
                }
                let enabled = guard.state.enabled;
                let snap = IslandSnapshot {
                    state: guard.state.clone(),
                    geometry: guard.geometry.clone(),
                };
                (snap, enabled)
            };

            if enabled {
                if let Some(win) = ensure_window(&handle) {
                    mac::configure_canvas_window(&win, true, &snap.geometry, remeasure);
                }
            } else if let Some(win) = handle.get_webview_window(ISLAND_LABEL) {
                mac::configure_canvas_window(&win, false, &snap.geometry, false);
            }

            let _ = handle.emit_to(ISLAND_LABEL, "island-state", &snap);
        });
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, remeasure);
    }
}

#[cfg(target_os = "macos")]
fn spawn_background_loops(app: AppHandle) {
    if BACKGROUND_STARTED.swap(true, Ordering::SeqCst) {
        return;
    }

    // 1. Native macOS cursor-proximity drop-down + per-region click-through + cursor-tracking
    //    eyes + buddy/peek auto-expiry + click-outside collapse (~40ms cadence).
    let ptr_app = app.clone();
    std::thread::spawn(move || {
        let mut last_ignores: Option<bool> = None;
        let mut prev_buttons: usize = 0;
        let mut last_dx: f64 = 0.0;
        let mut last_dy: f64 = 0.0;
        let mut eyes_centered = true;
        let mut entry_since: Option<Instant> = None;
        let mut exit_since: Option<Instant> = None;

        loop {
            std::thread::sleep(Duration::from_millis(40));

            let now_inst = Instant::now();
            let now_epoch = now_ms();

            // Prune expired terminal buddies ("done" / "error") and automatic peek strip.
            let mut state_changed = false;
            let snapshot = {
                let Ok(mut g) = STORE.lock() else { continue };
                if !g.state.enabled {
                    None
                } else {
                    let before_len = g.state.active_buddies.len();
                    if prune_expired_buddies(&mut g.state.active_buddies, now_epoch) {
                        recompute_derived_fields(&mut g.state);
                        state_changed = true;
                        log_island_line(&format!(
                            "buddy expired (watchdog/terminal) active={}->{} remaining={:?}",
                            before_len,
                            g.state.active_buddies.len(),
                            g.state
                                .active_buddies
                                .iter()
                                .map(|b| format!("{}:{}", b.id, b.phase))
                                .collect::<Vec<_>>()
                        ));
                    }
                    if let Some(deadline) = g.peek_until {
                        if now_inst >= deadline {
                            g.peek_until = None;
                            if g.state.peek_active {
                                g.state.peek_active = false;
                                g.hit_rect = Some(compute_default_hit_rect(&g.state, &g.geometry));
                                state_changed = true;
                            }
                        }
                    }
                    let rect = g
                        .hit_rect
                        .unwrap_or_else(|| compute_default_hit_rect(&g.state, &g.geometry));
                    let in_cooldown = g
                        .collapse_cooldown_until
                        .map(|t| now_inst < t)
                        .unwrap_or(false);
                    if !in_cooldown {
                        g.collapse_cooldown_until = None;
                    }
                    Some((
                        g.geometry.clone(),
                        rect,
                        g.state.expanded,
                        g.state.hover_expanded,
                        g.click_expanded,
                        g.pinned,
                        in_cooldown,
                        should_be_visible(&g.state),
                    ))
                }
            };

            let Some((
                geom,
                mut rect,
                mut expanded,
                hover_expanded,
                click_expanded,
                pinned,
                in_cooldown,
                visible,
            )) = snapshot
            else {
                last_ignores = None;
                entry_since = None;
                exit_since = None;
                continue;
            };

            let (mx, my, buttons) = mac::mouse_state();
            let (canvas_left, _) = compute_canvas_origin(&geom);
            let canvas_top = geom.screen_y + geom.screen_height;
            let local_x = mx - canvas_left;
            let local_y = canvas_top - my;

            // Fast-path: when collapsed and cursor is far below top band, skip extra work.
            let near_top_band = local_y >= -12.0 && local_y <= CANVAS_HEIGHT + 110.0;

            let dragging_near_notch = (buttons & 1) != 0
                && local_y >= -4.0
                && local_y <= 82.0
                && (local_x - CANVAS_WIDTH / 2.0).abs() <= 190.0;

            let in_proximity = is_in_proximity_entry_zone(&geom, mx, my);
            let hit_pad = if visible { 8.0 } else { 4.0 };
            // Hidden idle pill is fully click-through. Notch proximity must not count as a hit.
            let mut inside_capsule =
                visible && hit_rect_contains_screen_point(&geom, rect, mx, my, hit_pad);
            let dragging_on_pill = dragging_near_notch && inside_capsule;

            // Expand only when the pointer is on the visible floating pill (not the notch).
            if !expanded {
                exit_since = None;
                if visible && !in_cooldown && (inside_capsule || dragging_on_pill) {
                    let started = entry_since.get_or_insert(now_inst);
                    if now_inst.duration_since(*started) >= Duration::from_millis(PROXIMITY_DWELL_MS)
                        || dragging_near_notch
                    {
                        entry_since = None;
                        if let Ok(mut g) = STORE.lock() {
                            if !g.state.expanded {
                                g.state.expanded = true;
                                g.state.hover_expanded = true;
                                g.state.peek_active = false;
                                g.peek_until = None;
                                g.click_expanded = false;
                                // Immediately switch fallback hit_rect to expanded bounds so clicks
                                // inside the dropping drawer work on the very first frame.
                                let exp_rect = compute_default_hit_rect(&g.state, &g.geometry);
                                g.hit_rect = Some(exp_rect);
                                rect = exp_rect;
                                expanded = true;
                                inside_capsule = true;
                                state_changed = true;
                                log_island_line(&format!(
                                    "proximity expand mouse=({:.0},{:.0}) active_buddies={}",
                                    mx,
                                    my,
                                    g.state.active_buddies.len()
                                ));
                            }
                        }
                    }
                } else {
                    entry_since = None;
                }
            } else {
                entry_since = None;
                // Keep the expanded card open only while the pointer stays on it.
                // Do not treat the notch proximity band as a keep-open zone.
                let in_keep = hit_rect_contains_screen_point(&geom, rect, mx, my, EXPANDED_EXIT_MARGIN);
                if hover_expanded && !pinned && !click_expanded && !dragging_near_notch {
                    if in_keep {
                        exit_since = None;
                    } else {
                        let started = exit_since.get_or_insert(now_inst);
                        if now_inst.duration_since(*started)
                            >= Duration::from_millis(EXPANDED_EXIT_DELAY_MS)
                        {
                            exit_since = None;
                            if let Ok(mut g) = STORE.lock() {
                                if g.state.expanded && g.state.hover_expanded && !g.pinned && !g.click_expanded {
                                    g.state.expanded = false;
                                    g.state.hover_expanded = false;
                                    let col_rect = compute_default_hit_rect(&g.state, &g.geometry);
                                    g.hit_rect = Some(col_rect);
                                    rect = col_rect;
                                    expanded = false;
                                    inside_capsule = false;
                                    state_changed = true;
                                    log_island_line(&format!(
                                        "proximity collapse mouse=({:.0},{:.0})",
                                        mx, my
                                    ));
                                }
                            }
                        }
                    }
                } else {
                    exit_since = None;
                }
            }

            // Click-outside collapse when expanded and not pinned.
            let left_just_pressed = (buttons & 1) != 0 && (prev_buttons & 1) == 0;
            prev_buttons = buttons;
            if expanded
                && !pinned
                && !hit_rect_contains_screen_point(&geom, rect, mx, my, 10.0)
                && left_just_pressed
            {
                if let Ok(mut g) = STORE.lock() {
                    g.state.expanded = false;
                    g.state.hover_expanded = false;
                    g.click_expanded = false;
                    g.hit_rect = Some(compute_default_hit_rect(&g.state, &g.geometry));
                }
                inside_capsule = false;
                state_changed = true;
            }

            let should_ignore = !(visible && (inside_capsule || pinned || dragging_on_pill));
            if last_ignores != Some(should_ignore) {
                last_ignores = Some(should_ignore);
                let h = ptr_app.clone();
                let _ = ptr_app.run_on_main_thread(move || {
                    if let Some(win) = h.get_webview_window(ISLAND_LABEL) {
                        mac::set_ignores_mouse_main(&win, should_ignore);
                    }
                });
            }

            if state_changed {
                sync_window_and_emit(&ptr_app, false);
            }

            // Smooth cursor-tracking eye offset ONLY while pointer is near top band.
            if near_top_band {
                let dx = ((local_x - CANVAS_WIDTH / 2.0) / 180.0).clamp(-1.0, 1.0);
                let dy = ((local_y - 22.0) / 140.0).clamp(-1.0, 1.0);
                if (dx - last_dx).abs() > 0.045 || (dy - last_dy).abs() > 0.045 || eyes_centered {
                    last_dx = dx;
                    last_dy = dy;
                    eyes_centered = false;
                    let _ = ptr_app.emit_to(
                        ISLAND_LABEL,
                        "island-cursor",
                        serde_json::json!({ "dx": dx, "dy": dy }),
                    );
                }
            } else if !eyes_centered {
                last_dx = 0.0;
                last_dy = 0.0;
                eyes_centered = true;
                let _ = ptr_app.emit_to(
                    ISLAND_LABEL,
                    "island-cursor",
                    serde_json::json!({ "dx": 0.0, "dy": 0.0 }),
                );
            }
        }
    });

    // 2. Real macOS Now Playing background poller (3s cadence, only when island enabled).
    let media_app = app;
    std::thread::spawn(move || {
        let mut logged_initial = false;
        let mut last_change_log: Option<Instant> = None;
        std::thread::sleep(Duration::from_millis(900));
        loop {
            let enabled = STORE
                .lock()
                .map(|g| g.state.enabled)
                .unwrap_or(false);
            if enabled {
                let next_media = mac::poll_now_playing();
                if !logged_initial {
                    logged_initial = true;
                    match &next_media {
                        Some(m) => log_island_line(&format!(
                            "media initial source={:?} title={:?} artist={:?} playing={}",
                            m.source, m.title, m.artist, m.playing
                        )),
                        None => log_island_line("media initial none"),
                    }
                }
                let changed = {
                    let mut guard = STORE.lock().expect("island store");
                    if guard.state.media != next_media {
                        guard.state.media = next_media.clone();
                        true
                    } else {
                        false
                    }
                };
                if changed {
                    let allow_log = last_change_log
                        .map(|t| t.elapsed() >= Duration::from_millis(1500))
                        .unwrap_or(true);
                    if logged_initial && allow_log {
                        last_change_log = Some(Instant::now());
                        match &next_media {
                            Some(mm) => log_island_line(&format!(
                                "media change source={:?} title={:?} artist={:?} playing={}",
                                mm.source, mm.title, mm.artist, mm.playing
                            )),
                            None => log_island_line("media change none"),
                        }
                    }
                    sync_window_and_emit(&media_app, false);
                }
            }
            std::thread::sleep(Duration::from_secs(3));
        }
    });
}

/// Sync primary buddy metadata from saved settings so idle notch eyes & shelf show Alex's real buddy.
pub fn sync_primary_buddy(app: &AppHandle) {
    let meta = resolve_buddy_meta(app, "main", None, None, None);
    let changed = {
        let mut guard = STORE.lock().expect("island store");
        if guard.state.primary_buddy != meta {
            guard.state.primary_buddy = meta;
            true
        } else {
            false
        }
    };
    if changed {
        sync_window_and_emit(app, false);
    }
}

/// Mark a Sidekix companion active (or update its phase/status) in the Dynamic Island.
pub fn buddy_set_active(app: &AppHandle, id: &str, phase: &str, status_text: &str) {
    buddy_set_active_with_meta(app, id, None, None, None, phase, status_text);
}

/// Mark a Sidekix companion active with optional explicit name/skin/color metadata.
pub fn buddy_set_active_with_meta(
    app: &AppHandle,
    id: &str,
    name: Option<&str>,
    skin: Option<&str>,
    color: Option<&str>,
    phase: &str,
    status_text: &str,
) {
    let clean_id = if id.trim().is_empty() { "main" } else { id.trim() };
    if phase == "idle" {
        buddy_clear(app, clean_id);
        return;
    }

    let meta = resolve_buddy_meta(app, clean_id, name, skin, color);
    let clean_text = sanitize_status_text(status_text);
    let now = now_ms();

    let should_emit = {
        let mut guard = STORE.lock().expect("island store");
        let prev = guard
            .state
            .active_buddies
            .iter()
            .find(|b| b.id == meta.id)
            .cloned();

        let incoming = IslandBuddy {
            id: meta.id.clone(),
            name: meta.name.clone(),
            skin: meta.skin.clone(),
            color: meta.color.clone(),
            phase: phase.to_string(),
            status_text: clean_text.clone(),
            started_at_ms: now,
            updated_at_ms: now,
        };

        let meaningful_change = match &prev {
            Some(p) => {
                p.phase != incoming.phase
                    || p.status_text != incoming.status_text
                    || p.skin != incoming.skin
                    || p.color != incoming.color
                    || p.name != incoming.name
            }
            None => true,
        };

        upsert_buddy_in_list(&mut guard.state.active_buddies, incoming);
        recompute_derived_fields(&mut guard.state);

        if meaningful_change && !guard.state.expanded && is_notable_peek_phase(phase) {
            guard.state.peek_active = true;
            guard.peek_until = Some(Instant::now() + Duration::from_millis(PEEK_DURATION_MS));
        }

        if meaningful_change {
            log_island_line(&format!(
                "buddy id={} name={:?} skin={} phase={} text={:?} active={}",
                meta.id,
                meta.name,
                meta.skin,
                phase,
                clean_text,
                guard.state.active_buddies.len()
            ));
        }

        meaningful_change
    };

    if should_emit {
        if matches!(phase, "waiting_approval" | "question") {
            trigger_haptic(app, "level");
        } else if phase == "done" {
            trigger_haptic(app, "alignment");
        }
        sync_window_and_emit(app, false);
    }
}

/// Remove a buddy from the active Dynamic Island list.
pub fn buddy_clear(app: &AppHandle, id: &str) {
    let clean_id = if id.trim().is_empty() { "main" } else { id.trim() };
    if clean_id == crate::chess_loop::ISLAND_BUDDY_ID {
        crate::chess_loop::stop_active();
    }
    let removed = {
        let mut guard = STORE.lock().expect("island store");
        let before = guard.state.active_buddies.len();
        guard.state.active_buddies.retain(|b| b.id != clean_id);
        let changed = guard.state.active_buddies.len() != before;
        if changed {
            if guard.state.active_buddies.is_empty() {
                guard.state.peek_active = false;
                guard.peek_until = None;
            }
            recompute_derived_fields(&mut guard.state);
            log_island_line(&format!(
                "buddy clear id={} active={}",
                clean_id,
                guard.state.active_buddies.len()
            ));
        }
        changed
    };
    if removed {
        sync_window_and_emit(app, false);
    }
}

/// Initialize the Dynamic Island on app startup (macOS only; safe no-op elsewhere).
pub fn init(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    {
        let (enabled, idle_mode) = match crate::settings::load(app) {
            Ok(s) => {
                let s = s.normalized();
                let mode = if s.dynamic_island_idle_mode == "hidden" {
                    "hidden".to_string()
                } else {
                    "notch".to_string()
                };
                (s.dynamic_island_enabled, mode)
            }
            Err(_) => (true, "notch".to_string()),
        };

        let primary = resolve_buddy_meta(app, "main", None, None, None);
        {
            let mut guard = STORE.lock().expect("island store");
            guard.state.enabled = enabled;
            guard.state.idle_mode = idle_mode;
            guard.state.primary_buddy = primary;
        }
        spawn_background_loops(app.clone());
        sync_window_and_emit(app, true);
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = app;
    }
}

/// Apply updated Dynamic Island settings live without restarting.
pub fn apply_settings(app: &AppHandle, enabled: bool, idle_mode: &str) {
    let mode = if idle_mode == "hidden" { "hidden" } else { "notch" };
    let primary = resolve_buddy_meta(app, "main", None, None, None);
    {
        let mut guard = STORE.lock().expect("island store");
        guard.state.enabled = enabled && cfg!(target_os = "macos");
        guard.state.idle_mode = mode.to_string();
        guard.state.primary_buddy = primary;
        if !guard.state.enabled {
            guard.state.expanded = false;
            guard.state.hover_expanded = false;
            guard.state.peek_active = false;
            guard.click_expanded = false;
            guard.pinned = false;
            guard.peek_until = None;
        }
    }
    sync_window_and_emit(app, true);
}

#[tauri::command]
pub fn island_get_state(webview: WebviewWindow) -> IslandSnapshot {
    let snap = {
        let guard = STORE.lock().expect("island store");
        IslandSnapshot {
            state: guard.state.clone(),
            geometry: guard.geometry.clone(),
        }
    };
    if webview.label() == ISLAND_LABEL && !IPC_GET_STATE_LOGGED.swap(true, Ordering::SeqCst) {
        log_island_line(&format!(
            "ipc connected: island_get_state ok (expanded={} hover_expanded={} active_buddies={})",
            snap.state.expanded,
            snap.state.hover_expanded,
            snap.state.active_buddies.len()
        ));
    }
    snap
}

#[tauri::command]
pub fn island_set_hit_rect(webview: WebviewWindow, rect: HitRect, pinned: bool) {
    let mut guard = STORE.lock().expect("island store");
    guard.hit_rect = Some(rect);
    guard.pinned = pinned;
    drop(guard);
    if webview.label() == ISLAND_LABEL && !IPC_HIT_RECT_LOGGED.swap(true, Ordering::SeqCst) {
        log_island_line(&format!(
            "ipc first hit_rect x={:.0} y={:.0} w={:.0} h={:.0} pinned={}",
            rect.x, rect.y, rect.width, rect.height, pinned
        ));
    }
}

/// Tiny client-side log hook so the island webview can report listener/init status to island.log.
#[tauri::command]
pub fn island_log_client(webview: WebviewWindow, message: String) {
    let msg = sanitize_status_text(&message);
    log_island_line(&format!("client[{}] {}", webview.label(), msg));
}

#[tauri::command]
pub fn island_buddy_event(app: AppHandle, event: IslandBuddyEvent) {
    buddy_set_active_with_meta(
        &app,
        &event.id,
        event.name.as_deref(),
        event.skin.as_deref(),
        event.color.as_deref(),
        &event.phase,
        event.status_text.as_deref().unwrap_or(""),
    );
}

#[tauri::command]
pub fn island_media_command(app: AppHandle, action: String) {
    let source = {
        let guard = STORE.lock().expect("island store");
        guard.state.media.as_ref().map(|m| m.source.clone())
    };
    let Some(source) = source else { return };
    if !matches!(action.as_str(), "prev" | "toggle" | "next") {
        return;
    }
    trigger_haptic(&app, "alignment");

    #[cfg(target_os = "macos")]
    {
        let app_clone = app.clone();
        std::thread::spawn(move || {
            mac::send_media_command(&source, &action);
            std::thread::sleep(Duration::from_millis(280));
            let next_media = mac::poll_now_playing();
            let changed = {
                let mut guard = STORE.lock().expect("island store");
                if guard.state.media != next_media {
                    guard.state.media = next_media;
                    true
                } else {
                    false
                }
            };
            if changed {
                sync_window_and_emit(&app_clone, false);
            }
        });
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (source, action);
    }
}

#[tauri::command]
pub fn island_update_attention(app: AppHandle, update: IslandAttentionUpdate) {
    let clean_preview = sanitize_status_text(&update.preview);
    let mut haptic: Option<&'static str> = None;

    {
        let mut guard = STORE.lock().expect("island store");
        let prev_status = guard.state.status.clone();

        guard.state.approvals = update.approvals;
        guard.state.questions = update.questions;
        guard.state.unread = update.unread;
        guard.state.failed = update.failed;
        guard.state.working = update.working;
        guard.state.preview = clean_preview;
        recompute_derived_fields(&mut guard.state);

        if guard.state.status != prev_status {
            if matches!(guard.state.status.as_str(), "approval" | "question") {
                haptic = Some("level");
            } else if prev_status == "working" && guard.state.status == "idle" {
                haptic = Some("alignment");
            }
        }
    }

    if let Some(pat) = haptic {
        trigger_haptic(&app, pat);
    }
    sync_window_and_emit(&app, false);
}

#[tauri::command]
pub fn island_set_expanded(app: AppHandle, expanded: bool) {
    let changed = {
        let mut guard = STORE.lock().expect("island store");
        let was = guard.state.expanded;
        guard.state.expanded = expanded;
        if expanded {
            guard.click_expanded = true;
            guard.state.hover_expanded = false;
            guard.state.peek_active = false;
            guard.peek_until = None;
            guard.collapse_cooldown_until = None;
        } else {
            guard.click_expanded = false;
            guard.state.hover_expanded = false;
            guard.pinned = false;
            guard.collapse_cooldown_until =
                Some(Instant::now() + Duration::from_millis(COLLAPSE_COOLDOWN_MS));
        }
        guard.hit_rect = Some(compute_default_hit_rect(&guard.state, &guard.geometry));
        was != expanded
    };
    if changed {
        if expanded {
            trigger_haptic(&app, "alignment");
        }
        sync_window_and_emit(&app, false);
    }
}

#[tauri::command]
pub fn island_sync_layout(app: AppHandle) {
    sync_window_and_emit(&app, true);
}

#[tauri::command]
pub fn island_haptic(app: AppHandle, pattern: String) {
    trigger_haptic(&app, &pattern);
}

#[tauri::command]
pub fn island_open_sidekix(app: AppHandle, focus_kind: Option<String>) {
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.unminimize();
        let _ = main.show();
        let _ = main.set_focus();
    }
    {
        let mut guard = STORE.lock().expect("island store");
        guard.state.expanded = false;
        guard.state.hover_expanded = false;
        guard.click_expanded = false;
        guard.pinned = false;
        guard.collapse_cooldown_until =
            Some(Instant::now() + Duration::from_millis(COLLAPSE_COOLDOWN_MS));
        guard.hit_rect = Some(compute_default_hit_rect(&guard.state, &guard.geometry));
    }
    let kind = focus_kind.unwrap_or_else(|| "open".to_string());
    let _ = app.emit_to("main", "island-focus-chat", serde_json::json!({ "kind": kind }));
    sync_window_and_emit(&app, false);
}

/// Open and focus a specific Sidekix companion ("main" or a Desktop Crew "buddy-N").
#[tauri::command]
pub fn island_open_buddy(app: AppHandle, buddy_id: String) {
    let target = if buddy_id.trim().is_empty() {
        "main".to_string()
    } else {
        buddy_id.trim().to_string()
    };

    if target == crate::chess_loop::ISLAND_BUDDY_ID {
        crate::chess_loop::stop_with_app(&app);
        {
            let mut guard = STORE.lock().expect("island store");
            guard.state.expanded = false;
            guard.state.hover_expanded = false;
            guard.click_expanded = false;
            guard.pinned = false;
            guard.collapse_cooldown_until =
                Some(Instant::now() + Duration::from_millis(COLLAPSE_COOLDOWN_MS));
            guard.hit_rect = Some(compute_default_hit_rect(&guard.state, &guard.geometry));
        }
        sync_window_and_emit(&app, false);
        return;
    }

    if crate::buddies::is_buddy(&target) {
        if let Some(win) = app.get_webview_window(&target) {
            let _ = win.unminimize();
            let _ = win.show();
            let _ = win.set_focus();
        }
        let _ = crate::buddies::buddy_request_chat(app.clone(), target);
        {
            let mut guard = STORE.lock().expect("island store");
            guard.state.expanded = false;
            guard.state.hover_expanded = false;
            guard.click_expanded = false;
            guard.pinned = false;
            guard.collapse_cooldown_until =
                Some(Instant::now() + Duration::from_millis(COLLAPSE_COOLDOWN_MS));
            guard.hit_rect = Some(compute_default_hit_rect(&guard.state, &guard.geometry));
        }
        sync_window_and_emit(&app, false);
    } else {
        island_open_sidekix(app, Some("buddy".to_string()));
    }
}

#[tauri::command]
pub fn island_drop_files(app: AppHandle, paths: Vec<String>) {
    if paths.is_empty() {
        return;
    }
    trigger_haptic(&app, "generic");
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.unminimize();
        let _ = main.show();
        let _ = main.set_focus();
    }
    let _ = app.emit_to(
        "main",
        "orb-file-drop",
        serde_json::json!({ "type": "drop", "paths": paths }),
    );
    let _ = app.emit_to("main", "island-focus-chat", serde_json::json!({ "kind": "drop" }));
    {
        let mut guard = STORE.lock().expect("island store");
        guard.state.expanded = false;
        guard.state.hover_expanded = false;
        guard.click_expanded = false;
        guard.pinned = false;
        guard.hit_rect = Some(compute_default_hit_rect(&guard.state, &guard.geometry));
    }
    sync_window_and_emit(&app, false);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mba_m5_geometry() -> NotchGeometry {
        NotchGeometry {
            has_notch: true,
            screen_x: 0.0,
            screen_y: 0.0,
            screen_width: 1470.0,
            screen_height: 956.0,
            scale_factor: 2.0,
            notch_x: 645.5,
            notch_width: 179.0,
            notch_height: 32.0,
            canvas_width: CANVAS_WIDTH,
            canvas_height: CANVAS_HEIGHT,
        }
    }

    #[test]
    fn floating_pill_sits_below_the_notch() {
        let geom = mba_m5_geometry();
        assert_eq!(floating_pill_top(&geom), 43.0);
        let mut state = IslandState::default();
        state.status = "working".into();
        let rect = compute_default_hit_rect(&state, &geom);
        assert_eq!(rect.y, 43.0);
        let (x, y) = compute_canvas_origin(&geom);
        assert_eq!(x, 455.0);
        // Window stays flush to the top; the pill is offset inside the canvas.
        assert_eq!(y, 956.0 - CANVAS_HEIGHT);
    }

    #[test]
    fn idle_floating_pill_is_hidden_and_ignores_media_and_notch_idle_mode() {
        let mut state = IslandState::default();
        state.enabled = true;
        state.status = "idle".into();
        state.idle_mode = "notch".into();
        assert!(!should_be_visible(&state));
        state.media = Some(IslandMedia {
            source: "music".into(),
            title: "Song".into(),
            artist: String::new(),
            playing: true,
        });
        assert!(!should_be_visible(&state), "passive media must not show the floating pill");
        state.media = None;
        state.status = "working".into();
        assert!(should_be_visible(&state));
        state.status = "done".into();
        assert!(should_be_visible(&state));
        state.status = "idle".into();
        state.expanded = true;
        assert!(should_be_visible(&state));
    }

        fn proximity_entry_and_expanded_keep_zones_match_mba_m5_appkit_coords() {
        let geom = mba_m5_geometry();
        // Top of screen in AppKit is y = 956.0. Notch spans x=[645.5..824.5], y=[924..956].
        // Directly over the eyes inside the notch:
        assert!(is_in_proximity_entry_zone(&geom, 735.0, 944.0));
        // Approaching slightly below the notch (20pt below 32pt notch = 52pt from top -> y = 904):
        assert!(is_in_proximity_entry_zone(&geom, 735.0, 904.0));
        // Approaching 48pt left of notch edge (within 56pt margin):
        assert!(is_in_proximity_entry_zone(&geom, 645.5 - 48.0, 940.0));
        // Far left menu bar (x = 120, y = 944) must NOT trigger proximity:
        assert!(!is_in_proximity_entry_zone(&geom, 120.0, 944.0));
        // Far below notch (y = 850 -> 106pt from top, outside 32+26=58pt):
        assert!(!is_in_proximity_entry_zone(&geom, 735.0, 850.0));

        // Expanded keep zone covers the 448pt drawer + 24pt hysteresis margin:
        let mut st = IslandState::default();
        st.expanded = true;
        let rect = compute_default_hit_rect(&st, &geom);
        assert_eq!(rect.width, 448.0);
        // Inside expanded drawer (120pt down from top -> y = 836):
        assert!(is_in_expanded_keep_zone(&geom, rect, 735.0, 836.0));
        // 16pt outside right edge of drawer (still inside 24pt hysteresis margin):
        let (canvas_left, _) = compute_canvas_origin(&geom);
        let drawer_right = canvas_left + rect.x + rect.width;
        assert!(is_in_expanded_keep_zone(&geom, rect, drawer_right + 16.0, 860.0));
        // 40pt outside right edge of drawer (outside hysteresis margin -> should collapse):
        assert!(!is_in_expanded_keep_zone(&geom, rect, drawer_right + 40.0, 860.0));
    }

    #[test]
    fn active_buddy_lifecycle_redaction_and_expiry() {
        let mut buddies: Vec<IslandBuddy> = Vec::new();
        let t0 = 10_000_u64;

        let b1 = IslandBuddy {
            id: "main".into(),
            name: "Grok".into(),
            skin: "inok-coral".into(),
            color: "#ff5c47".into(),
            phase: "thinking".into(),
            status_text: sanitize_status_text("Thinking with sk-1234567890abcdef1234567890"),
            started_at_ms: t0,
            updated_at_ms: t0,
        };
        assert!(!b1.status_text.contains("sk-1234567890"));
        upsert_buddy_in_list(&mut buddies, b1);
        assert_eq!(buddies.len(), 1);

        // Concurrent buddy joins:
        let b2 = IslandBuddy {
            id: "buddy-1".into(),
            name: "Grok White".into(),
            skin: "grok-white".into(),
            color: "#f4f4f6".into(),
            phase: "tool".into(),
            status_text: sanitize_status_text("Opening Google Chrome"),
            started_at_ms: t0 + 500,
            updated_at_ms: t0 + 500,
        };
        upsert_buddy_in_list(&mut buddies, b2);
        assert_eq!(buddies.len(), 2);
        assert_eq!(buddies[0].id, "buddy-1"); // most recently updated first

        // Updating main from thinking -> working preserves original started_at_ms:
        upsert_buddy_in_list(
            &mut buddies,
            IslandBuddy {
                id: "main".into(),
                name: "Grok".into(),
                skin: "inok-coral".into(),
                color: "#ff5c47".into(),
                phase: "working".into(),
                status_text: "Writing reply".into(),
                started_at_ms: t0 + 1200,
                updated_at_ms: t0 + 1200,
            },
        );
        let main_b = buddies.iter().find(|b| b.id == "main").unwrap();
        assert_eq!(main_b.started_at_ms, t0);
        assert_eq!(main_b.phase, "working");

        // Transition buddy-1 to "done" and verify 4.5s expiry:
        upsert_buddy_in_list(
            &mut buddies,
            IslandBuddy {
                id: "buddy-1".into(),
                name: "Grok White".into(),
                skin: "grok-white".into(),
                color: "#f4f4f6".into(),
                phase: "done".into(),
                status_text: "Replied".into(),
                started_at_ms: t0 + 2000,
                updated_at_ms: t0 + 2000,
            },
        );
        assert!(!prune_expired_buddies(&mut buddies, t0 + 2000 + 3000));
        assert!(prune_expired_buddies(&mut buddies, t0 + 2000 + DONE_EXPIRY_MS + 10));
        assert_eq!(buddies.len(), 1);
        assert_eq!(buddies[0].id, "main");
    }

    #[test]
    fn warmup_status_expires_after_watchdog_but_real_work_stays() {
        let t0 = 50_000_u64;
        let mk = |text: &str, phase: &str| IslandBuddy {
            id: "main".into(),
            name: "Grok".into(),
            skin: "inok-coral".into(),
            color: "#ff5c47".into(),
            phase: phase.into(),
            status_text: text.into(),
            started_at_ms: t0,
            updated_at_ms: t0,
        };
        assert!(is_warmup_status("Starting SuperGrok CLI session…"));
        assert!(!is_warmup_status("Thinking…"));
        let mut warm = vec![mk("Starting SuperGrok CLI session…", "thinking")];
        assert!(!prune_expired_buddies(&mut warm, t0 + 60_000));
        assert!(prune_expired_buddies(&mut warm, t0 + WARMUP_STALE_EXPIRY_MS + 1));
        assert!(warm.is_empty());
        let mut real = vec![mk("Thinking…", "thinking")];
        assert!(!prune_expired_buddies(&mut real, t0 + WARMUP_STALE_EXPIRY_MS + 1));
        let mut waiting = vec![mk("Needs your OK: open", "waiting_approval")];
        assert!(!prune_expired_buddies(&mut waiting, t0 + 120_000));
        assert!(prune_expired_buddies(&mut waiting, t0 + STALE_WAITING_EXPIRY_MS + 1));
    }

    #[test]
    fn capsule_sizing_widens_for_active_buddies_and_expands_cleanly() {
        let geom = mba_m5_geometry();
        let mut s = IslandState::default();
        let (cw, ch) = compute_capsule_size(&s, &geom);
        assert!(cw >= 224.0 && ch >= 32.0);

        s.active_buddies.push(IslandBuddy {
            id: "main".into(),
            name: "Grok".into(),
            skin: "inok-coral".into(),
            color: "#ff5c47".into(),
            phase: "thinking".into(),
            status_text: "Thinking…".into(),
            started_at_ms: 1,
            updated_at_ms: 1,
        });
        recompute_derived_fields(&mut s);
        assert_eq!(s.status, "working");
        let (pw, _) = compute_capsule_size(&s, &geom);
        assert!(pw > cw);

        s.expanded = true;
        let (ew, eh) = compute_capsule_size(&s, &geom);
        assert_eq!(ew, 448.0);
        assert!(eh >= 180.0 && eh <= CANVAS_HEIGHT - 24.0);
    }

    #[test]
    fn media_json_parser_handles_valid_and_empty() {
        assert!(parse_media_json("NONE").is_none());
        assert!(parse_media_json("").is_none());
        assert!(parse_media_json(r#"{"title":""}"#).is_none());

        let m = parse_media_json(
            r#"{"source":"YouTube Music","title":"This Is Who I Am","artist":"Celeste","playing":true}"#,
        )
        .expect("valid media");
        assert_eq!(m.source, "YouTube Music");
        assert_eq!(m.title, "This Is Who I Am");
        assert_eq!(m.artist, "Celeste");
        assert!(m.playing);
    }

    #[test]
    fn cat_skins_map_to_expected_display_names_and_aura_colors() {
        let (obs_name, obs_color) = skin_default_meta("cat-obsidian", None);
        assert_eq!(obs_name, "Obsidian Cat");
        assert_eq!(obs_color, "#e9b53a");

        let (tabby_name, tabby_color) = skin_default_meta("cat-tabby", None);
        assert_eq!(tabby_name, "Ginger Cat");
        assert_eq!(tabby_color, "#f97316");
    }
}
