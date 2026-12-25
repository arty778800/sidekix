//! Sidekix's Rust side: the window, the tray, the hotkeys, and the calls to Grok.
//!
//! The React code draws the orb. This file is the part that has to talk to
//! Windows: keep the window on top, hide it, sit in the tray, and start the
//! background jobs (PC status, fullscreen fade).

mod actions;
mod approval;
mod arrange;
mod buddies;
mod apps;
mod brain;
mod cdp;
mod chat;
mod chess_loop;
mod companion_click;
mod db;
mod diag;
mod connectors;
mod circle;
mod clickpath;
#[cfg(target_os = "windows")]
mod dropfix;
mod engage;
mod fast_open;
mod fast_play;
mod fast_scroll;
mod app_probe;
mod cdp_macro;
mod cdp_mcp;
mod instant_actions;
mod files;
mod fullscreen;
mod help;
mod history;
mod island;
mod latch;
#[cfg(target_os = "macos")]
mod chrome_user;
mod macos_win;
mod markitdown;
mod local;
#[cfg(target_os = "linux")]
mod x11;
mod layout;
mod mcp;
mod media;
mod overlay;
mod resize_cover;
mod pick;
mod acp_cli;
mod redact;
mod responses;
mod rshift;
mod selection;
mod settings;
mod snip;
mod stats;
mod task_perms;
mod tip;
mod tools;
mod perms;
mod piano_map;
mod playbook;
mod learned_allow;
mod dialogs;
mod voice;
mod ui_tree;
mod winctx;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use layout::WindowMode;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};
use tauri_plugin_notification::NotificationExt;

/// Flags the hotkey, the tray, and the fullscreen check all share.
struct Runtime {
    /// the user hid the orb on purpose. Don't pop it back.
    user_hidden: bool,
    /// We hid it because a game was fullscreen. Show it when the game closes.
    auto_hidden: bool,
    /// the user asked to see the orb while a game was fullscreen.
    pin_visible: bool,
    /// A fade-out is in progress. The hide happens when the animation ends.
    fading: bool,
    /// Which size the window is right now. Needed so the orb doesn't jump.
    mode: WindowMode,
    /// True while the snip overlay is up, so we don't treat it as a game.
    snipping: bool,
}

