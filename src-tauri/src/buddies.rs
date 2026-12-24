// Desktop crew: extra companion windows ("buddy-1", "buddy-2", ...) spawned from
// Settings > Companion > Desktop crew. Each is a transparent, frameless, always-on-top,
// skip-taskbar window like the main companion, drawn by BuddyStage.tsx. They live only while
// Sidekix runs (nothing is saved), and quitting Sidekix closes them with the process.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

use crate::layout;

pub const PREFIX: &str = "buddy-";
/// Upper bound on extra companions, so a stuck button cannot open windows forever.
const MAX_BUDDIES: usize = 24;
/// Gap between neighbouring crew members along the taskbar, logical px.

static NEXT_ID: AtomicU32 = AtomicU32::new(1);
/// (label, skin) in spawn order.
static BUDDIES: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BuddyInfo {
    pub id: String,
    pub skin: String,
}

pub fn is_buddy(label: &str) -> bool {
    label.starts_with(PREFIX)
}

/// Look up the skin id of a spawned buddy ("buddy-N").
pub fn skin_for(id: &str) -> Option<String> {
    BUDDIES
        .lock()
        .ok()
        .and_then(|buddies| buddies.iter().find(|(b, _)| b == id).map(|(_, s)| s.clone()))
}

fn list() -> Vec<BuddyInfo> {
    BUDDIES
        .lock()
        .map(|buddies| {
            buddies
                .iter()
                .map(|(id, skin)| BuddyInfo {
                    id: id.clone(),
                    skin: skin.clone(),
                })
                .collect()
        })
        .unwrap_or_default()
}

fn changed(app: &AppHandle) {
    let _ = app.emit("crew-changed", list());
}

/// A buddy window went away (Dismiss, or closed any other way).
pub fn on_destroyed(app: &AppHandle, label: &str) {
    if !is_buddy(label) {
        return;
    }
    let removed = BUDDIES
        .lock()
        .map(|mut buddies| {
            let before = buddies.len();
            buddies.retain(|(id, _)| id != label);
            before != buddies.len()
        })
        .unwrap_or(false);
    close_chat_for(app, label);
    forget_chain(label);
    forget_mode(label);
    crate::layout::forget_anchor(label);
    crate::latch::forget_owner(app, label);
    crate::island::buddy_clear(app, label);
    if removed {
        changed(app);
    }
}

/// Where the crew stands: the main companion's screen work area and scale, and the
/// horizontal span the main companion occupies (so new buddies do not land on it).
struct CrewArea {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    scale: f64,
    main_left: f64,
    main_right: f64,
}

fn crew_area(app: &AppHandle) -> Result<CrewArea, String> {
    let main = app.get_webview_window("main").ok_or("No companion window.")?;
    let monitor = main
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| app.primary_monitor().ok().flatten())
        .ok_or("No monitor.")?;
    let wa = monitor.work_area();
    let scale = main.scale_factor().unwrap_or(1.0);
    let (mx, mw) = match (main.outer_position(), main.outer_size()) {
        (Ok(p), Ok(s)) => (p.x as f64, s.width as f64),
        _ => (wa.position.x as f64 + wa.size.width as f64, 0.0),
    };
    Ok(CrewArea {
        x: wa.position.x as f64,
        y: wa.position.y as f64,
        w: wa.size.width as f64,
        h: wa.size.height as f64,
        scale,
        main_left: mx,
        main_right: mx + mw,
    })
}

/// The main companion's collapsed window size (logical px), from the same layout math
/// (arrange.rs, Kind::Collapsed): width max(192z, (180 + 8)z + 4), height (156 + 6)z.
fn crew_size() -> (f64, f64) {
    let z = layout::zoom();
    let w = (192.0 * z).max((crate::arrange::SLOT + 2.0 * crate::arrange::BOB) * z + 4.0);
    let h = ((crate::arrange::SLOT_FOOT + crate::arrange::BOB) + (crate::arrange::BOB + 2.0)) * z;
    (w, h)
}

/// Top of the 180 px slot inside a collapsed window, logical px (arrange.rs slot_top).
fn crew_slot_top() -> f64 {
    (crate::arrange::SLOT_FOOT + crate::arrange::BOB) * layout::zoom() - crate::arrange::SLOT_FOOT
}

/// Window top y (physical px) that seats the foot `SEAT_GAP` above the taskbar, as the main
/// companion is seated. The foot is (152 + 4)z below the window top when collapsed.
fn seat_y(area: &CrewArea) -> f64 {
    let foot = (crate::arrange::SLOT_FOOT + crate::arrange::BOB) * layout::zoom() * area.scale;
    area.y + area.h - crate::arrange::SEAT_GAP * area.scale - foot
}

/// Even spread across the full work-area width: `n` crew windows (the buddies plus the main
/// companion), one per equal column. The column nearest the main companion is left to it, so
/// nobody lands on it. Returns window left x for each buddy slot, in screen order.
fn spread_slots(area: &CrewArea, n: usize, w: f64) -> Vec<f64> {
    let columns = n + 1;
    let col = area.w / columns as f64;
    let main_cx = (area.main_left + area.main_right) / 2.0;
    let centers: Vec<f64> = (0..columns).map(|i| area.x + col * (i as f64 + 0.5)).collect();
    let mut skip = 0;
    for (i, c) in centers.iter().enumerate() {
        if (c - main_cx).abs() < (centers[skip] - main_cx).abs() {
            skip = i;
        }
    }
    centers
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != skip)
        .map(|(_, c)| (c - w / 2.0).max(area.x).min(area.x + area.w - w))
        .collect()
}

/// Re-space the whole crew evenly along the taskbar (used by Spawn all).
fn arrange_crew(app: &AppHandle) {
    let Ok(area) = crew_area(app) else { return };
    let windows: Vec<WebviewWindow> = list().iter().filter_map(|b| app.get_webview_window(&b.id)).collect();
    if windows.is_empty() {
        return;
    }
    let w = windows
        .first()
        .and_then(|win| win.outer_size().ok())
        .map(|s| s.width as f64)
        .unwrap_or(crew_size().0 * area.scale);
    let slots = spread_slots(&area, windows.len(), w);
    let y = seat_y(&area).round() as i32;
    for (win, x) in windows.iter().zip(slots) {
        let _ = win.set_position(PhysicalPosition::new(x.round() as i32, y));
    }
}