struct AppState {
    inner: Mutex<Runtime>,
    /// PNG from the last snip capture. The overlay window reads it once.
    snip_png: Mutex<Option<Vec<u8>>>,
    placed: AtomicBool,
    quitting: AtomicBool,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            inner: Mutex::new(Runtime {
                user_hidden: false,
                auto_hidden: false,
                pin_visible: false,
                fading: false,
                mode: WindowMode::Orb,
                snipping: false,
            }),
            snip_png: Mutex::new(None),
            placed: AtomicBool::new(false),
            quitting: AtomicBool::new(false),
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // macOS port: a Finder/Dock launch has a bare PATH; add Homebrew's folders before any thread starts.
    #[cfg(target_os = "macos")]
    mcp::augment_gui_path();
    // v0.8.27: a panic leaves a short crash.log (no paths, no secrets) next to settings.json.
    // Keep settings, chats and logs from an install made under the old name.
    diag::migrate_legacy_config_dir();
    diag::install_panic_hook();
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_notification::init())
        .plugin(
            tauri_plugin_autostart::Builder::new()
                .app_name("Sidekix")
                .build(),
        )
        .on_permission_request(|_webview, kind| {
            // Voice needs the mic. Clipboard actions need a read. Everything
            // else (camera, location) stays denied.
            use tauri::webview::{PermissionKind, PermissionResponse};
            match kind {
                PermissionKind::Microphone | PermissionKind::ClipboardRead => {
                    PermissionResponse::Allow
                }
                _ => PermissionResponse::Deny,
            }
        })
        .manage(AppState::default())
        .manage(tip::TipState::default())
        .manage(pick::PickState::default())
        .setup(|app| {
            setup_tray(app.handle())?;
            sync_hotkeys(app.handle());
            let handle = app.handle().clone();
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(800));
                if let Some(window) = handle.get_webview_window("main") {
                    reveal(&handle, &window);
                }
            });
            start_fullscreen_watch(app.handle().clone());
            stats::start(app.handle().clone());
            rshift::start(app.handle().clone());
            circle::init(app.handle().clone());
            help::init(app.handle().clone());
            perms::init(app.handle().clone());
            db::init(app.handle());
            island::init(app.handle());
            companion_click::start(app.handle());
            winctx::start_watch();
            #[cfg(target_os = "windows")]
            dropfix::start(app.handle().clone());
            brain::sync(app.handle());
            if let Ok(saved) = settings::load(app.handle()) {
                let saved = saved.normalized();
                latch::set_meld_enabled(saved.window_meld);
                layout::set_zoom_pct(saved.companion_scale);
                layout::set_panel_size(saved.panel_width as f64, saved.panel_height as f64);
                layout::set_preferred_panel(saved.panel_width as f64, saved.panel_height as f64);
            }
            // SuperGrok CLI speed-up: pre-warm the subscription CLI session in the background
            // (initialize + session/new) so the first prompt skips the cold start. Never delays launch.
            {
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(1500)).await;
                    let Ok(saved) = settings::load(&handle) else { return };
                    let saved = saved.normalized();
                    if !saved.subscription_cli_enabled {
                        return;
                    }
                    let cli_route = saved.effective_provider_mode() == settings::PROVIDER_SUBSCRIPTION_CLI
                        || saved.companion_provider_overrides.values().any(|v| {
                            let v = v.trim().to_ascii_lowercase();
                            v == settings::PROVIDER_SUBSCRIPTION_CLI
                                || crate::acp_cli::ProviderFlavor::from_id(&v).is_some()
                        });
                    if !cli_route {
                        return;
                    }
                    let host = tools::AppHost::new(handle.clone(), 0);
                    match acp_cli::prewarm(&host, &saved).await {
                        Ok(()) => eprintln!("sidekix: pre-warmed subscription CLI session"),
                        Err(err) => eprintln!("sidekix: CLI pre-warm skipped: {}", err.message),
                    }
                });
            }
            app.manage(media::MediaCtl::start(app.handle().clone()));
            // v0.8.26: MCP connectors. Status changes refresh Settings > Connectors; enabled
            // servers connect in the background.
            {
                let handle = app.handle().clone();
                mcp::set_notifier(move || {
                    let _ = handle.emit("mcp-changed", ());
                });
                if let Ok(dir) = app.path().app_config_dir() {
                    // v0.8.29: the browser connector (Playwright MCP) is added on first launch.
                    let _ = mcp::seed_presets(&dir);
                    tauri::async_runtime::spawn(async move { mcp::connect_enabled(&dir).await });
                }
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // v0.8.7: a monitor or taskbar change (work area) re-checks the collapsed companion.
    if matches!(event, WindowEvent::ScaleFactorChanged { .. }) && window.label() == "main" {
        island::island_sync_layout(window.app_handle().clone());
    }
    if matches!(event, WindowEvent::ScaleFactorChanged { .. } | WindowEvent::Resized(_)) && window.label() == "main" {
        if let Some(webview) = window.app_handle().get_webview_window("main") {
            if let Ok(pos) = webview.outer_position() {
                let (x, y) = clamp_chat_move(&webview, pos.x, pos.y);
                if (x, y) != (pos.x, pos.y) {
                    let _ = webview.set_position(PhysicalPosition::new(x, y));
                }
            }
        }
    }
    if let WindowEvent::Moved(pos) = event {
                // v0.8.4: an OS drag of the panel header must not push the panel off the top.
                if window.label() == "main" || buddies::is_buddy(window.label()) {
                    if let Some(webview) = window.app_handle().get_webview_window(window.label()) {
                        let (x, y) = clamp_chat_move(&webview, pos.x, pos.y);
                        if (x, y) != (pos.x, pos.y) {
                            let _ = webview.set_position(PhysicalPosition::new(x, y));
                        }
                        // v0.8.9: the companion was dragged; its foot is the anchor for the next layout.
                        let mode = buddies::window_mode(&webview.app_handle().clone(), webview.label());
                        layout::note_moved(&webview, mode);
                    }
                }
            }
            if let WindowEvent::Destroyed = event {
                buddies::on_destroyed(window.app_handle(), window.label());
            }
            if let WindowEvent::Focused(focused) = event {
                buddies::note_focus(window.label(), *focused);
            }
            if let WindowEvent::CloseRequested { api, .. } = event {
                if buddies::is_buddy_chat(window.label()) {
                    api.prevent_close();
                    let _ = window.hide();
                    return;
                }
                if window.label() != "main" {
                    return;
                }
                let app = window.app_handle();
                if app.state::<AppState>().quitting.load(Ordering::SeqCst) {
                    return;
                }
                api.prevent_close();
                mark_user_hidden(app);
                let _ = window.hide();
                let _ = app.emit("presence", "in");
            }
        })
        .invoke_handler(tauri::generate_handler![
            orb_ready,
            orb_layout,
            set_window_mode,
            reveal_window,
            drag_window,
            orb_bounds,
            orb_move,
            orb_cursor,
            orb_drag_step,
            chat_drag_step,
            save_rest_x,
            panel_size,
            set_panel_override,
            orb_log,
            hotkeys_suspend,
            hotkeys_resume,
            hotkey_failures,
            quit_app,
            toggle_orb,
            save_settings,
            open_app_by_name,
            end_snip,
            take_snip_image,
            settings::get_settings,
            history::load_tabs,
            history::save_tabs,
            pick::pick_open,
            pick::pick_current,
            pick::pick_ready,
            pick::pick_done,
            selection::copy_selection,
            history::load_history,
            history::save_history,
            history::clear_history,
            db::db_status,
            db::search_messages,
            instant_actions::instant_actions_list,
            instant_actions::instant_actions_upsert,
            instant_actions::instant_actions_delete,
            instant_actions::instant_actions_set_enabled,
            instant_actions::instant_actions_set_tier,
            instant_actions::instant_actions_stats,
            instant_actions::instant_actions_discover_apps,
            instant_actions::instant_actions_recipes,
            instant_actions::instant_actions_recipe_packs,
            instant_actions::instant_actions_generate_app_pack,
            instant_actions::instant_actions_delete_app_pack,
            instant_actions::instant_actions_install_recipe,
            instant_actions::instant_actions_promote_tool,
            instant_actions::instant_actions_try_run,
            instant_actions::instant_actions_test,
            instant_actions::instant_actions_record_tool_use,
            instant_actions::instant_actions_tool_counts,
            island::island_get_state,
            island::island_update_attention,
            island::island_set_expanded,
            island::island_sync_layout,
            island::island_haptic,
            island::island_open_sidekix,
            island::island_open_buddy,
            island::island_buddy_event,
            island::island_drop_files,
            island::island_set_hit_rect,
            island::island_media_command,
            island::island_log_client,
            chat::ask_grok,
            responses::test_api_key,
            acp_cli::cli_auth_status,
            acp_cli::cli_start_login,
            acp_cli::cli_restart_warm_session,
            acp_cli::list_cli_providers,
            buddies::buddy_provider_overrides,
            buddies::buddy_set_provider_override,
            buddies::buddy_toggle_chat,
            buddies::buddy_open_chat,
            buddies::buddy_request_chat,
            buddies::buddy_take_handoff,
            companion_click::companion_hit_regions,
            chess_loop::stop_chess_loop,
            buddies::buddy_chat_hide,
            buddies::buddy_chat_info,
            buddies::buddy_chain_set,
            buddies::buddy_chain_get,
            buddies::snip_target,
            buddies::ptt_selected,
            buddies::ptt_deliver,
            voice::transcribe,
            voice::speak,
            files::read_drop,
            files::file_info,
            markitdown::doc_to_markdown,
            local::local_models,
            local::local_test,
            local::local_status,
            platform_caps,
            tools::answer_permission,
            tools::workspace_path,
            perms::permissions_get,
            perms::permissions_set_rules,
            perms::permissions_set_tool,
            perms::permissions_set_workspace,
            perms::permissions_add_folder,
            perms::permissions_remove_folder,
            perms::permissions_clear_activity,
            perms::permissions_open_workspace,
            connectors::connectors_get,
            connectors::connectors_save,
            connectors::connectors_remove,
            connectors::connectors_add_browser,
            connectors::connectors_set_enabled,
            connectors::connectors_reconnect,
            connectors::connectors_set_tool,
            connectors::connectors_set_approval,
            connectors::connectors_test,
            connectors::connectors_import,
            task_perms::get_task_permission_overrides,
            task_perms::revoke_task_permission_override,
            task_perms::clear_task_permission_overrides,
            playbook::list_playbooks,
            playbook::delete_playbook,
            learned_allow::get_learned_allows,
            learned_allow::remove_learned_allow_entry,
            learned_allow::clear_learned_allows_all,
            #[cfg(target_os = "windows")]
            dropfix::drop_log,
            files::save_document,
            files::doc_read,
            files::doc_open,
            files::doc_reveal,
            files::doc_save_to,
            notify_user,
            request_snip,
            analyze_window,
            preview_target,
            screen_glow,
            chat::cancel_request,
            help::offer_current,
            help::offer_place,
            help::offer_answer,
            media::media_get,
            media::media_control,
            tip::tip_show,
            tip::tip_current,
            tip::tip_hide,
            tip::tip_place,
            stats::app_version,
            latch::latch_probe,
            latch::latch_preview_off,
            latch::latch_attach,
            latch::latch_detach,
            cdp::cdp_launch_chrome,
            cdp::cdp_web_link_status,
            cdp::cdp_rebind,
            latch::latch_hold,
            latch::latch_watch,
            latch::latch_next_target,
            latch::latch_read,
            latch::meld_current,
            buddies::buddy_spawn,
            buddies::buddy_spawn_next,
            buddies::buddy_dismiss_one,
            buddies::buddy_spawn_many,
            buddies::buddy_list,
            buddies::buddy_self,
            buddies::buddy_layout,
            buddies::buddy_set_skin,
            buddies::buddy_dismiss,
            buddies::buddy_dismiss_all,
            buddies::buddy_open_settings,
            open_macos_permission_pane,
            macos_permission_status,
            tools::answer_question,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Sidekix")
        .run(|_app_handle, event| {
            if matches!(event, tauri::RunEvent::Exit) {
                chess_loop::stop_active();
                acp_cli::shutdown_warm_session_sync();
            }
        });
}

fn setup_tray(app: &tauri::AppHandle) -> tauri::Result<()> {
    let show = MenuItem::with_id(app, "show-hide", "Show / Hide", true, None::<&str>)?;
    let quit_item = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &quit_item])?;
    let Some(icon) = app.default_window_icon().cloned() else {
        eprintln!("Sidekix: the window icon is missing, so the tray icon was not created.");
        return Ok(());
    };
    TrayIconBuilder::with_id("orb")
        .icon(icon)
        .tooltip("Sidekix")
        .menu(&menu)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show-hide" => toggle_window(app),
            "quit" => exit_app(app),
            _ => {}
        })
        .build(app)?;
    Ok(())
}

/// Register every shortcut from Settings. Called at startup and after every save, so a change in
/// the form takes effect immediately.
///
/// v0.8.15: any chord is accepted. Combinations and single keys go to the global-shortcut plugin;
/// bare modifiers ("Right Ctrl") go to the low-level keyboard hook (rshift.rs); a chord Windows
/// refuses is logged to ptt.log and reported to Settings (`hotkey_failures`).
fn sync_hotkeys(app: &tauri::AppHandle) {
    let settings = settings::load(app).unwrap_or_default().normalized();
    rshift::TALK_ENABLED.store(settings.ptt_right_shift, Ordering::SeqCst);
    // v0.8.13: while Settings is recording a new shortcut, nothing is registered.
    if rshift::SUSPENDED.load(Ordering::SeqCst) {
        return;
    }
    if let Err(err) = app.global_shortcut().unregister_all() {
        eprintln!("Sidekix: could not clear hotkeys ({err}).");
    }
    rshift::bare_clear();
    if let Ok(mut failed) = FAILED.lock() {
        failed.clear();
    }
    // v0.8.20: every shortcut comes from the one action list (src/actions.json) plus what the user set.
    // Setting and gesture rows (circle, Right Shift talk...) have no key to bind.
    for def in actions::all() {
        if def.setting.is_some() {
            continue;
        }
        if def.id == "analyze" && !settings.allow_window_analysis {
            continue;
        }
        let chord = settings.chord_for(&def.id);
        if chord.trim().is_empty() {
            if def.hotkey.is_some() {
                rshift::log(app, &format!("shortcut for {}: none", def.id));
            }
            continue;
        }
        bind(app, &def.id, &chord);
    }
    circle::ENABLED.store(settings.circle_snip, Ordering::SeqCst);
    help::ENABLED.store(settings.offer_help && settings.allow_window_analysis, Ordering::SeqCst);
    rshift::mouse_hook_changed();
}

/// A shortcut Windows would not register: the chord as saved, and why.
#[derive(Clone, serde::Serialize)]
struct HotkeyFailure {
    chord: String,
    reason: String,
}

static FAILED: Mutex<Vec<HotkeyFailure>> = Mutex::new(Vec::new());

fn bind(app: &tauri::AppHandle, id: &str, chord: &str) {
    let chord = chord.trim();
    if chord.is_empty() {
        rshift::log(app, &format!("shortcut for {id}: none"));
        return;
    }
    if let Some(index) = rshift::bare_index(chord) {
        if index == rshift::RIGHT_SHIFT && id == "talk" {
            // Right Shift as push-to-talk is the hold-to-talk hook that is always installed.
            rshift::TALK_ENABLED.store(true, Ordering::SeqCst);
            rshift::log(app, "shortcut for talk: Right Shift (hold-to-talk hook)");
        } else {
            rshift::bare_bind(index, id);
            rshift::log(app, &format!("bare key bound: {chord} -> {id} (keyboard hook, tap{})", if id == "talk" { ", hold to talk" } else { "" }));
        }
        return;
    }
    if let Err(reason) = register(app, id, chord) {
        if let Ok(mut failed) = FAILED.lock() {
            failed.push(HotkeyFailure { chord: chord.to_string(), reason });
        }
    }
}

/// What a shortcut does. `pressed` is false for the key-up of a held shortcut (only push-to-talk uses it).
///
/// v0.8.20: dispatch is by action id. The few actions Rust runs itself name a `native` handler in
/// src/actions.json; every other action is run by the page through the `ability` event.
fn run_hotkey(app: &tauri::AppHandle, id: &str, pressed: bool) {
    let Some(def) = actions::get(id) else {
        return;
    };
    match def.native.as_deref() {
        Some("toggle") => {
            if pressed {
                toggle_window(app);
            }
        }
        Some("talk") => {
            // Hold to record, release to send. The page owns the microphone.
            rshift::log(app, if pressed { "talk shortcut pressed -> ptt start" } else { "talk shortcut released -> ptt stop" });
            let _ = app.emit_to(buddies::ptt_chat(app, pressed), "ptt", pressed);
        }
        Some("snip") => {
            if pressed {
                start_snip(app);
            }
        }
        Some("analyze") => {
            if pressed {
                // The hotkey means the window in front right now, picked before Sidekix shows.
                let target = winctx::current_target();
                let app = app.clone();
                thread::spawn(move || send_shot(&app, target, true));
            }
        }
        Some("palette") => {
            if pressed {
                open_for_page(app);
                let _ = app.emit_to(buddies::active_chat(app), "open-palette", ());
            }
        }
        Some("selection") => {
            // Copy the highlighted text, then the page asks what to do with it (or does the
            // one thing this action means: explain, summarize, translate, rewrite).
            if pressed {
                let app = app.clone();
                let pick = def.pick.clone();
                thread::spawn(move || match selection::copy(&app) {
                    Ok(Some(text)) => {
                        let _ = app.emit_to(buddies::active_chat(&app), "selection", serde_json::json!({ "text": text, "pick": pick }));
                    }
                    Ok(None) => notify(&app, "Sidekix", "Highlight some text first, then press the shortcut."),
                    Err(err) => notify(&app, "Sidekix", &err),
                });
            }
        }
        // Desktop crew shortcuts run in Rust, so they work whichever chat is active.
        Some("spawn-sidekick") => {
            if pressed {
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    if let Err(err) = buddies::spawn_next(app).await {
                        eprintln!("Sidekix: {err}");
                    }
                });
            }
        }
        Some("dismiss-sidekick") => {
            if pressed {
                buddies::dismiss_one(app);
            }
        }
        _ => {
            if pressed {
                if def.panel {
                    open_for_page(app);
                }
                let _ = app.emit_to(buddies::active_chat(app), "ability", id.to_string());
            }
        }
    }
}

/// A tapped bare modifier (see rshift.rs): run the shortcut it is bound to.
pub(crate) fn run_bare_hotkey(app: &tauri::AppHandle, id: &str) {
    run_hotkey(app, id, true);
}

/// The chord as the shortcut parser wants it ("Win" is "Super").
fn accelerator(chord: &str) -> String {
    settings::canonical_chord(chord)
}

fn register(app: &tauri::AppHandle, id: &str, chord: &str) -> Result<(), String> {
    let accel = accelerator(chord);
    let id = id.to_string();
    let result = app.global_shortcut().on_shortcut(accel.as_str(), move |app, _shortcut, event| {
        run_hotkey(app, &id, event.state() == ShortcutState::Pressed);
    });
    match result {
        Ok(()) => {
            rshift::log(app, &format!("hotkey registered: {chord}"));
            Ok(())
        }
        Err(err) => {
            let reason = err.to_string();
            eprintln!("Sidekix: could not register {chord} ({reason}).");
            rshift::log(app, &format!("hotkey NOT registered: {chord} ({reason})"));
            Err(reason)
        }
    }
}
fn start_fullscreen_watch(app: tauri::AppHandle) {
    thread::spawn(move || {
        loop {
            thread::sleep(Duration::from_secs(1));
            tick_fullscreen(&app);
        }
    });
}