/// Where one newly spawned buddy goes: the even-spread slot farthest from every companion
/// already on the desktop (the main one included).
fn slot_position(app: &AppHandle, area: &CrewArea, size: (f64, f64)) -> (i32, i32) {
    let (w, _) = size;
    let y = seat_y(area);
    let mut centers: Vec<f64> = list()
        .iter()
        .filter_map(|b| app.get_webview_window(&b.id))
        .filter_map(|win| win.outer_position().ok().map(|p| p.x as f64 + w / 2.0))
        .collect();
    centers.push((area.main_left + area.main_right) / 2.0);
    let slots = spread_slots(area, centers.len(), w);
    let dist = |x: &f64| {
        centers
            .iter()
            .map(|c| (c - (x + w / 2.0)).abs())
            .fold(f64::INFINITY, f64::min)
    };
    let best = slots
        .iter()
        .copied()
        .max_by(|a, b| dist(a).partial_cmp(&dist(b)).unwrap_or(std::cmp::Ordering::Equal))
        .unwrap_or(area.x);
    (best.round() as i32, y.round() as i32)
}

fn spawn_one(app: &AppHandle, skin: &str) -> Result<(), String> {
    spawn_one_returning_id(app, skin).map(|_| ())
}

fn spawn_one_returning_id(app: &AppHandle, skin: &str) -> Result<String, String> {
    let area = crew_area(app)?;
    if list().len() >= MAX_BUDDIES {
        return Err("The desktop crew is full.".into());
    }
    let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
    let label = format!("{PREFIX}{id}");
    let (lw, lh) = crew_size();
    let window = WebviewWindowBuilder::new(app, &label, WebviewUrl::App("index.html".into()))
        .title("Sidekix crew")
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .skip_taskbar(true)
        .focused(false)
        .visible(false)
        .inner_size(lw, lh)
        .build()
        .map_err(|err| format!("Could not spawn a companion: {err}"))?;
    let size = window
        .outer_size()
        .map(|s| (s.width as f64, s.height as f64))
        .unwrap_or((lw * area.scale, lh * area.scale));
    let (x, y) = slot_position(app, &area, size);
    let _ = window.set_position(PhysicalPosition::new(x, y));
    clamp_buddy_on_screen(app, &window);
    if let Ok(mut buddies) = BUDDIES.lock() {
        buddies.push((label.clone(), skin.to_string()));
    }
    // Stay hidden with the main companion while a fullscreen app has tucked it away.
    let main_visible = app
        .get_webview_window("main")
        .and_then(|m| m.is_visible().ok())
        .unwrap_or(true);
    if main_visible {
        let _ = window.show();
    }
    // Showing can move a fresh window onto its monitor; make sure it is fully on screen.
    clamp_buddy_on_screen(app, &window);
    Ok(label)
}

fn clean_skin(skin: &str) -> String {
    let skin = skin.trim();
    if skin.is_empty() || skin.len() > 40 || !skin.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        crate::settings::DEFAULT_SKIN.to_string()
    } else {
        skin.to_string()
    }
}

/// Companions the Spawn sidekick shortcut cycles through, in Settings picker order
/// (the hidden Grok Bot colour mods are left out, as in Settings > Companion > Desktop crew).
const CREW_SKINS: &[&str] = &[
    "grok-bot", "tama", "visi", "tension", "inok-blue", "inok-coral", "inok-purple",
    "cat-obsidian", "cat-tabby",
    "wink-beats", "wink-crown", "wink-cat",
];

/// The next look for a spawned sidekick: the first skin in picker order that nobody on the desktop (main included) is wearing. When every
/// look is already out, cycle by how many sidekicks are out.
fn next_crew_skin(main_skin: &str, crew: &[BuddyInfo]) -> String {
    let n = CREW_SKINS.len();
    let start = 0;
    let taken = |skin: &str| skin == main_skin || crew.iter().any(|b| b.skin == skin);
    for step in 0..n {
        let skin = CREW_SKINS[(start + step) % n];
        if !taken(skin) {
            return skin.to_string();
        }
    }
    CREW_SKINS[(start + crew.len()) % n].to_string()
}

/// Spawn sidekick (Actions & Shortcuts / command palette): add one more sidekick to the desktop.
pub async fn spawn_next(app: AppHandle) -> Result<Vec<BuddyInfo>, String> {
    let main_skin = crate::settings::load(&app).unwrap_or_default().normalized().skin;
    let skin = next_crew_skin(&main_skin, &list());
    spawn_one(&app, &skin)?;
    changed(&app);
    Ok(list())
}

/// Which sidekick Dismiss sidekick removes: the focused one (its window or its chat), else the
/// most recently spawned one still out. None when no sidekicks are out. Never the main Sidekix.
fn dismiss_target(crew: &[BuddyInfo], focused: Option<&str>) -> Option<String> {
    if let Some(label) = focused {
        if crew.iter().any(|b| b.id == label) {
            return Some(label.to_string());
        }
    }
    crew.iter()
        .max_by_key(|b| b.id.trim_start_matches(PREFIX).parse::<u32>().unwrap_or(0))
        .map(|b| b.id.clone())
}

fn focused_buddy(app: &AppHandle) -> Option<String> {
    for buddy in list() {
        let stage = app.get_webview_window(&buddy.id).map(|w| w.is_focused().unwrap_or(false)).unwrap_or(false);
        let chat = app
            .get_webview_window(&chat_label_for(&buddy.id))
            .map(|w| w.is_focused().unwrap_or(false))
            .unwrap_or(false);
        if stage || chat {
            return Some(buddy.id);
        }
    }
    None
}

/// Dismiss sidekick (Actions & Shortcuts / command palette). Destroying the window runs
/// on_destroyed, which closes its chat, drops its meld overlay and state.
pub fn dismiss_one(app: &AppHandle) -> Vec<BuddyInfo> {
    let focused = focused_buddy(app);
    if let Some(label) = dismiss_target(&list(), focused.as_deref()) {
        if let Some(window) = app.get_webview_window(&label) {
            let _ = window.destroy();
        }
        on_destroyed(app, &label);
    }
    list()
}

/// Command palette: Spawn sidekick.
#[tauri::command]
pub async fn buddy_spawn_next(app: AppHandle) -> Result<Vec<BuddyInfo>, String> {
    spawn_next(app).await
}