fn reveal(app: &tauri::AppHandle, window: &WebviewWindow) {
    if app.state::<AppState>().placed.swap(true, Ordering::SeqCst) {
        return;
    }
    let rest_x = settings::load(app).ok().and_then(|s| s.orb_rest_x);
    if let Err(err) = layout::seat_collapsed(app, window, rest_x) {
        eprintln!("Sidekix: could not place the window: {err}");
    }
    let _ = window.set_always_on_top(true);
    let _ = window.set_background_color(Some(tauri::window::Color(0, 0, 0, 0)));

    let autohide = settings::load(app)
        .map(|s| s.autohide_fullscreen)
        .unwrap_or(true);
    if autohide && fullscreen::other_app_is_fullscreen(window) {
        let state = app.state::<AppState>();
        let mut runtime = state.inner.lock().expect("orb state");
        runtime.auto_hidden = true;
        eprintln!("Sidekix: staying hidden because another app is fullscreen");
        return;
    }
    let _ = window.show();
}

/// v0.8.9: the current layout from `arrange`, for the page to place the slot and panel.
#[tauri::command]
fn orb_layout(app: tauri::AppHandle, window: WebviewWindow) -> Option<layout::PageLayout> {
    if let Some(page) = layout::last_page_layout(window.label()) {
        return Some(page);
    }
    let mode = buddies::window_mode(&app, window.label());
    let foot = layout::anchor_foot(&window, mode)?;
    layout::place_arranged(&app, &window, mode, foot).ok()
}

#[tauri::command]
fn orb_ready(app: tauri::AppHandle, window: WebviewWindow) -> Result<(), String> {
    // Spawned companions are placed and shown by buddies.rs; never seat them as the main orb.
    if buddies::is_buddy(window.label()) {
        return Ok(());
    }
    reveal(&app, &window);
    Ok(())
}

#[tauri::command]
fn set_window_mode(app: tauri::AppHandle, window: WebviewWindow, mode: String) -> Result<String, String> {
    let label = window.label().to_string();
    let prev = buddies::window_mode(&app, &label);
    let mut next = WindowMode::parse(&mode);
    if next.is_chat() {
        if prev.is_chat() {
            return Ok(prev.name().to_string());
        }
        // Near the bottom of the screen (on the taskbar) the chat opens upward.
        next = if layout::chat_opens_up(&window, prev) {
            WindowMode::ChatUp
        } else {
            WindowMode::Chat
        };
    }
    if prev == next {
        return Ok(next.name().to_string());
    }
    buddies::set_window_mode_for(&app, &label, next);
    // v0.8.9: one layout function places the window for every mode, anchored at the
    // companion's foot, which stays where it is on the screen.
    let mut foot = layout::anchor_foot(&window, prev);
    // Opening the chat: unless the companion is melded to a window, seat its foot on the
    // taskbar line. Clicked mid-bounce it may be in the air, and it must never sit below.
    if next.is_chat() && !latch::is_latched_owner(&label) {
        if let (Some(f), Some((work, dpi))) = (foot.as_mut(), layout::work_and_dpi(&window)) {
            f.1 = crate::arrange::seat_foot_y(work, dpi);
        }
    }
    // Windows: snapshot the companion onto a tiny topmost cover and cloak the main HWND across
    // the resize so DWM never paints the stale WebView2 DirectComposition surface at the wrong
    // corner (high-up ghost on open, transparent blink on close). macOS is a no-op.
    let cover = if prev == WindowMode::Orb {
        window.outer_position().ok().zip(window.outer_size().ok()).map(|(p, s)| (p.x, p.y, s.width as i32, s.height as i32))
    } else {
        foot.and_then(|f| layout::collapsed_rect(&window, f))
    };
    if let Some((cx, cy, cw, ch)) = cover {
        resize_cover::begin(&window, cx, cy, cw, ch);
    }
    let placed = match foot {
        Some(foot) => layout::place_arranged(&app, &window, next, foot).map(|_| ()),
        None => layout::apply_mode(&window, prev, next),
    };
    if let Err(err) = placed {
        resize_cover::reveal(&window);
        return Err(err);
    }
    // Blur only while the chat is open. Leaving it on makes dragging the
    // little orb stutter on Windows 11 (Microsoft's blur API, not our loop).
    // The panel is its own glass now (it unfolds out of the orb). A window-wide
    // Mica/Acrylic would show up as a rectangle behind the growing circle.
    set_glass(&window, false);
    Ok(next.name().to_string())
}

/// Screen facts the companion physics needs, all in physical pixels.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct WorkArea {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct OrbBounds {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    scale: f64,
    areas: Vec<WorkArea>,
}

#[tauri::command]
fn orb_bounds(window: WebviewWindow) -> Result<OrbBounds, String> {
    let pos = window.outer_position().map_err(|e| e.to_string())?;
    let size = window.outer_size().map_err(|e| e.to_string())?;
    let scale = window.scale_factor().map_err(|e| e.to_string())?;
    let areas = window
        .available_monitors()
        .map_err(|e| e.to_string())?
        .iter()
        .map(|m| {
            let wa = m.work_area();
            WorkArea {
                x: wa.position.x,
                y: wa.position.y,
                w: wa.size.width as i32,
                h: wa.size.height as i32,
            }
        })
        .collect();
    Ok(OrbBounds {
        x: pos.x,
        y: pos.y,
        w: size.width as i32,
        h: size.height as i32,
        scale,
        areas,
    })
}

/// Move the orb window. Called every frame while it flies, so it stays tiny.
#[tauri::command]
fn orb_move(window: WebviewWindow, x: i32, y: i32) {
    // Physics moves only belong to the collapsed companion. Once the chat or menu is open,
    // a late frame from a bounce that was running when it opened must not move the window.
    let mode = buddies::window_mode(&window.app_handle().clone(), window.label());
    if mode != WindowMode::Orb {
        return;
    }
    let (x, y) = if buddies::is_buddy(window.label()) {
        layout::clamp_collapsed_position(&window, x, y)
    } else {
        clamp_chat_move(&window, x, y)
    };
    let _ = window.set_position(PhysicalPosition::new(x, y));
}

/// v0.8.4: while the chat panel is open, keep the expanded window's top and sides inside the
/// work area when the companion is dragged or moved.
fn clamp_chat_move(window: &WebviewWindow, x: i32, y: i32) -> (i32, i32) {
    let mode = buddies::window_mode(&window.app_handle().clone(), window.label());
    if !mode.is_chat() {
        // v0.8.7: collapsed, keep the visible companion above the taskbar too.
        return layout::clamp_collapsed_position(window, x, y);
    }
    layout::clamp_chat_position(window, x, y).unwrap_or((x, y))
}

#[derive(serde::Serialize)]
struct Point {
    x: i32,
    y: i32,
}

#[tauri::command]
fn orb_cursor() -> Point {
    let (x, y) = mouse::cursor();
    Point { x, y }
}

#[derive(serde::Serialize)]
struct DragStep {
    x: i32,
    y: i32,
    down: bool,
}

/// One drag frame: put the window under the cursor (keeping the grab offset)
/// and report whether the left button is still held.
#[tauri::command]
fn orb_drag_step(window: WebviewWindow, ox: i32, oy: i32) -> DragStep {
    let (cx, cy) = mouse::cursor();
    let (x, y) = (cx - ox, cy - oy);
    let (x, y) = clamp_chat_move(&window, x, y);
    let _ = window.set_position(PhysicalPosition::new(x, y));
    DragStep {
        x,
        y,
        down: mouse::left_down(),
    }
}

/// One frame of a chat-open drag (the "Ask Grok" header, or the companion while the chat is
/// open): put the window under the cursor, keeping the grab offset, but clamp the target
/// to the work area BEFORE moving, and do not move at all when the clamped spot is where the
/// window already is. Unlike the native OS drag, the window is never drawn past a screen
/// edge and snapped back, so pushing past the edge while holding the button is steady.
/// The move still raises WindowEvent::Moved, so the companion's foot anchor is updated.
#[tauri::command]
fn chat_drag_step(window: WebviewWindow, ox: i32, oy: i32) -> DragStep {
    let (cx, cy) = mouse::cursor();
    let (x, y) = clamp_chat_move(&window, cx - ox, cy - oy);
    let current = window.outer_position().ok().map(|p| (p.x, p.y));
    if current != Some((x, y)) {
        let _ = window.set_position(PhysicalPosition::new(x, y));
    }
    DragStep {
        x,
        y,
        down: mouse::left_down(),
    }
}

/// v0.8.13: Settings > Shortcuts is about to record a key press. Drop every global shortcut and
/// the Right Shift talk hook for a moment, so pressing a combination that is already bound is
/// captured by the form instead of running its action. Comes back by itself after 60 s.
#[tauri::command]
fn hotkeys_suspend(app: tauri::AppHandle) {
    static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    rshift::SUSPENDED.store(true, Ordering::SeqCst);
    if let Err(err) = app.global_shortcut().unregister_all() {
        eprintln!("Sidekix: could not pause hotkeys ({err}).");
    }
    rshift::log(&app, "shortcuts paused for recording");
    let app = app.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_secs(60));
        if GENERATION.load(Ordering::SeqCst) == generation && rshift::SUSPENDED.swap(false, Ordering::SeqCst) {
            rshift::log(&app, "shortcuts pause timed out: restored");
            sync_hotkeys(&app);
        }
    });
}

/// v0.8.13: recording is over; register everything from the saved settings again.
#[tauri::command]
fn hotkeys_resume(app: tauri::AppHandle) {
    if rshift::SUSPENDED.swap(false, Ordering::SeqCst) {
        rshift::log(&app, "shortcuts resumed");
    }
    sync_hotkeys(&app);
}

/// v0.8.15: chords from Settings that Windows would not register (another app owns them, or the
/// parser does not know the key), with the reason. Empty when everything is in place.
#[tauri::command]
fn hotkey_failures() -> Vec<HotkeyFailure> {
    FAILED.lock().map(|failed| failed.clone()).unwrap_or_default()
}
/// Lets the page write a line to the Sidekix log (shader errors and the like).
#[tauri::command]
fn orb_log(app: tauri::AppHandle, text: String) {
    rshift::log(&app, &text.chars().take(400).collect::<String>());
}

/// Remember where the orb came to rest, so the next launch puts it back there.
#[tauri::command]
fn save_rest_x(app: tauri::AppHandle, window: WebviewWindow, x: i32) -> Result<(), String> {
    // Desktop crew windows never overwrite where the main companion rests.
    if buddies::is_buddy(window.label()) {
        return Ok(());
    }
    let mut settings = settings::load(&app).unwrap_or_default();
    if settings.orb_rest_x == Some(x) {
        return Ok(());
    }
    settings.orb_rest_x = Some(x);
    settings::save(&app, &settings)
}

#[cfg(windows)]
mod mouse {
    #[repr(C)]
    struct Pt {
        x: i32,
        y: i32,
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        unsafe fn GetCursorPos(point: *mut Pt) -> i32;
        unsafe fn GetAsyncKeyState(vkey: i32) -> i16;
        unsafe fn GetSystemMetrics(index: i32) -> i32;
    }

    /// Cursor in physical pixels (the app is per-monitor DPI aware).
    pub fn cursor() -> (i32, i32) {
        let mut p = Pt { x: 0, y: 0 };
        unsafe { GetCursorPos(&mut p) };
        (p.x, p.y)
    }

    /// The primary button, respecting "swap mouse buttons".
    pub fn left_down() -> bool {
        let swapped = unsafe { GetSystemMetrics(23) } != 0;
        let vk = if swapped { 0x02 } else { 0x01 };
        let state = unsafe { GetAsyncKeyState(vk) };
        state < 0
    }
}

/// macOS port: the cursor and the primary button, polled like GetCursorPos/GetAsyncKeyState so the
/// companion's drag and toss (orb_drag_step) work. Neither call needs a permission prompt.
#[cfg(target_os = "macos")]
mod mouse {
    use std::ffi::{c_char, c_void};

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CGPoint {
        x: f64,
        y: f64,
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        unsafe fn CGEventCreate(source: *const c_void) -> *mut c_void;
        unsafe fn CGEventGetLocation(event: *mut c_void) -> CGPoint;
        unsafe fn CGMainDisplayID() -> u32;
        unsafe fn CGDisplayCopyDisplayMode(display: u32) -> *mut c_void;
        unsafe fn CGDisplayModeGetWidth(mode: *mut c_void) -> usize;
        unsafe fn CGDisplayModeGetPixelWidth(mode: *mut c_void) -> usize;
        unsafe fn CGDisplayModeRelease(mode: *mut c_void);
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        unsafe fn CFRelease(cf: *const c_void);
    }

    #[link(name = "objc")]
    unsafe extern "C" {
        unsafe fn objc_getClass(name: *const c_char) -> *mut c_void;
        unsafe fn sel_registerName(name: *const c_char) -> *mut c_void;
        unsafe fn objc_msgSend();
    }

    /// Points to physical pixels the way tao does it: by the main display's backing scale.
    /// Cached for a second: drag and toss call cursor() every frame, and copying the display
    /// mode each time is the slow part of a step.
    fn main_scale() -> f64 {
        use std::sync::atomic::{AtomicU64, Ordering};
        use std::sync::OnceLock;
        use std::time::Instant;
        static BASE: OnceLock<Instant> = OnceLock::new();
        static SCALE_BITS: AtomicU64 = AtomicU64::new(0);
        static READ_AT_MS: AtomicU64 = AtomicU64::new(0);
        let now = BASE.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1;
        let bits = SCALE_BITS.load(Ordering::Relaxed);
        if bits != 0 && now.saturating_sub(READ_AT_MS.load(Ordering::Relaxed)) < 1000 {
            return f64::from_bits(bits);
        }
        let scale = read_main_scale();
        SCALE_BITS.store(scale.to_bits(), Ordering::Relaxed);
        READ_AT_MS.store(now, Ordering::Relaxed);
        scale
    }

    fn read_main_scale() -> f64 {
        unsafe {
            let mode = CGDisplayCopyDisplayMode(CGMainDisplayID());
            if mode.is_null() {
                return 1.0;
            }
            let (points, pixels) = (CGDisplayModeGetWidth(mode), CGDisplayModeGetPixelWidth(mode));
            CGDisplayModeRelease(mode);
            if points == 0 || pixels == 0 { 1.0 } else { pixels as f64 / points as f64 }
        }
    }

    /// Cursor in physical pixels, top-left origin on the main display (the same space as
    /// outer_position and set_position on macOS).
    pub fn cursor() -> (i32, i32) {
        let point = unsafe {
            let event = CGEventCreate(std::ptr::null());
            if event.is_null() {
                return (0, 0);
            }
            let point = CGEventGetLocation(event);
            CFRelease(event);
            point
        };
        let scale = main_scale();
        ((point.x * scale).round() as i32, (point.y * scale).round() as i32)
    }