/// Command palette: Dismiss sidekick.
#[tauri::command]
pub fn buddy_dismiss_one(app: AppHandle) -> Vec<BuddyInfo> {
    dismiss_one(&app)
}

/// Spawn one extra companion with this skin.
#[tauri::command]
pub async fn buddy_spawn(app: AppHandle, skin: String) -> Result<Vec<BuddyInfo>, String> {
    spawn_one(&app, &clean_skin(&skin))?;
    changed(&app);
    Ok(list())
}

/// Spawn each of these skins once (skins already in the crew are skipped).
#[tauri::command]
pub async fn buddy_spawn_many(app: AppHandle, skins: Vec<String>) -> Result<Vec<BuddyInfo>, String> {
    let mut error = None;
    for skin in skins {
        let skin = clean_skin(&skin);
        if list().iter().any(|b| b.skin == skin) {
            continue;
        }
        if let Err(err) = spawn_one(&app, &skin) {
            error = Some(err);
            break;
        }
    }
    arrange_crew(&app);
    changed(&app);
    match error {
        Some(err) if list().is_empty() => Err(err),
        _ => Ok(list()),
    }
}

#[tauri::command]
pub fn buddy_list() -> Vec<BuddyInfo> {
    list()
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CrewLayout {
    pub zoom: f64,
    pub slot_top: f64,
}

/// Slot placement and size for crew windows, matching the main companion's collapsed layout.
#[tauri::command]
pub fn buddy_layout() -> CrewLayout {
    CrewLayout {
        zoom: layout::zoom(),
        slot_top: crew_slot_top(),
    }
}

/// What an extra companion window shows: its own skin.
#[tauri::command]
pub fn buddy_self(window: WebviewWindow) -> Option<BuddyInfo> {
    let label = window.label().to_string();
    list().into_iter().find(|b| b.id == label)
}

#[tauri::command]
pub fn buddy_set_skin(app: AppHandle, window: WebviewWindow, id: Option<String>, skin: String) -> Result<Vec<BuddyInfo>, String> {
    // From the buddy itself (no id) or from Settings (with the id).
    let id = id.unwrap_or_else(|| window.label().to_string());
    if !is_buddy(&id) {
        return Err("Not a crew companion.".into());
    }
    let skin = clean_skin(&skin);
    if let Ok(mut buddies) = BUDDIES.lock() {
        if let Some(entry) = buddies.iter_mut().find(|(label, _)| *label == id) {
            entry.1 = skin.clone();
        }
    }
    let _ = app.emit_to(id.as_str(), "buddy-skin", skin);
    changed(&app);
    Ok(list())
}

#[tauri::command]
pub fn buddy_dismiss(app: AppHandle, window: WebviewWindow, id: Option<String>) -> Result<Vec<BuddyInfo>, String> {
    // Called from a buddy itself (no id) or from Settings (with the id).
    let label = match id {
        Some(id) => id,
        None => window.label().to_string(),
    };
    if !is_buddy(&label) {
        return Err("Not a crew companion.".into());
    }
    if let Some(buddy) = app.get_webview_window(&label) {
        buddy.destroy().map_err(|err| err.to_string())?;
    }
    on_destroyed(&app, &label);
    Ok(list())
}

#[tauri::command]
pub fn buddy_dismiss_all(app: AppHandle) -> Vec<BuddyInfo> {
    for buddy in list() {
        if let Some(window) = app.get_webview_window(&buddy.id) {
            let _ = window.destroy();
        }
        on_destroyed(&app, &buddy.id);
    }
    list()
}

/// Right-click > Open Settings on a crew companion: bring Sidekix up on Settings > Companion.
#[tauri::command]
pub fn buddy_open_settings(app: AppHandle) {
    crate::open_for_page(&app);
    let _ = app.emit_to("main", "ability", "settings-companion");
}

/// Fullscreen autohide: hide or show the whole crew with the main companion.
pub fn set_visible(app: &AppHandle, visible: bool) {
    for buddy in list() {
        if let Some(window) = app.get_webview_window(&buddy.id) {
            let _ = if visible { window.show() } else { window.hide() };
        }
    }
    set_chats_visible(app, visible);
}

/// Settings > Companion size changed: resize every crew window, keeping its foot on the taskbar.
pub fn rescale(app: &AppHandle) {
    let (lw, lh) = crew_size();
    for buddy in list() {
        let Some(window) = app.get_webview_window(&buddy.id) else {
            continue;
        };
        let scale = window.scale_factor().unwrap_or(1.0);
        let (Ok(pos), Ok(old)) = (window.outer_position(), window.outer_size()) else {
            continue;
        };
        let (nw, nh) = ((lw * scale).round() as i32, (lh * scale).round() as i32);
        let x = pos.x + (old.width as i32 - nw) / 2;
        let _ = old;
        let y = match crew_area(app) {
            Ok(area) => seat_y(&area).round() as i32,
            Err(_) => pos.y,
        };
        let _ = window.set_size(tauri::PhysicalSize::new(nw.max(1) as u32, nh.max(1) as u32));
        let (x, y) = layout::clamp_collapsed_position(&window, x, y);
        let _ = window.set_position(PhysicalPosition::new(x, y));
        clamp_buddy_on_screen(app, &window);
    }
    let _ = app.emit("crew-settings", ());
}

// ---------------------------------------------------------------------------
// Phase 2: per-companion provider overrides (stored in settings.json so they
// survive restarts; buddy ids restart at buddy-1 each launch).
// ---------------------------------------------------------------------------

pub const COMPANION_PROVIDERS: [&str; 7] = ["api_key", "local", "grok", "claude", "codex", "gemini", "custom"];

/// Saved per-companion provider overrides: buddy id -> provider.
#[tauri::command]
pub fn buddy_provider_overrides(app: AppHandle) -> std::collections::HashMap<String, String> {
    crate::settings::load(&app)
        .map(|s| s.normalized().companion_provider_overrides)
        .unwrap_or_default()
}

/// Set (`provider`) or clear (None / "" / "inherit") one companion's provider override.
#[tauri::command]
pub fn buddy_set_provider_override(
    app: AppHandle,
    id: String,
    provider: Option<String>,
) -> Result<std::collections::HashMap<String, String>, String> {
    let id = id.trim().to_string();
    if !is_buddy(&id) && id != "main" {
        return Err("Not a crew companion.".into());
    }
    let mut settings = crate::settings::load(&app)?;
    let value = provider.map(|p| p.trim().to_ascii_lowercase()).unwrap_or_default();
    if value.is_empty() || value == "inherit" || value == "global" {
        settings.companion_provider_overrides.remove(&id);
    } else if COMPANION_PROVIDERS.contains(&value.as_str()) {
        settings.companion_provider_overrides.insert(id.clone(), value);
    } else {
        return Err(format!("Unknown provider: {value}"));
    }
    crate::settings::save(&app, &settings)?;
    let saved = crate::settings::load(&app)?.normalized().companion_provider_overrides;
    let _ = app.emit("companion-providers-changed", saved.clone());
    Ok(saved)
}

// ---------------------------------------------------------------------------
// Per-buddy chat windows: clicking a spawned crew companion (clean click, no drag)
// opens its own chat window "buddychat-N" anchored beside "buddy-N". Each window
// keeps its own conversation in its own webview, and closing hides it so the
// conversation survives until the companion is dismissed.
// ---------------------------------------------------------------------------

pub const CHAT_PREFIX: &str = "buddychat-";
const CHAT_W: f64 = 420.0;
const CHAT_H: f64 = 560.0;
const CHAT_GAP: f64 = 10.0;

fn chat_label_for(buddy: &str) -> String {
    format!("{CHAT_PREFIX}{}", buddy.trim_start_matches(PREFIX))
}

pub fn is_buddy_chat(label: &str) -> bool {
    label.starts_with(CHAT_PREFIX)
}

fn buddy_label_for_chat(chat: &str) -> String {
    format!("{PREFIX}{}", chat.trim_start_matches(CHAT_PREFIX))
}

/// Map any Sidekix window label ("buddychat-N", "buddy-N", or "main") to its canonical
/// Dynamic Island buddy id ("buddy-N" or "main").
pub fn buddy_id_for_window(label: &str) -> String {
    if is_buddy_chat(label) {
        buddy_label_for_chat(label)
    } else if is_buddy(label) {
        label.to_string()
    } else {
        "main".to_string()
    }
}

/// Margin around the panel inside a buddy chat window (CSS px), matching the CSS inset.
const CHAT_MARGIN: f64 = 6.0;

/// The buddy chat window size (logical px): exactly the main chat panel, plus the margin.
fn chat_size() -> (f64, f64) {
    let (pw, ph) = crate::layout::panel_size();
    if pw > 0.0 && ph > 0.0 {
        (pw + 2.0 * CHAT_MARGIN, ph + 2.0 * CHAT_MARGIN)
    } else {
        (CHAT_W, CHAT_H)
    }
}

/// Size the chat like the main panel (companion zoom does not scale the panel) and place it
/// right above its buddy, centred on the buddy, like the main chat opens above the main
/// companion. If there is no room above, it opens just below the buddy. Always clamped inside
/// the monitor work area. All physical px.
fn place_chat(app: &AppHandle, buddy: &WebviewWindow, chat: &WebviewWindow) {
    let (Ok(bpos), Ok(bsize)) = (buddy.outer_position(), buddy.outer_size()) else { return };
    let monitor = buddy
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| app.primary_monitor().ok().flatten());
    let scale = buddy.scale_factor().unwrap_or(1.0);
    let (lw, lh) = chat_size();
    let mut cw = lw * scale;
    let mut ch = lh * scale;
    let (ax, ay, aw, ah) = match &monitor {
        Some(m) => {
            let wa = m.work_area();
            (wa.position.x as f64, wa.position.y as f64, wa.size.width as f64, wa.size.height as f64)
        }
        None => (bpos.x as f64 - cw, bpos.y as f64 - ch, cw * 3.0, ch * 3.0),
    };
    cw = cw.min(aw);
    ch = ch.min(ah);
    let _ = chat.set_size(tauri::LogicalSize::new(cw / scale, ch / scale));
    let (bx, by) = (bpos.x as f64, bpos.y as f64);
    let (bw, bh) = (bsize.width as f64, bsize.height as f64);
    let gap = CHAT_GAP * scale;
    let mut x = bx + bw / 2.0 - cw / 2.0;
    x = x.max(ax).min((ax + aw - cw).max(ax));
    // Above: the panel's bottom edge sits a small gap above the buddy window's top.
    let mut y = by - gap - ch;
    if y < ay {
        let below = by + bh + gap;
        y = if below + ch <= ay + ah { below } else { ay };
    }
    y = y.max(ay).min((ay + ah - ch).max(ay));
    let _ = chat.set_position(PhysicalPosition::new(x.round() as i32, y.round() as i32));
}

/// Keep a crew companion window fully inside its monitor's work area.
fn clamp_buddy_on_screen(app: &AppHandle, window: &WebviewWindow) {
    let (Ok(pos), Ok(size)) = (window.outer_position(), window.outer_size()) else { return };
    let monitor = window
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| app.primary_monitor().ok().flatten());
    let Some(m) = monitor else { return };
    let wa = m.work_area();
    let (ax, ay, aw, ah) = (wa.position.x, wa.position.y, wa.size.width as i32, wa.size.height as i32);
    let (w, h) = (size.width as i32, size.height as i32);
    let x = pos.x.max(ax).min((ax + aw - w).max(ax));
    let y = pos.y.max(ay).min((ay + ah - h).max(ay));
    if (x, y) != (pos.x, pos.y) {
        let _ = window.set_position(PhysicalPosition::new(x, y));
    }
}

/// Toggle the calling buddy's chat window. Returns true when it is now open.
#[tauri::command]
pub async fn buddy_toggle_chat(app: AppHandle, window: WebviewWindow) -> Result<bool, String> {
    let label = window.label().to_string();
    toggle_chat_for(&app, &label).await
}

async fn toggle_chat_for(app: &AppHandle, label: &str) -> Result<bool, String> {
    let label = label.to_string();
    let Some(window) = app.get_webview_window(&label) else {
        return Err("That companion is not on the desktop.".into());
    };
    if !is_buddy(&label) {
        return Err("Not a crew companion.".into());
    }
    let chat_label = chat_label_for(&label);
    if let Some(chat) = app.get_webview_window(&chat_label) {
        if chat.is_visible().unwrap_or(false) {
            let _ = chat.hide();
            return Ok(false);
        }
        place_chat(&app, &window, &chat);
        let _ = chat.show();
        let _ = chat.set_focus();
        let _ = chat.emit("buddy-chat-shown", ());
        return Ok(true);
    }
    // Same compact panel as the main Sidekix chat (the panel is not scaled by companion zoom).
    let (cw, chh) = chat_size();
    let chat = WebviewWindowBuilder::new(app, &chat_label, WebviewUrl::App("index.html".into()))
        .title("Sidekix crew chat")
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .skip_taskbar(true)
        .focused(true)
        .visible(false)
        .inner_size(cw, chh)
        .build()
        .map_err(|err| format!("Could not open the companion chat: {err}"))?;
    place_chat(&app, &window, &chat);
    let _ = chat.show();
    let _ = chat.set_focus();
    Ok(true)
}