    /// The primary button, from [NSEvent pressedMouseButtons] (bit 0).
    pub fn left_down() -> bool {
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
}

#[cfg(not(any(windows, target_os = "macos")))]
mod mouse {
    pub fn cursor() -> (i32, i32) {
        (0, 0)
    }
    pub fn left_down() -> bool {
        false
    }
}

fn set_glass(window: &WebviewWindow, on: bool) {
    if on {
        if window_vibrancy::apply_mica(window, Some(true)).is_err() {
            let _ = window_vibrancy::apply_acrylic(window, Some((10, 14, 22, 170)));
        }
    } else {
        let _ = window_vibrancy::clear_mica(window);
        let _ = window_vibrancy::clear_acrylic(window);
        let _ = window_vibrancy::clear_blur(window);
    }
}

#[tauri::command]
fn reveal_window(window: WebviewWindow) {
    resize_cover::reveal(&window);
}

#[tauri::command]
fn drag_window(window: WebviewWindow) -> Result<(), String> {
    window.start_dragging().map_err(|err| err.to_string())
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct PanelSize {
    width: f64,
    height: f64,
}

/// v0.8.3: the chat and settings panel size (logical px). With width/height it stores a new
/// size (a corner drag) and resizes the open chat window, keeping the orb where it is.
#[tauri::command]
fn panel_size(
    app: tauri::AppHandle,
    window: WebviewWindow,
    width: Option<f64>,
    height: Option<f64>,
    save: Option<bool>,
) -> Result<PanelSize, String> {
    if let (Some(w), Some(h)) = (width, height) {
        let (pref_w, pref_h) = layout::set_preferred_panel(w, h);
        let mode = buddies::window_mode(&app, window.label());
        refit_chat(&app, &window, mode)?;
        if save.unwrap_or(false) {
            // Remember what the user picked, not a size shrunk to fit the screen.
            let mut settings = settings::load(&app).unwrap_or_default();
            settings.panel_width = pref_w.round() as u32;
            settings.panel_height = pref_h.round() as u32;
            settings::save(&app, &settings)?;
        }
    }
    let (width, height) = layout::panel_size();
    Ok(PanelSize { width, height })
}

/// Compact pill: temporarily show this window's chat panel at a small size (width/height,
/// logical px), or clear it (null) to go back to the saved panel size. Keyed by window label,
/// so the main Sidekix and each buddy-N keep their own. Never saved to settings.json. If the
/// chat is open, the window is re-placed atomically around the companion's foot (same path as
/// a corner resize) and the page gets the new orb-layout.
#[tauri::command]
fn set_panel_override(
    app: tauri::AppHandle,
    window: WebviewWindow,
    width: Option<f64>,
    height: Option<f64>,
) -> Result<(), String> {
    let size = match (width, height) {
        (Some(w), Some(h)) => Some((w, h)),
        _ => None,
    };
    let stored = size.map(|(w, h)| (w.round().max(layout::OVERRIDE_MIN_W), h.round().max(layout::OVERRIDE_MIN_H)));
    if layout::panel_override(window.label()) == stored {
        return Ok(());
    }
    layout::set_panel_override(window.label(), size);
    let mode = buddies::window_mode(&app, window.label());
    if mode.is_chat() {
        refit_chat(&app, &window, mode)?;
    }
    Ok(())
}

/// v0.8.6: "Show / hide Sidekix" from the command palette. Same as the toggle hotkey.
#[tauri::command]
fn toggle_orb(app: tauri::AppHandle) {
    toggle_window(&app);
}

#[tauri::command]
fn quit_app(app: tauri::AppHandle) {
    exit_app(&app);
}

/// "Open <app>" from the page (a voice command or an action). Returns what Sidekix says back.
#[tauri::command]
async fn open_app_by_name(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    name: String,
) -> Result<String, String> {
    let name = name.trim().to_string();
    if name.is_empty() || name.len() > 60 {
        return Err("Which app?".into());
    }
    let buddy_id = buddies::buddy_id_for_window(window.label());
    island::buddy_set_active(&app, &buddy_id, "working", &format!("Opening {name}…"));
    let res = tauri::async_runtime::spawn_blocking(move || apps::open_app(&name))
        .await
        .map_err(|err| err.to_string())?;
    match &res {
        Ok(reply) => island::buddy_set_active(&app, &buddy_id, "done", reply),
        Err(_) => island::buddy_clear(&app, &buddy_id),
    }
    res
}

#[tauri::command]
fn save_settings(app: tauri::AppHandle, mut settings: settings::Settings) -> Result<settings::Settings, String> {
    let loaded = settings::load(&app).unwrap_or_default();
    let previous = loaded.brain_token.clone();
    // The panel size is only changed by dragging a corner (panel_size command); a Settings
    // form loaded before that drag must not put the old size back.
    settings.panel_width = loaded.panel_width;
    settings.panel_height = loaded.panel_height;
    // A form never carries the shortcut-migration marker; never let it trigger a second move.
    settings.hotkeys_version = settings::HOTKEYS_VERSION;
    if settings.backup_models.len() > settings::MAX_BACKUP_MODEL_SLOTS {
        settings.backup_models.truncate(settings::MAX_BACKUP_MODEL_SLOTS);
    }
    let cli_or_auth_changed = loaded.provider_mode != settings.provider_mode
        || loaded.subscription_cli_enabled != settings.subscription_cli_enabled
        || loaded.cli_provider != settings.cli_provider
        || loaded.cli_binary_path != settings.cli_binary_path
        || loaded.cli_custom_args != settings.cli_custom_args
        || loaded.cli_reasoning_effort != settings.cli_reasoning_effort
        || loaded.cli_provider_paths != settings.cli_provider_paths
        || loaded.api_key != settings.api_key;
    brain::ensure_token(&mut settings, &previous);
    let saved = settings::store(&app, settings)?;
    if cli_or_auth_changed {
        acp_cli::global_manager().bump_generation();
    }
    sync_hotkeys(&app);
    brain::sync(&app);
    apply_login(&app, saved.launch_at_login);
    apply_companion_scale(&app, saved.companion_scale);
    latch::set_meld_enabled(saved.window_meld);
    buddies::rescale(&app);
    island::apply_settings(&app, saved.dynamic_island_enabled, &saved.dynamic_island_idle_mode);
    island::sync_primary_buddy(&app);
    // Tell every window (main and each spawned sidekick) so live settings such as
    // Voice responses (muted) apply everywhere at once, without a restart.
    let _ = app.emit("settings-changed", &saved);
    Ok(saved)
}

/// Resize the collapsed window when Settings > Companion size changes.
fn apply_companion_scale(app: &tauri::AppHandle, pct: u32) {
    let old = layout::zoom();
    layout::set_zoom_pct(pct);
    if (layout::zoom() - old).abs() < 1e-6 {
        return;
    }
    let mode = app
        .state::<AppState>()
        .inner
        .lock()
        .map(|runtime| runtime.mode)
        .unwrap_or(layout::WindowMode::Orb);
    if let Some(window) = app.get_webview_window("main") {
        if mode == layout::WindowMode::Orb || mode == layout::WindowMode::Menu {
            // v0.8.9: same layout function, anchored at the companion's foot.
            if let Some(foot) = layout::anchor_foot(&window, mode) {
                if let Err(err) = layout::place_arranged(app, &window, mode, foot) {
                    eprintln!("Sidekix: could not resize for the companion size: {err}");
                }
            }
        } else if mode.is_chat() {
            // v0.8.4: the slider moved while the panel is open. Re-fit live, keeping the foot.
            if let Err(err) = refit_chat_from(app, &window, mode, old) {
                eprintln!("Sidekix: could not fit the chat window: {err}");
            }
        }
    }
}

/// v0.8.4: size and place the expanded chat window so the panel's top stays inside the
/// monitor's work area, with the companion at its current size. Tells the page the shown
/// panel size when it changed.
fn refit_chat(app: &tauri::AppHandle, window: &WebviewWindow, mode: layout::WindowMode) -> Result<(), String> {
    if !mode.is_chat() {
        return Ok(());
    }
    refit_chat_from(app, window, mode, layout::zoom())
}

fn refit_chat_from(
    app: &tauri::AppHandle,
    window: &WebviewWindow,
    mode: layout::WindowMode,
    old_zoom: f64,
) -> Result<(), String> {
    if !mode.is_chat() {
        return Ok(());
    }
    let before = layout::panel_size();
    let _ = old_zoom;
    if let Some(foot) = layout::anchor_foot(window, mode) {
        layout::place_arranged(app, window, mode, foot)?;
    }
    let after = layout::panel_size();
    if (before.0 - after.0).abs() > 0.5 || (before.1 - after.1).abs() > 0.5 {
        let _ = app.emit(
            "panel-size",
            PanelSize {
                width: after.0,
                height: after.1,
            },
        );
    }
    Ok(())
}


fn apply_login(app: &tauri::AppHandle, enabled: bool) {
    use tauri_plugin_autostart::ManagerExt;
    let result = if enabled {
        app.autolaunch().enable()
    } else {
        app.autolaunch().disable()
    };
    if let Err(err) = result {
        eprintln!("Sidekix: could not change the Windows startup setting ({err}).");
    }
}

fn exit_app(app: &tauri::AppHandle) {
    app.state::<AppState>().quitting.store(true, Ordering::SeqCst);
    chess_loop::stop_active();
    acp_cli::shutdown_warm_session_sync();
    app.exit(0);
}

fn mark_user_hidden(app: &tauri::AppHandle) {
    let state = app.state::<AppState>();
    let mut runtime = state.inner.lock().expect("orb state");
    runtime.user_hidden = true;
    runtime.auto_hidden = false;
    runtime.pin_visible = false;
    runtime.fading = false;
}

fn show_window(window: &WebviewWindow, focus: bool) {
    let _ = layout::pull_fully_on_screen(window);
    let _ = window.show();
    let _ = window.unminimize();
    let _ = window.set_always_on_top(true);
    #[cfg(target_os = "macos")]
    if let Ok(raw) = window.ns_window() {
        let ptr = raw as usize;
        let _ = window.run_on_main_thread(move || {
            macos_win::configure_floating_overlay_window(ptr);
            if !focus {
                macos_win::order_front_without_activating(ptr);
            }
        });
    }
    if focus {
        let _ = window.set_focus();
    }
}

/// Phase A7: open the exact macOS System Settings privacy pane (Screen Recording / Accessibility / Microphone).
#[tauri::command]
fn open_macos_permission_pane(pane: String) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        return macos_win::open_system_settings_pane(&pane);
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = pane;
        Err("macOS System Settings deep-links are only available on macOS.".into())
    }
}