/// Hide the calling buddy chat window (its close button), keeping its conversation.
#[tauri::command]
pub fn buddy_chat_hide(_app: AppHandle, window: WebviewWindow) -> Result<(), String> {
    let label = window.label().to_string();
    if !is_buddy_chat(&label) {
        return Err("Not a companion chat.".into());
    }
    window.hide().map_err(|err| err.to_string())
}

/// Which companion a buddy chat window belongs to, plus its skin and provider override.
#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BuddyChatInfo {
    pub buddy_id: String,
    pub skin: String,
    pub provider_override: Option<String>,
    pub global_mode: String,
    pub global_cli_provider: String,
    pub subscription_enabled: bool,
}

#[tauri::command]
pub fn buddy_chat_info(app: AppHandle, window: WebviewWindow) -> Result<BuddyChatInfo, String> {
    let label = window.label().to_string();
    let buddy_id = if is_buddy(&label) {
        label.clone()
    } else if is_buddy_chat(&label) {
        buddy_label_for_chat(&label)
    } else {
        return Err("Not a companion chat.".into());
    };
    let skin = list()
        .into_iter()
        .find(|b| b.id == buddy_id)
        .map(|b| b.skin)
        .unwrap_or_default();
    let settings = crate::settings::load(&app).map(|s| s.normalized()).unwrap_or_default();
    Ok(BuddyChatInfo {
        provider_override: settings.companion_provider_overrides.get(&buddy_id).cloned(),
        global_mode: settings.effective_provider_mode().to_string(),
        global_cli_provider: settings.cli_provider.clone(),
        subscription_enabled: settings.subscription_cli_enabled,
        buddy_id,
        skin,
    })
}

/// Close a buddy's chat window when the buddy itself goes away.
pub fn close_chat_for(app: &AppHandle, buddy_label: &str) {
    if let Some(chat) = app.get_webview_window(&chat_label_for(buddy_label)) {
        let _ = chat.destroy();
    }
}

/// Hide or show open buddy chats together with the crew (fullscreen autohide).
pub fn set_chats_visible(app: &AppHandle, visible: bool) {
    for buddy in list() {
        if let Some(chat) = app.get_webview_window(&chat_label_for(&buddy.id)) {
            if !visible {
                let _ = chat.hide();
            }
        }
    }
}

/// Settings > Companion > Desktop crew: clicking a companion's chip opens (or focuses)
/// that companion's own chat window. Never closes it, and never focuses the main window.
#[tauri::command]
pub async fn buddy_open_chat(app: AppHandle, id: String) -> Result<bool, String> {
    let chat_label = chat_label_for(&id);
    if let Some(chat) = app.get_webview_window(&chat_label) {
        if chat.is_visible().unwrap_or(false) {
            let _ = chat.show();
            let _ = chat.set_focus();
            let _ = chat.emit("buddy-chat-shown", ());
            return Ok(true);
        }
    }
    toggle_chat_for(&app, &id).await
}

// ---------------------------------------------------------------------------
// Full parity: spawned companions render the main Sidekix chat UI. Hotkeys, snips and
// captures go to whichever chat the user is working in (a focused buddy chat, else main),
// and tool approval asks go to the chat whose request raised them.
// ---------------------------------------------------------------------------

/// Request ids at or above this belong to spawned companions: 1_000_000 + N * 100_000 + counter.
pub const BUDDY_REQUEST_BASE: u32 = 1_000_000;

/// The chat window that owns a request id.
pub fn chat_for_request(request_id: u32) -> String {
    if request_id < BUDDY_REQUEST_BASE {
        return "main".into();
    }
    let n = (request_id - BUDDY_REQUEST_BASE) / 100_000;
    format!("{PREFIX}{n}")
}

static ACTIVE_CHAT: Mutex<String> = Mutex::new(String::new());
static SNIP_TARGET: Mutex<String> = Mutex::new(String::new());

fn usable_chat(app: &AppHandle, label: &str) -> bool {
    label == "main" || (is_buddy(label) && app.get_webview_window(label).map(|w| w.is_visible().unwrap_or(false)).unwrap_or(false))
}

/// A chat window gained focus: remember it as the one hotkeys talk to.
pub fn note_focus(label: &str, focused: bool) {
    if !focused {
        return;
    }
    if label == "main" || is_buddy(label) {
        if let Ok(mut active) = ACTIVE_CHAT.lock() {
            *active = label.to_string();
        }
    }
}

/// The chat window hotkeys and captures should reach.
pub fn active_chat(app: &AppHandle) -> String {
    for (label, window) in app.webview_windows() {
        if (label == "main" || is_buddy(&label)) && window.is_focused().unwrap_or(false) && usable_chat(app, &label) {
            return label;
        }
    }
    let stored = ACTIVE_CHAT.lock().map(|a| a.clone()).unwrap_or_default();
    if !stored.is_empty() && usable_chat(app, &stored) {
        stored
    } else {
        "main".into()
    }
}

static PTT_TARGET: Mutex<String> = Mutex::new(String::new());

/// Push-to-talk session: which chat records (the one picked on press) and which chat is
/// currently selected (arrows move it while the key is held). The recorder keeps the
/// microphone for the whole hold, so switching never drops audio; on release the
/// transcript is handed to the selected chat.
struct PttSession {
    active: bool,
    recorder: String,
    target: String,
}

static PTT: Mutex<PttSession> = Mutex::new(PttSession { active: false, recorder: String::new(), target: String::new() });
/// The chat picked by the last push-to-talk hold (after any arrow switches); the default next time.
static PTT_LAST: Mutex<String> = Mutex::new(String::new());

/// Sidekix chat windows left to right on screen: ("label", center x).
fn chats_left_to_right(app: &AppHandle) -> Vec<(String, f64)> {
    let mut list: Vec<(String, f64)> = app
        .webview_windows()
        .into_iter()
        .filter(|(label, w)| usable_chat(app, label) && w.is_visible().unwrap_or(false))
        .filter_map(|(label, w)| {
            let pos = w.outer_position().ok()?;
            let size = w.outer_size().ok()?;
            Some((label, pos.x as f64 + size.width as f64 / 2.0))
        })
        .collect();
    list.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal).then(a.0.cmp(&b.0)));
    list
}

/// The Sidekix chat window under the mouse cursor, if any.
fn hovered_chat(app: &AppHandle) -> Option<String> {
    let cursor = app.cursor_position().ok()?;
    for (label, w) in app.webview_windows() {
        if !usable_chat(app, &label) || !w.is_visible().unwrap_or(false) {
            continue;
        }
        let (Ok(pos), Ok(size)) = (w.outer_position(), w.outer_size()) else { continue };
        let (x0, y0) = (pos.x as f64, pos.y as f64);
        if cursor.x >= x0 && cursor.x < x0 + size.width as f64 && cursor.y >= y0 && cursor.y < y0 + size.height as f64 {
            return Some(label);
        }
    }
    None
}

/// Pure selection rule, unit tested below.
/// 1. a focused Sidekix chat, 2. the chat under the mouse, 3. the last push-to-talk chat,
/// 4. the last focused chat, 5. main.
fn choose_ptt_target(focused: Option<&str>, hovered: Option<&str>, last_ptt: &str, last_focus: &str, usable: &dyn Fn(&str) -> bool) -> String {
    if let Some(f) = focused.filter(|l| usable(l)) {
        return f.to_string();
    }
    if let Some(h) = hovered.filter(|l| usable(l)) {
        return h.to_string();
    }
    if !last_ptt.is_empty() && usable(last_ptt) {
        return last_ptt.to_string();
    }
    if !last_focus.is_empty() && usable(last_focus) {
        return last_focus.to_string();
    }
    "main".into()
}

/// Next chat in screen order, wrapping around. dir = -1 (left) or +1 (right).
fn step_target(order: &[String], current: &str, dir: i32) -> Option<String> {
    if order.len() < 2 {
        return None;
    }
    let n = order.len() as i32;
    let i = order.iter().position(|l| l == current).map(|i| i as i32).unwrap_or(0);
    Some(order[(i + dir).rem_euclid(n) as usize].clone())
}

fn pick_ptt_target(app: &AppHandle) -> String {
    let focused = app
        .webview_windows()
        .into_iter()
        .find(|(label, w)| (label == "main" || is_buddy(label)) && w.is_focused().unwrap_or(false) && usable_chat(app, label))
        .map(|(label, _)| label);
    let hovered = hovered_chat(app);
    let last_ptt = PTT_LAST.lock().map(|t| t.clone()).unwrap_or_default();
    let last_focus = ACTIVE_CHAT.lock().map(|a| a.clone()).unwrap_or_default();
    choose_ptt_target(focused.as_deref(), hovered.as_deref(), &last_ptt, &last_focus, &|l| usable_chat(app, l))
}

/// Push-to-talk: the press picks ONE chat (focused, else hovered, else last used, else main).
/// The release goes to the chat that started recording; that chat hands the transcript on
/// to the selected chat if arrows moved the selection.
pub fn ptt_chat(app: &AppHandle, pressed: bool) -> String {
    if pressed {
        let target = pick_ptt_target(app);
        if let Ok(mut s) = PTT.lock() {
            s.active = true;
            s.recorder = target.clone();
            s.target = target.clone();
        }
        crate::rshift::log(app, &format!("ptt target: {target}"));
        ptt_arrows::watch(app);
        return target;
    }
    ptt_arrows::stop();
    let mut recorder = String::new();
    let mut target = String::new();
    if let Ok(mut s) = PTT.lock() {
        s.active = false;
        recorder = std::mem::take(&mut s.recorder);
        target = std::mem::take(&mut s.target);
    }
    if !target.is_empty() && usable_chat(app, &target) {
        if let Ok(mut last) = PTT_LAST.lock() {
            *last = target;
        }
    }
    if !recorder.is_empty() && usable_chat(app, &recorder) {
        recorder
    } else {
        "main".into()
    }
}

/// Push-to-talk cancelled (another key during the hold): forget the session, tell the
/// selected chat to drop its listening look if arrows moved away from the recorder.
pub fn ptt_cancelled(app: &AppHandle) -> String {
    ptt_arrows::stop();
    let (recorder, target) = if let Ok(mut s) = PTT.lock() {
        s.active = false;
        (std::mem::take(&mut s.recorder), std::mem::take(&mut s.target))
    } else {
        (String::new(), String::new())
    };
    if !target.is_empty() && target != recorder && usable_chat(app, &target) {
        let _ = app.emit_to(target.as_str(), "ptt-unselect", ());
    }
    if !recorder.is_empty() && usable_chat(app, &recorder) {
        recorder
    } else {
        "main".into()
    }
}

/// Left/Right arrow while push-to-talk is held: move the selection one chat left/right.
pub fn ptt_step(app: &AppHandle, dir: i32) {
    let order: Vec<String> = chats_left_to_right(app).into_iter().map(|(l, _)| l).collect();
    let (old, new) = {
        let Ok(mut s) = PTT.lock() else { return };
        if !s.active {
            return;
        }
        let Some(next) = step_target(&order, &s.target, dir) else { return };
        if next == s.target {
            return;
        }
        let old = std::mem::replace(&mut s.target, next.clone());
        (old, next)
    };
    crate::rshift::log(app, &format!("ptt arrow {} -> {new}", if dir < 0 { "left" } else { "right" }));
    let _ = app.emit_to(old.as_str(), "ptt-unselect", ());
    let _ = app.emit_to(new.as_str(), "ptt-select", ());
}