/// Phase A7: report live macOS Accessibility & Screen Recording permission state.
#[tauri::command]
fn macos_permission_status() -> serde_json::Value {
    #[cfg(target_os = "macos")]
    {
        return serde_json::to_value(macos_win::permission_status()).unwrap_or_default();
    }
    #[cfg(not(target_os = "macos"))]
    {
        serde_json::json!({ "supported": false, "accessibility": true, "screenRecording": true })
    }
}

/// v0.8.6: a global shortcut that needs the panel (palette, bound abilities). Shows the orb
/// if it was hidden, and brings the window forward so the page gets the keyboard.
pub(crate) fn open_for_page(app: &tauri::AppHandle) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    {
        let state = app.state::<AppState>();
        let mut runtime = state.inner.lock().expect("orb state");
        runtime.user_hidden = false;
        runtime.auto_hidden = false;
        runtime.fading = false;
    }
    show_window(&window, true);
    let _ = app.emit("presence", "in");
}

fn toggle_window(app: &tauri::AppHandle) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    let visible = window.is_visible().unwrap_or(false);
    let fullscreen = fullscreen::other_app_is_fullscreen(&window);
    let state = app.state::<AppState>();
    let mut runtime = state.inner.lock().expect("orb state");
    if visible {
        runtime.user_hidden = true;
        runtime.auto_hidden = false;
        runtime.pin_visible = false;
        runtime.fading = false;
        drop(runtime);
        let _ = app.emit("presence", "in");
        let _ = window.hide();
    } else {
        runtime.user_hidden = false;
        runtime.auto_hidden = false;
        runtime.pin_visible = fullscreen;
        runtime.fading = false;
        drop(runtime);
        show_window(&window, true);
        let _ = app.emit("presence", "in");
        glow_cursor_screen();
    }
}

fn tick_fullscreen(app: &tauri::AppHandle) {
    let Ok(settings) = settings::load(app) else {
        return;
    };
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    let state = app.state::<AppState>();
    let snipping = state.inner.lock().expect("orb state").snipping;
    if snipping {
        return;
    }
    let fullscreen = fullscreen::other_app_is_fullscreen(&window);
    let visible = window.is_visible().unwrap_or(false);
    let mut runtime = state.inner.lock().expect("orb state");

    if !settings.autohide_fullscreen {
        runtime.pin_visible = false;
        if runtime.auto_hidden {
            runtime.auto_hidden = false;
            runtime.fading = false;
            drop(runtime);
            show_window(&window, false);
            let _ = app.emit("presence", "in");
        }
        return;
    }

    if runtime.pin_visible {
        if !fullscreen {
            runtime.pin_visible = false;
        }
        return;
    }

    if runtime.user_hidden || runtime.fading {
        return;
    }

    if fullscreen && visible {
        runtime.auto_hidden = true;
        runtime.fading = true;
        drop(runtime);
        eprintln!("Sidekix: fading out for a fullscreen app");
        let _ = app.emit("presence", "out");
        buddies::set_visible(app, false);
        let app2 = app.clone();
        let window2 = window.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(360));
            let state = app2.state::<AppState>();
            let mut runtime = state.inner.lock().expect("orb state");
            if runtime.auto_hidden {
                runtime.fading = false;
                drop(runtime);
                let _ = window2.hide();
            }
        });
        return;
    }

    if !fullscreen && runtime.auto_hidden {
        runtime.auto_hidden = false;
        runtime.fading = false;
        drop(runtime);
        eprintln!("Sidekix: fullscreen app is gone, fading the orb back in");
        show_window(&window, false);
        buddies::set_visible(app, true);
        let _ = app.emit("presence", "in");
    }
}

#[tauri::command]
fn request_snip(app: tauri::AppHandle) {
    start_snip(&app);
}

fn start_snip(app: &tauri::AppHandle) {
    buddies::note_snip_start(app);
    {
        let state = app.state::<AppState>();
        let mut runtime = state.inner.lock().expect("orb state");
        if runtime.snipping {
            return;
        }
        runtime.snipping = true;
    }
    let app = app.clone();
    thread::spawn(move || {
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.hide();
        }
        // One beat so the orb is gone before the pixels are copied.
        thread::sleep(Duration::from_millis(140));
        match snip::capture_primary_png() {
            Ok(png) => {
                *app.state::<AppState>().snip_png.lock().expect("snip") = Some(png);
                if let Err(err) = open_snip_window(&app) {
                    eprintln!("Sidekix: {err}");
                    finish_snip_window(&app);
                    let _ = app.emit_to(buddies::snip_target(app.clone()), "snip-error", err);
                }
            }
            Err(err) => {
                eprintln!("Sidekix: {err}");
                finish_snip_window(&app);
                let _ = app.emit_to(buddies::snip_target(app.clone()), "snip-error", err);
            }
        }
    });
}