/// Which chat should get the transcript: the chat selected when the key was released,
/// unless that is the recorder itself (then empty = handle it here).
#[tauri::command]
pub fn ptt_selected(app: AppHandle, window: tauri::WebviewWindow) -> String {
    let target = PTT_LAST.lock().map(|t| t.clone()).unwrap_or_default();
    if target.is_empty() || !usable_chat(&app, &target) || target == window.label() {
        String::new()
    } else {
        target
    }
}

/// The recording chat hands its transcript to the chat selected at release.
#[tauri::command]
pub fn ptt_deliver(app: AppHandle, target: String, text: String) -> Result<(), String> {
    if !usable_chat(&app, &target) {
        return Err("that sidekick is gone".into());
    }
    crate::rshift::log(&app, &format!("ptt voice delivered to {target}"));
    app.emit_to(target.as_str(), "ptt-voice", text).map_err(|e| e.to_string())
}

/// macOS: while push-to-talk is held, poll the Left/Right arrow keys (no event tap needed, and
/// nothing is intercepted, so arrows work normally when push-to-talk is not held).
mod ptt_arrows {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    static WATCHING: AtomicBool = AtomicBool::new(false);

    #[cfg(target_os = "macos")]
    pub fn watch(app: &AppHandle) {
        if WATCHING.swap(true, Ordering::SeqCst) {
            return;
        }
        let app = app.clone();
        std::thread::spawn(move || {
            const LEFT: u16 = 123;
            const RIGHT: u16 = 124;
            let down = |key: u16| crate::macos_win::key_down(key);
            let (mut left_was, mut right_was) = (down(LEFT), down(RIGHT));
            while WATCHING.load(Ordering::SeqCst) {
                std::thread::sleep(std::time::Duration::from_millis(25));
                let (left, right) = (down(LEFT), down(RIGHT));
                if left && !left_was {
                    ptt_step(&app, -1);
                }
                if right && !right_was {
                    ptt_step(&app, 1);
                }
                left_was = left;
                right_was = right;
            }
        });
    }

    #[cfg(not(target_os = "macos"))]
    pub fn watch(_app: &AppHandle) {}

    pub fn stop() {
        WATCHING.store(false, Ordering::SeqCst);
    }
}

/// Remember which chat started a snip, so the snip result goes back to it.
pub fn note_snip_start(app: &AppHandle) {
    let target = active_chat(app);
    if let Ok(mut snip) = SNIP_TARGET.lock() {
        *snip = target;
    }
}

/// The snip overlay hands its result to the chat that started it.
#[tauri::command]
pub fn snip_target(app: AppHandle) -> String {
    let stored = SNIP_TARGET.lock().map(|s| s.clone()).unwrap_or_default();
    if !stored.is_empty() && usable_chat(&app, &stored) {
        stored
    } else {
        "main".into()
    }
}

/// Where a tool approval ask for `request_id` should appear.
pub fn approval_target(app: &AppHandle, request_id: u32) -> String {
    let label = chat_for_request(request_id);
    if usable_chat(app, &label) {
        label
    } else {
        "main".into()
    }
}

// Per-buddy melded window chain, published by the buddy stage and read by its chat window.
static CHAINS: Mutex<Option<std::collections::HashMap<String, serde_json::Value>>> = Mutex::new(None);

#[tauri::command]
pub fn buddy_chain_set(app: AppHandle, window: WebviewWindow, chain: serde_json::Value) -> Result<(), String> {
    let label = window.label().to_string();
    let buddy = if is_buddy(&label) { label.clone() } else if is_buddy_chat(&label) { buddy_label_for_chat(&label) } else { return Ok(()); };
    if let Ok(mut chains) = CHAINS.lock() {
        chains.get_or_insert_with(Default::default).insert(buddy.clone(), chain.clone());
    }
    let _ = app.emit_to(chat_label_for(&buddy), "buddy-chain", chain.clone());
    let _ = app.emit_to(buddy.as_str(), "buddy-chain", chain);
    Ok(())
}

#[tauri::command]
pub fn buddy_chain_get(window: WebviewWindow) -> serde_json::Value {
    let label = window.label().to_string();
    let buddy = if is_buddy(&label) { label.clone() } else if is_buddy_chat(&label) { buddy_label_for_chat(&label) } else { return serde_json::json!([]); };
    CHAINS
        .lock()
        .ok()
        .and_then(|c| c.as_ref().and_then(|m| m.get(&buddy).cloned()))
        .unwrap_or_else(|| serde_json::json!([]))
}

pub fn forget_chain(buddy: &str) {
    if let Ok(mut chains) = CHAINS.lock() {
        if let Some(map) = chains.as_mut() {
            map.remove(buddy);
        }
    }
}

#[cfg(test)]
mod parity_tests {
    use super::*;

    #[test]
    fn request_ids_map_back_to_their_chat_window() {
        assert_eq!(chat_for_request(1), "main");
        assert_eq!(chat_for_request(999_999), "main");
        assert_eq!(chat_for_request(1_100_001), "buddy-1");
        assert_eq!(chat_for_request(1_200_042), "buddy-2");
        assert_eq!(chat_for_request(1_300_007), "buddy-3");
    }

    #[test]
    fn chat_labels_round_trip() {
        let all = |_: &str| true;
        assert_eq!(choose_ptt_target(Some("buddy-2"), Some("buddy-1"), "buddy-3", "main", &all), "buddy-2");
        assert_eq!(choose_ptt_target(None, Some("buddy-1"), "buddy-3", "main", &all), "buddy-1");
        assert_eq!(choose_ptt_target(None, None, "buddy-3", "main", &all), "buddy-3");
        assert_eq!(choose_ptt_target(None, None, "", "buddy-2", &all), "buddy-2");
        assert_eq!(choose_ptt_target(None, None, "", "", &all), "main");
        // a dismissed buddy is skipped
        let gone = |l: &str| l != "buddy-3";
        assert_eq!(choose_ptt_target(None, None, "buddy-3", "main", &gone), "main");
        let order: Vec<String> = ["main", "buddy-1", "buddy-2"].iter().map(|s| s.to_string()).collect();
        assert_eq!(step_target(&order, "buddy-2", 1).as_deref(), Some("main"));
        assert_eq!(step_target(&order, "main", -1).as_deref(), Some("buddy-2"));
        assert_eq!(step_target(&order, "main", 1).as_deref(), Some("buddy-1"));
        assert_eq!(step_target(&order[..1], "main", 1), None);
        assert_eq!(chat_label_for("buddy-4"), "buddychat-4");
        assert_eq!(buddy_label_for_chat("buddychat-4"), "buddy-4");
    }
}