fn open_snip_window(app: &tauri::AppHandle) -> Result<(), String> {
    if app.get_webview_window("snip").is_some() {
        return Ok(());
    }
    let monitor = app
        .primary_monitor()
        .map_err(|err| err.to_string())?
        .ok_or("No monitor.")?;
    let window = WebviewWindowBuilder::new(app, "snip", WebviewUrl::default())
        .title("Snip")
        .decorations(false)
        .always_on_top(true)
        .resizable(false)
        .skip_taskbar(true)
        .focused(true)
        .visible(true)
        .build()
        .map_err(|err| format!("Could not open the snip overlay: {err}"))?;
    let pos = monitor.position();
    let size = monitor.size();
    let _ = window.set_position(PhysicalPosition::new(pos.x, pos.y));
    let _ = window.set_size(PhysicalSize::new(size.width, size.height));
    Ok(())
}

fn finish_snip_window(app: &tauri::AppHandle) {
    let state = app.state::<AppState>();
    state.inner.lock().expect("orb state").snipping = false;
    if let Some(window) = app.get_webview_window("main") {
        show_window(&window, true);
        let _ = app.emit("presence", "in");
    }
}

#[tauri::command]
fn end_snip(app: tauri::AppHandle) {
    finish_snip_window(&app);
}

#[tauri::command]
fn take_snip_image(app: tauri::AppHandle) -> Result<String, String> {
    let png = app
        .state::<AppState>()
        .snip_png
        .lock()
        .expect("snip")
        .take()
        .ok_or("The capture is gone. Try the snip hotkey again.")?;
    use base64::Engine;
    Ok(base64::engine::general_purpose::STANDARD.encode(png))
}

/// Capture `target` and hand it to the page as `window-shot`, or say why not.
fn send_shot(app: &tauri::AppHandle, target: Option<isize>, outline: bool) {
    let shot = target.ok_or_else(|| winctx::NO_WINDOW.to_string()).and_then(|target| {
        if outline {
            show_target(app, target);
        }
        winctx::shoot(target)
    });
    match shot {
        Ok(shot) => {
            let _ = app.emit_to(buddies::active_chat(app), "window-shot", shot);
        }
        Err(err) => {
            let _ = app.emit_to(buddies::active_chat(app), "window-shot-error", err);
        }
    }
}

/// Glow around `target` for a moment so the user sees what Sidekix is about to look at, then take
/// the glow away before the capture (PrintWindow never sees it, but BitBlt fallback would).
pub(crate) fn show_target(app: &tauri::AppHandle, target: isize) {
    let Some(rect) = winctx::frame_rect(target) else { return };
    let (title, _) = winctx::describe(target);
    let _ = app.emit_to(buddies::active_chat(app), "capture-target", serde_json::json!({ "title": title }));
    let already = overlay::outline_visible() == Some(rect);
    overlay::outline_show(rect);
    thread::sleep(Duration::from_millis(if already { 250 } else { 600 }));
    overlay::outline_hide();
    thread::sleep(Duration::from_millis(180));
}

/// "Analyze this window" from the chat, the menu, a spoken phrase or the help bubble: the
/// given window, or else the last window the user used that isn't Sidekix. Only runs when asked; the
/// picture is never written to disk.
#[tauri::command]
async fn analyze_window(app: tauri::AppHandle, hwnd: Option<isize>) -> Result<winctx::WindowShot, String> {
    let settings = settings::load(&app).unwrap_or_default();
    if !settings.allow_window_analysis {
        return Err("Window analysis is off. Turn on \"Allow window analysis\" in Settings.".into());
    }
    let target = hwnd
        .filter(|raw| winctx::usable_target(*raw))
        .or_else(winctx::last_target)
        .ok_or_else(|| winctx::NO_WINDOW.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        show_target(&app, target);
        winctx::shoot(target)
    })
    .await
    .map_err(|err| format!("The capture stopped: {err}"))?
}

/// On a PC with more than one monitor, glow briefly around the monitor the cursor is on, so
/// it's clear which screen Sidekix is about to work with. Checked only when Sidekix is invoked.
pub(crate) fn glow_cursor_screen() {
    let Some(rect) = cursor_monitor() else { return };
    // The outline overlay draws its line MARGIN px inside the rectangle it's given plus the
    // margin, so shrinking by MARGIN puts the glow right at the monitor's edges.
    let m = overlay::MARGIN;
    let inner = (rect.0 + m, rect.1 + m, rect.2 - m, rect.3 - m);
    if overlay::outline_visible().is_some() {
        return; // an analyze outline is on screen; leave it alone
    }
    overlay::outline_show(inner);
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(900));
        if overlay::outline_visible() == Some(inner) {
            overlay::outline_hide();
        }
    });
}

#[cfg(windows)]
fn cursor_monitor() -> Option<(i32, i32, i32, i32)> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint};
    use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetSystemMetrics, SM_CMONITORS};
    unsafe {
        if GetSystemMetrics(SM_CMONITORS) < 2 {
            return None;
        }
        let mut point = POINT::default();
        GetCursorPos(&mut point).ok()?;
        let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return None;
        }
        let r = info.rcMonitor;
        Some((r.left, r.top, r.right, r.bottom))
    }
}

#[cfg(not(windows))]
fn cursor_monitor() -> Option<(i32, i32, i32, i32)> {
    None
}

/// The page calls this when Sidekix is invoked from it (a click on the companion, push-to-talk).
#[tauri::command]
fn screen_glow() {
    glow_cursor_screen();
}

/// Hovering "Analyze window": outline the window that would be captured, until the pointer
/// leaves. Costs nothing when not hovering.
#[tauri::command]
fn preview_target(app: tauri::AppHandle, on: bool) {
    if !on {
        overlay::outline_hide();
        return;
    }
    let allowed = settings::load(&app).map(|s| s.allow_window_analysis).unwrap_or(true);
    if let Some(rect) = winctx::last_target().filter(|_| allowed).and_then(winctx::frame_rect) {
        overlay::outline_show(rect);
    }
}

pub fn notify(app: &tauri::AppHandle, title: &str, body: &str) {
    let _ = app.notification().builder().title(title).body(body).show();
}

#[tauri::command]
fn notify_user(app: tauri::AppHandle, title: String, body: String) {
    notify(&app, &title, &body);
    let _ = app.emit("orb-alert", true);
}

/// v0.9.5: what this system supports. Window melding and stacking work on Windows and on Linux
/// X11 sessions; Wayland does not let apps see or move other windows.
#[tauri::command]
fn platform_caps() -> serde_json::Value {
    let os = std::env::consts::OS;
    let (meld, note) = meld_support();
    serde_json::json!({ "os": os, "meldSupported": meld, "meldNote": note })
}

#[cfg(windows)]
fn meld_support() -> (bool, &'static str) {
    (true, "")
}

#[cfg(target_os = "linux")]
fn meld_support() -> (bool, &'static str) {
    if crate::x11::available() {
        (true, "")
    } else if std::env::var("XDG_SESSION_TYPE").map(|v| v == "wayland").unwrap_or(false) || std::env::var("WAYLAND_DISPLAY").is_ok() {
        (false, "Not supported on this system: Wayland doesn't let apps see or move other windows. Log in with an X11 session to use it.")
    } else {
        (false, "Not supported on this system: no X11 display was found.")
    }
}

#[cfg(target_os = "macos")]
fn meld_support() -> (bool, &'static str) {
    if crate::macos_win::accessibility_trusted() {
        (true, "")
    } else {
        (true, "Enable Accessibility for Sidekix in System Settings > Privacy & Security > Accessibility to read window text and stack windows.")
    }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn meld_support() -> (bool, &'static str) {
    (false, "Not supported on this system.")
}