// ---------------------------------------------------------------------------
// Unified spawned companions: each buddy-N window is a full Sidekix companion window that
// expands into its own chat exactly like main. Its window mode is kept per buddy here; main
// keeps using AppState.
// ---------------------------------------------------------------------------

static MODES: Mutex<Option<std::collections::HashMap<String, crate::layout::WindowMode>>> = Mutex::new(None);

/// The window mode of a companion window (main or buddy-N).
pub fn window_mode(app: &AppHandle, label: &str) -> crate::layout::WindowMode {
    if is_buddy(label) {
        return MODES
            .lock()
            .ok()
            .and_then(|m| m.as_ref().and_then(|m| m.get(label).copied()))
            .unwrap_or(crate::layout::WindowMode::Orb);
    }
    app.state::<crate::AppState>()
        .inner
        .lock()
        .map(|runtime| runtime.mode)
        .unwrap_or(crate::layout::WindowMode::Orb)
}

/// Remember a companion window's mode.
pub fn set_window_mode_for(app: &AppHandle, label: &str, mode: crate::layout::WindowMode) {
    if is_buddy(label) {
        if let Ok(mut modes) = MODES.lock() {
            modes.get_or_insert_with(Default::default).insert(label.to_string(), mode);
        }
        return;
    }
    if let Ok(mut runtime) = app.state::<crate::AppState>().inner.lock() {
        runtime.mode = mode;
    }
}

pub fn forget_mode(label: &str) {
    if let Ok(mut modes) = MODES.lock() {
        if let Some(m) = modes.as_mut() {
            m.remove(label);
        }
    }
}

/// Settings > Desktop crew: open this companion's own chat inside its own window, the same
/// way clicking the main companion opens the main chat.
static PENDING_HANDOFF: std::sync::LazyLock<Mutex<std::collections::HashMap<String, String>>> =
    std::sync::LazyLock::new(|| Mutex::new(std::collections::HashMap::new()));

/// Spawn a new desktop sidekick for a Web-linked CDP handoff and return (buddy_id, chat_label).
pub async fn spawn_for_handoff(
    app: &AppHandle,
    preferred_skin: Option<&str>,
) -> Result<(String, String), String> {
    let skin = match preferred_skin.map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) => clean_skin(s),
        None => {
            let main_skin = crate::settings::load(app)
                .map(|s| s.skin)
                .unwrap_or_else(|_| crate::settings::DEFAULT_SKIN.into());
            let mut candidate = next_crew_skin(&main_skin, &list());
            // Both "inok-coral" and "grok-bot" display as "Grok" on the Dynamic Island;
            // pick a distinct companion skin so spawned Web-linked sidekicks are visually distinct.
            if main_skin == "inok-coral" && candidate == "grok-bot" {
                let mut augmented = list();
                augmented.push(BuddyInfo {
                    id: "__reserve_grok".into(),
                    skin: "grok-bot".into(),
                });
                candidate = next_crew_skin(&main_skin, &augmented);
            }
            candidate
        }
    };
    let label = spawn_one_returning_id(app, &skin)?;
    changed(app);
    Ok((label.clone(), label))
}

/// Queue and emit an autonomous handoff prompt to a sidekick window (race-free on fresh spawn).
pub fn deliver_handoff_prompt(
    app: &AppHandle,
    target_label: &str,
    mission_prompt: &str,
) -> Result<(), String> {
    if let Ok(mut q) = PENDING_HANDOFF.lock() {
        q.insert(target_label.to_string(), mission_prompt.to_string());
    }
    let _ = app.emit_to(target_label, "instant-handoff-prompt", mission_prompt.to_string());
    Ok(())
}

/// Consume any queued handoff mission prompt for the calling window (called on mount & on event).
#[tauri::command]
pub fn buddy_take_handoff(window: WebviewWindow) -> Option<String> {
    let label = window.label().to_string();
    PENDING_HANDOFF.lock().ok().and_then(|mut q| q.remove(&label))
}

#[tauri::command]
pub fn buddy_request_chat(app: AppHandle, id: String) -> Result<(), String> {
    if !is_buddy(&id) || app.get_webview_window(&id).is_none() {
        return Err("That companion is not on the desktop.".into());
    }
    app.emit_to(id.as_str(), "buddy-open-chat", ()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod crew_hotkey_tests {
    use super::*;

    fn crew(items: &[(&str, &str)]) -> Vec<BuddyInfo> {
        items.iter().map(|(id, skin)| BuddyInfo { id: id.to_string(), skin: skin.to_string() }).collect()
    }

    #[test]
    fn spawn_cycles_through_looks_not_on_screen() {
        let mut out: Vec<BuddyInfo> = vec![];
        let mut skins = vec![];
        for i in 1..=3 {
            let skin = next_crew_skin("grok-bot", &out);
            skins.push(skin.clone());
            out.push(BuddyInfo { id: format!("buddy-{i}"), skin });
        }
        assert_eq!(skins, ["tama", "visi", "tension"]);
        // A dismissed look comes back before newer ones.
        out.remove(1);
        assert_eq!(next_crew_skin("grok-bot", &out), "visi");
    }

    #[test]
    fn spawn_skips_the_main_skin_and_hidden_mods() {
        assert_eq!(next_crew_skin("tama", &[]), "grok-bot");
        for removed in ["art", "ditto", "droid", "wink-tilt", "wink-giddy"] {
            assert!(!CREW_SKINS.contains(&removed), "{removed} was removed");
        }
        assert!(!CREW_SKINS.contains(&"grok-blue"));
    }

    #[test]
    fn dismiss_picks_focused_then_latest_and_never_main() {
        let c = crew(&[("buddy-2", "tama"), ("buddy-5", "visi"), ("buddy-3", "tension")]);
        assert_eq!(dismiss_target(&c, None).as_deref(), Some("buddy-5"));
        assert_eq!(dismiss_target(&c, Some("buddy-2")).as_deref(), Some("buddy-2"));
        assert_eq!(dismiss_target(&c, Some("main")).as_deref(), Some("buddy-5"));
        assert_eq!(dismiss_target(&[], None), None);
        assert_eq!(dismiss_target(&[], Some("main")), None);
    }
}
