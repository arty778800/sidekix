//! Streams one Grok reply from xAI's OpenAI-compatible chat endpoint.
//!
//! The request is `POST https://api.x.ai/v1/chat/completions` with
//! `stream: true`. xAI answers with server-sent events. Each `data:` line
//! is a JSON chunk; the visible words are in `choices[0].delta.content`.
//! Reasoning text (`reasoning_content`) is ignored, and the window shows
//! "Thinking…" until real words arrive.
//!
//! xAI also has a newer Responses API. This file stays on chat completions
//! because that is the OpenAI-compatible shape the app is built around.

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

use crate::settings::{self, CHAT_URL, DEFAULT_MODEL, Settings};

/// One turn of the conversation, sent up from the React window.
/// `image_data_url` is only set on a new user turn that has a picture.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IncomingMessage {
    pub role: String,
    pub content: String,
    #[serde(default)]
    pub image_data_url: Option<String>,
}

#[derive(Clone)]
pub(crate) struct Outgoing {
    pub role: String,
    pub text: String,
    pub image: Option<String>,
}

/// Pushed to the window as the event `chat-delta`.
/// `id` lets the UI ignore a reply it is no longer waiting for.
#[derive(Clone, Serialize)]
pub(crate) struct ChatDelta {
    pub(crate) id: u32,
    pub(crate) text: String,
}

/// Pushed to the window as the event `provider-mode-status` so the chat header
/// reflects the active transport ("api_key" | "subscription_cli" | "api_key_fallback" | "local").
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProviderModeStatus {
    pub(crate) request_id: u32,
    pub(crate) active_mode: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) reason: Option<String>,
    /// Phase 2: human label for the header pill ("SuperGrok CLI", "Claude Code", "API Fallback", ...).
    pub(crate) provider_label: String,
    /// Phase 2: flavor id when a subscription CLI answered ("grok" | "claude" | ...).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) provider: Option<String>,
    /// Phase 2: companion whose override applied, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) companion_id: Option<String>,
}

pub(crate) fn cli_flavor_label(flavor: &str) -> &'static str {
    match flavor.trim().to_ascii_lowercase().as_str() {
        "claude" => "Claude Code",
        "codex" => "Codex",
        "gemini" => "Gemini",
        "custom" => "Custom ACP",
        _ => "SuperGrok CLI",
    }
}

static EMIT_CONTEXT: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<u32, (String, Option<String>)>>> =
    std::sync::LazyLock::new(Default::default);

fn emit_provider_mode(app: &AppHandle, request_id: u32, active_mode: &str, reason: Option<String>) {
    let _ = app.emit(
        "provider-mode-status",
        {
        let (flavor, companion) = EMIT_CONTEXT
            .lock()
            .ok()
            .and_then(|m| m.get(&request_id).cloned())
            .unwrap_or_else(|| ("grok".to_string(), None));
        let provider_label = match active_mode {
            "subscription_cli" => cli_flavor_label(&flavor).to_string(),
            "api_key_fallback" => "API Fallback".to_string(),
            "local" => "Local".to_string(),
            _ => "API".to_string(),
        };
        let provider = if active_mode == "subscription_cli" { Some(flavor) } else { None };
        ProviderModeStatus {
            request_id,
            active_mode: active_mode.to_string(),
            reason,
            provider_label,
            provider,
            companion_id: companion,
        }
        },
    );
}

#[derive(Debug, PartialEq, Eq)]
pub enum SsePiece {
    Ignore,
    Done,
    Content(String),
    StreamError(String),
}

/// Read one line from an xAI event stream.
pub fn parse_sse_line(line: &str) -> SsePiece {
    let line = line.trim_end_matches(['\r', '\n']).trim();
    let Some(data) = line.strip_prefix("data:") else {
        return SsePiece::Ignore;
    };
    let data = data.trim();
    if data.is_empty() {
        return SsePiece::Ignore;
    }
    if data == "[DONE]" {
        return SsePiece::Done;
    }
    let Ok(value) = serde_json::from_str::<Value>(data) else {
        return SsePiece::Ignore;
    };
    if let Some(message) = value
        .pointer("/error/message")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|m| !m.is_empty())
    {
        return SsePiece::StreamError(format!("xAI says: {message}"));
    }
    match value
        .pointer("/choices/0/delta/content")
        .and_then(Value::as_str)
    {
        Some(text) if !text.is_empty() => SsePiece::Content(text.to_string()),
        _ => SsePiece::Ignore,
    }
}

/// Holds the tail of a chunk when a line was split across two network reads.
#[derive(Default)]
pub struct SseBuffer {
    pending: String,
}

impl SseBuffer {
    pub fn push(&mut self, chunk: &str) -> Vec<SsePiece> {
        self.pending.push_str(chunk);
        let mut pieces = Vec::new();
        while let Some(index) = self.pending.find('\n') {
            let line: String = self.pending.drain(..=index).collect();
            let piece = parse_sse_line(&line);
            if piece != SsePiece::Ignore {
                pieces.push(piece);
            }
        }
        pieces
    }
}

pub fn friendly_http_error(status: u16, body: &str) -> String {
    if status == 401 || status == 403 {
        return "xAI rejected the API key. Open Settings and paste the key from console.x.ai."
            .into();
    }
    if status == 404 {
        return format!(
            "xAI could not find that model. Settings should use {DEFAULT_MODEL} unless the docs list another id."
        );
    }
    if let Ok(value) = serde_json::from_str::<Value>(body.trim()) {
        if let Some(message) = value
            .pointer("/error/message")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|m| !m.is_empty())
        {
            return format!("xAI says: {message}");
        }
    }
    if body.trim().is_empty() {
        format!("xAI returned an error (HTTP {status}).")
    } else {
        let snippet: String = body.trim().chars().take(240).collect();
        format!("xAI returned an error (HTTP {status}): {snippet}")
    }
}

pub(crate) fn sanitize(messages: Vec<IncomingMessage>) -> Result<Vec<Outgoing>, String> {
    let mut out = Vec::new();
    for message in messages {
        let role = message.role.trim();
        if role != "user" && role != "assistant" {
            return Err("Each message has to be from you or from Grok.".into());
        }
        let content = message.content.trim();
        let image = clean_image(message.image_data_url.as_deref());
        if content.is_empty() && image.is_none() {
            continue;
        }
        // v0.9.1: a question asked while stuck to windows carries their content (the page caps
        // it at about 24k tokens), so the ceiling sits well above that.
        if content.chars().count() > 120_000 {
            return Err("A message is too long (max 120,000 characters).".into());
        }
        out.push(Outgoing {
            role: role.to_string(),
            text: if content.is_empty() {
                "What do you see in this image?".to_string()
            } else {
                content.to_string()
            },
            image,
        });
    }
    if out.len() > 24 {
        let drop_count = out.len() - 24;
        out.drain(0..drop_count);
    }
    // Older turns don't need the picture again. Sending it every time is slow.
    if let Some(last_image_at) = out.iter().rposition(|m| m.image.is_some()) {
        for (index, message) in out.iter_mut().enumerate() {
            if index != last_image_at {
                message.image = None;
            }
        }
    }
    if out.last().map(|m| m.role.as_str()) != Some("user") {
        return Err("Type a message first.".into());
    }
    Ok(out)
}

/// Only data-URLs we created ourselves. No remote image fetches.
fn clean_image(value: Option<&str>) -> Option<String> {
    let value = value?.trim();
    let ok = value.starts_with("data:image/png;base64,")
        || value.starts_with("data:image/jpeg;base64,")
        || value.starts_with("data:image/webp;base64,")
        || value.starts_with("data:image/gif;base64,");
    if ok && value.len() < 12_000_000 {
        Some(value.to_string())
    } else {
        None
    }
}

fn system_text(user_name: &str, about_me: &str) -> String {
    let mut text = String::from(
        "You are Grok, a concise desktop companion in a small always-on-top window. \
         Keep replies short and plain unless the user asks for more.",
    );
    let name = user_name.trim();
    if !name.is_empty() {
        text.push_str("\nThe user's name is ");
        text.push_str(name);
        text.push('.');
    }
    let about = about_me.trim();
    if !about.is_empty() {
        text.push_str("\n\nAbout the user, from their own note:\n");
        text.push_str(about);
    }
    text
}

fn message_json(role: &str, text: &str, image: Option<&str>) -> Value {
    match image {
        Some(url) => serde_json::json!({
            "role": role,
            "content": [
                { "type": "image_url", "image_url": { "url": url } },
                { "type": "text", "text": text }
            ]
        }),
        None => serde_json::json!({ "role": role, "content": text }),
    }
}

pub(crate) fn transport_error(err: &reqwest::Error) -> String {
    // The debug line goes to the terminal running `npm run tauri dev`.
    // reqwest does not include the API key in that message.
    eprintln!("Sidekix: xAI request failed: {err}");
    if err.is_timeout() {
        "xAI took too long to answer. Try again.".into()
    } else {
        "Couldn't reach api.x.ai. Check your internet connection.".into()
    }
}

#[tauri::command]
pub async fn ask_grok(
    app: AppHandle,
    request_id: u32,
    messages: Vec<IncomingMessage>,
    research: bool,
    context: Option<Vec<crate::tools::ContextFile>>,
    companion_id: Option<String>,
) -> Result<(), String> {
    let settings = settings::load(&app)?.normalized();
    // Phase 2: a Desktop Crew companion's provider override wins over the global mode.
    let companion_id = companion_id.filter(|c| !c.trim().is_empty());
    let companion_override = companion_id
        .as_ref()
        .and_then(|id| settings.companion_provider_overrides.get(id).cloned());
    let (route, flavor) = settings.resolve_chat_route(companion_override.as_deref());
    let mut settings = settings;
    if route == settings::PROVIDER_SUBSCRIPTION_CLI {
        settings.cli_provider = flavor.clone();
    }
    if let Ok(mut map) = EMIT_CONTEXT.lock() {
        map.insert(request_id, (flavor.clone(), companion_id.clone()));
    }
    let local = route == settings::PROVIDER_LOCAL
        && !settings.local_model.trim().is_empty()
        && !settings.local_base_url.trim().is_empty();
    let subscription_cli = route == settings::PROVIDER_SUBSCRIPTION_CLI;
    if !local && !subscription_cli {
        if route == settings::PROVIDER_LOCAL {
            return Err("Pick a local model in Settings (Local model > Refresh), or turn off \"Use a local model\".".into());
        }
        if settings.api_key.is_empty() {
            return Err("Add your xAI API key in Settings, or turn on \"Use a local model\" there. Create a key at https://console.x.ai.".into());
        }
        if let Some(message) = settings.model_error() {
            return Err(message);
        }
    }
    let history = sanitize(messages)?;
    let island_buddy_id = companion_id
        .clone()
        .unwrap_or_else(|| crate::buddies::chat_for_request(request_id));
    crate::island::buddy_set_active(&app, &island_buddy_id, "thinking", "Thinking…");
    // SQLite-backed Instant Actions layer: zero-token deterministic shortcuts (~10-30ms).
    // Respects permission tiers (instant runs locally; ask_first / ai / errors fall through).
    let instant_no_attachments = context.as_ref().map(|c| c.is_empty()).unwrap_or(true)
        && history.last().map(|m| m.image.is_none()).unwrap_or(false);
    if !research && instant_no_attachments {
        if let Some(last) = history.last().filter(|m| m.role == "user") {
            // Keep explicit "open sidekix chrome" routed to CDP launch first.
            if crate::fast_open::match_sidekix_chrome(&last.text).is_none() {
                let speed = crate::fast_scroll::speed_from_about_me(&settings.about_me);
                let run = crate::instant_actions::try_run_internal(
                    &app,
                    &last.text,
                    &island_buddy_id,
                    speed,
                )
                .await;
                if run.executed {
                    let reply = run.reply.unwrap_or_else(|| "Done.".to_string());
                    emit_provider_mode(&app, request_id, &route, None);
                    let _ = app.emit(
                        "chat-instant",
                        serde_json::json!({
                            "id": request_id,
                            "actionId": run.action_id,
                            "title": run.action_title,
                            "elapsedMs": run.elapsed_ms,
                            "estMsSaved": run.est_ms_saved,
                            "stepCount": run.step_count,
                        }),
                    );
                    let _ = app.emit(
                        "chat-delta",
                        ChatDelta {
                            id: request_id,
                            text: crate::redact::redact_str(&reply),
                        },
                    );
                    if let Ok(mut map) = EMIT_CONTEXT.lock() {
                        map.remove(&request_id);
                    }
                    return Ok(());
                }
            }
        }
    }
    // SuperGrok CLI speed-up: simple one-shot "open a website / app" requests are done
    // natively right away instead of waiting on the CLI agent's reasoning and tool search.
    if subscription_cli && !research {
        // "Open Sidekix chrome" / "launch sidekix chrome" / "new sidekix chrome window": launch the
        // managed Sidekix Chrome (CDP) natively. Checked BEFORE fast_play / fast_open and regardless
        // of attachments, because a melded sidekick's question arrives wrapped in window context
        // (and often a window screenshot), which used to send it to the CLI agent that opened
        // Sidekix.app instead.
        if let Some(last) = history.last().filter(|m| m.role == "user") {
            if let Some(url) = crate::fast_open::match_sidekix_chrome(&last.text) {
                let perms = app
                    .path()
                    .app_config_dir()
                    .map(|dir| crate::perms::load_permissions(dir.as_path()))
                    .ok();
                let allowed = perms.map(|p| !p.tool_off("open_app")).unwrap_or(true);
                if allowed {
                    let launched = match app.path().app_config_dir() {
                        Ok(dir) => crate::cdp::launch_sidekix_chrome_in(&dir, url.as_deref(), true).await,
                        Err(e) => Err(format!("Could not find Sidekix config folder: {e}")),
                    };
                    if let Ok(info) = launched {
                        emit_provider_mode(&app, request_id, settings::PROVIDER_SUBSCRIPTION_CLI, None);
                        let _ = app.emit("chat-delta", ChatDelta { id: request_id, text: crate::redact::redact_str(&info.message) });
                        crate::island::buddy_set_active(&app, &island_buddy_id, "done", &info.message);
                        if let Ok(mut map) = EMIT_CONTEXT.lock() {
                            map.remove(&request_id);
                        }
                        return Ok(());
                    }
                }
            }
        }
        let no_attachments = context.as_ref().map(|c| c.is_empty()).unwrap_or(true)
            && history.last().map(|m| m.image.is_none()).unwrap_or(false);
        if no_attachments {
            if let Some(last) = history.last() {
                // "play <song>" / "put on <song>" / "open YT Music and play <song>": look the song
                // up and start it in the YouTube Music web app without a CLI round-trip.
                if let Some(play) = crate::fast_play::match_play(&last.text) {
                    let perms = app
                        .path()
                        .app_config_dir()
                        .map(|dir| crate::perms::load_permissions(dir.as_path()))
                        .ok();
                    let allowed = perms.map(|p| !p.tool_off("open_url")).unwrap_or(true);
                    if allowed {
                        if let Some((video_id, song)) = crate::fast_play::resolve_song(&play.query).await {
                            if let Ok(in_app) = crate::fast_play::open_watch(&video_id) {
                                let what = if song.trim().is_empty() { play.label.clone() } else { song };
                                let reply = if in_app {
                                    format!("Playing {what} in YouTube Music.")
                                } else {
                                    format!("Playing {what} in YouTube Music (default browser).")
                                };
                                emit_provider_mode(&app, request_id, settings::PROVIDER_SUBSCRIPTION_CLI, None);
                                let _ = app.emit("chat-delta", ChatDelta { id: request_id, text: crate::redact::redact_str(&reply) });
                                crate::island::buddy_set_active(&app, &island_buddy_id, "done", &reply);
                                if let Ok(mut map) = EMIT_CONTEXT.lock() {
                                    map.remove(&request_id);
                                }
                                return Ok(());
                            }
                        }
                    }
                }
            }
            if let Some(last) = history.last() {
                if let Some(hit) = crate::fast_open::match_fast_open(&last.text, &crate::fast_open::installed_app_exact) {
                    let perms = app
                        .path()
                        .app_config_dir()
                        .map(|dir| crate::perms::load_permissions(dir.as_path()))
                        .ok();
                    let tool = match &hit {
                        crate::fast_open::FastOpen::Url(_) => "open_url",
                        crate::fast_open::FastOpen::App(_) => "open_app",
                        crate::fast_open::FastOpen::SidekixChrome(_) => "open_app",
                    };
                    let allowed = perms.map(|p| !p.tool_off(tool)).unwrap_or(true);
                    if allowed {
                        let opened = match &hit {
                            crate::fast_open::FastOpen::Url(url) => {
                                crate::apps::open_url(url).map(|_| format!("Opened {url}."))
                            }
                            crate::fast_open::FastOpen::App(name) => {
                                crate::apps::open_app(name).map(|_| format!("Opened {name}."))
                            }
                            crate::fast_open::FastOpen::SidekixChrome(url) => {
                                match app.path().app_config_dir() {
                                    Ok(dir) => crate::cdp::launch_sidekix_chrome_in(&dir, url.as_deref(), true)
                                        .await
                                        .map(|info| info.message),
                                    Err(e) => Err(format!("Could not find Sidekix config folder: {e}")),
                                }
                            }
                        };
                        if let Ok(reply) = opened {
                            emit_provider_mode(&app, request_id, settings::PROVIDER_SUBSCRIPTION_CLI, None);
                            let _ = app.emit("chat-delta", ChatDelta { id: request_id, text: crate::redact::redact_str(&reply) });
                            crate::island::buddy_set_active(&app, &island_buddy_id, "done", &reply);
                            if let Ok(mut map) = EMIT_CONTEXT.lock() {
                                map.remove(&request_id);
                            }
                            return Ok(());
                        }
                    }
                }
            }
        }
    }
    // Native "scroll this page" / "pause scroll" on macOS. The SuperGrok CLI agent has
    // no Sidekix window tools; it scrolled Safari with JavaScript via Apple Events, which Chrome
    // web apps refuse, and its own process can't post scroll events. Sidekix glides the stuck
    // window itself at the aboutMe speed (90 px/s), continuously, until pause/stop.
    #[cfg(target_os = "macos")]
    if !research {
        if let Some(last) = history.last().filter(|m| m.role == "user") {
            let trimmed_low = last.text.trim().to_ascii_lowercase();
            let wants_stop_chess = crate::chess_loop::is_running()
                && (crate::fast_scroll::is_bare_stop(&last.text)
                    || matches!(
                        trimmed_low.as_str(),
                        "stop storm" | "stop puzzle storm" | "stop chess" | "stop stockfish" | "stop auto play" | "stop autoplay"
                    ));
            if wants_stop_chess {
                crate::chess_loop::stop_with_app(&app);
                let reply = "Stopped the Stockfish Puzzle Storm demo.";
                emit_provider_mode(&app, request_id, &route, None);
                let _ = app.emit("chat-delta", ChatDelta { id: request_id, text: reply.into() });
                crate::island::buddy_set_active(&app, &island_buddy_id, "done", reply);
                if let Ok(mut map) = EMIT_CONTEXT.lock() {
                    map.remove(&request_id);
                }
                return Ok(());
            }
            if let Some(cmd) = crate::fast_scroll::match_scroll(&last.text) {
                use crate::fast_scroll::ScrollCommand;
                let bare = crate::fast_scroll::is_bare_stop(&last.text);
                let reply: Option<String> = match cmd {
                    ScrollCommand::Stop if bare && !crate::fast_scroll::any_running() => None,
                    ScrollCommand::Stop => {
                        let owner = crate::buddies::chat_for_request(request_id);
                        let hwnd = scroll_target_window(&owner);
                        let was = crate::fast_scroll::stop_routed(&owner, hwnd).await;
                        Some(if was { "Scroll paused.".to_string() } else { "Nothing is scrolling right now.".to_string() })
                    }
                    ScrollCommand::Start { down } => {
                        let perms = app
                            .path()
                            .app_config_dir()
                            .map(|dir| crate::perms::load_permissions(dir.as_path()))
                            .ok();
                        let allowed = perms.map(|p| !p.tool_off(crate::engage::ACT)).unwrap_or(true);
                        if !allowed {
                            None
                        } else {
                            let owner = crate::buddies::chat_for_request(request_id);
                            let mut target = crate::latch::anchor_for(&owner);
                            if target == 0 || !crate::winctx::exists(target) {
                                target = crate::latch::meld_work_area_for(&owner).first().copied().unwrap_or(0);
                            }
                            if target == 0 || !crate::winctx::exists(target) {
                                target = crate::macos_win::front_target_skipping(&[]).unwrap_or(0);
                            }
                            if target == 0 {
                                Some("I couldn't find a window to scroll. Stick me to the page's window and ask again.".to_string())
                            } else {
                                let speed = crate::fast_scroll::speed_from_about_me(&settings.about_me);
                                match crate::fast_scroll::start_routed(&owner, target, down, speed).await {
                                    Ok((title, _via)) => {
                                        let name = if title.trim().is_empty() { "the page".to_string() } else { title };
                                        let dir = if down { "down" } else { "up" };
                                        Some(format!(
                                            "Scrolling {name} {dir} with a continuous smooth glide at {} pixels per second. Say \"pause scroll\" to stop.",
                                            speed.round() as i64
                                        ))
                                    }
                                    Err(e) => Some(e),
                                }
                            }
                        }
                    }
                };
                if let Some(reply) = reply {
                    emit_provider_mode(&app, request_id, &route, None);
                    let _ = app.emit("chat-delta", ChatDelta { id: request_id, text: crate::redact::redact_str(&reply) });
                    crate::island::buddy_set_active(&app, &island_buddy_id, "done", &reply);
                    if let Ok(mut map) = EMIT_CONTEXT.lock() {
                        map.remove(&request_id);
                    }
                    return Ok(());
                }
            }
        }
    }
    let task_id = request_id.to_string();
    if let Some(last) = history.iter().rev().find(|m| m.role == "user") {
        crate::task_perms::on_user_message(&app, &last.text, &task_id);
        crate::playbook::begin_request(request_id, &last.text);
    } else {
        crate::playbook::begin_request(request_id, "");
    }
    crate::learned_allow::begin_request(&app, request_id);
    let user_text_for_db = history
        .iter()
        .rev()
        .find(|m| m.role == "user")
        .map(|m| m.text.as_str())
        .unwrap_or("");
    let db_msg_id = crate::db::record_turn_start("default", companion_id.as_deref(), user_text_for_db, request_id);
    if let Ok(mut buf) = TURN_BUFFER.lock() {
        buf.insert(request_id, String::new());
    }
    let (handle, registration) = futures_util::future::AbortHandle::new_pair();
    RUNNING.lock().expect("chat").insert(request_id, handle);
    let host = crate::tools::AppHost::new(app.clone(), request_id);
    let task = futures_util::future::Abortable::new(
        async {
            let ctx_files = context.unwrap_or_default();
            if local {
                emit_provider_mode(&app, request_id, settings::PROVIDER_LOCAL, None);
                crate::local::ask(&app, request_id, &settings, history, ctx_files).await
            } else if subscription_cli {
                emit_provider_mode(&app, request_id, settings::PROVIDER_SUBSCRIPTION_CLI, None);
                let app_for_notice = app.clone();
                crate::acp_cli::execute_with_chain(
                    crate::acp_cli::global_manager(),
                    &host,
                    &settings,
                    history,
                    research,
                    ctx_files,
                    move |reason| {
                        emit_provider_mode(
                            &app_for_notice,
                            request_id,
                            "api_key_fallback",
                            Some(reason.to_string()),
                        );
                    },
                    |slot_settings, fallback_history, fallback_ctx| {
                        let host_ref = &host;
                        async move {
                            crate::responses::ask(host_ref, &slot_settings, fallback_history, research, fallback_ctx).await
                        }
                    },
                )
                .await
            } else {
                emit_provider_mode(&app, request_id, settings::PROVIDER_API_KEY, None);
                crate::responses::ask(&host, &settings, history, research, ctx_files).await
            }
        },
        registration,
    );
    let result = task.await;
    crate::tools::Host::flush_text(&host);
    RUNNING.lock().expect("chat").remove(&request_id);
    if let Ok(mut map) = EMIT_CONTEXT.lock() {
        map.remove(&request_id);
    }
    crate::task_perms::on_task_end(&app, &task_id);
    // v0.9.5.2: after a successful request, save a playbook of the window steps that worked and
    // remember site-permission popups the user answered by hand.
    let succeeded = matches!(result, Ok(Ok(())));
    let captured_reply = TURN_BUFFER
        .lock()
        .ok()
        .and_then(|mut buf| buf.remove(&request_id))
        .unwrap_or_default();
    if let Some(ref msg_id) = db_msg_id {
        let db_status = if succeeded {
            "done"
        } else if result.is_err() {
            "interrupted"
        } else {
            "error"
        };
        crate::db::record_turn_finish(msg_id, &captured_reply, db_status);
    }
    let _ = crate::playbook::end_request(request_id, &crate::tools::workspace_dir(&app), succeeded);
    crate::learned_allow::end_request(&app, request_id, succeeded);
    if succeeded {
        let done_text = if captured_reply.trim().is_empty() {
            "Replied".to_string()
        } else {
            captured_reply.clone()
        };
        crate::island::buddy_set_active(&app, &island_buddy_id, "done", &done_text);
    } else if result.is_err() {
        crate::island::buddy_clear(&app, &island_buddy_id);
    } else if let Ok(Err(ref err)) = result {
        crate::island::buddy_set_active(&app, &island_buddy_id, "error", err);
    }
    result.unwrap_or_else(|_| Err(STOPPED.into()))
}

/// Requests in flight, so the checklist's Stop button can end one.
static RUNNING: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<u32, futures_util::future::AbortHandle>>> =
    std::sync::LazyLock::new(Default::default);
pub const STOPPED: &str = "Stopped.";

/// Let the checklist's Stop reach work started elsewhere (the local brain API).
pub fn track(request_id: u32, handle: futures_util::future::AbortHandle) {
    RUNNING.lock().expect("chat").insert(request_id, handle);
}

pub fn untrack(request_id: u32) {
    RUNNING.lock().expect("chat").remove(&request_id);
}

/// Stop a reply that is still coming in. Dropping the stream closes the connection to xAI.
#[tauri::command]
pub fn cancel_request(request_id: u32) -> bool {
    match RUNNING.lock().expect("chat").remove(&request_id) {
        Some(handle) => {
            handle.abort();
            true
        }
        None => false,
    }
}

#[allow(dead_code)]
async fn stream_reply(
    app: &AppHandle,
    request_id: u32,
    settings: &Settings,
    history: Vec<Outgoing>,
) -> Result<(), String> {
    let mut messages = Vec::with_capacity(history.len() + 1);
    messages.push(message_json("system", &system_text(&settings.user_name, &settings.about_me), None));
    for turn in &history {
        messages.push(message_json(&turn.role, &turn.text, turn.image.as_deref()));
    }
    let body = serde_json::json!({
        "model": settings.model,
        "messages": messages,
        "stream": true,
    });

    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(180))
        .build()
        .map_err(|err| format!("Could not start the network client: {err}"))?;

    let response = client
        .post(CHAT_URL)
        .bearer_auth(&settings.api_key)
        .header("user-agent", "Sidekix/0.9.5")
        .json(&body)
        .send()
        .await
        .map_err(|err| transport_error(&err))?;

    let status = response.status();
    if !status.is_success() {
        let code = status.as_u16();
        let body = response.text().await.unwrap_or_default();
        return Err(friendly_http_error(code, &body));
    }

    let mut buffer = SseBuffer::default();
    let mut stream = response.bytes_stream();
    let mut any_text = false;

    while let Some(chunk) = stream.next().await {
        let bytes = chunk.map_err(|err| transport_error(&err))?;
        let text = String::from_utf8_lossy(&bytes);
        let mut batch = String::new();
        for piece in buffer.push(&text) {
            match piece {
                SsePiece::Content(part) => batch.push_str(&part),
                SsePiece::Done => {
                    emit_batch(app, request_id, &batch)?;
                    return Ok(());
                }
                SsePiece::StreamError(message) => return Err(message),
                SsePiece::Ignore => {}
            }
        }
        if !batch.is_empty() {
            any_text = true;
            emit_batch(app, request_id, &batch)?;
        }
    }

    if any_text {
        Ok(())
    } else {
        Err("Grok sent an empty reply. Try again.".into())
    }
}

/// Phase A2: batch streamed text deltas over a 65 ms window (or immediately at 4 KB)
/// before emitting Tauri `chat-delta` events.
pub const COALESCE_WINDOW: Duration = Duration::from_millis(65);
pub const COALESCE_MAX_BYTES: usize = 4096;

#[derive(Debug)]
pub struct DeltaCoalescer {
    buf: String,
    first_queued_at: Option<std::time::Instant>,
    window: Duration,
    max_bytes: usize,
}

impl Default for DeltaCoalescer {
    fn default() -> Self {
        Self::new(COALESCE_WINDOW, COALESCE_MAX_BYTES)
    }
}

impl DeltaCoalescer {
    pub fn new(window: Duration, max_bytes: usize) -> Self {
        Self {
            buf: String::new(),
            first_queued_at: None,
            window,
            max_bytes,
        }
    }

    pub fn push(&mut self, text: &str, now: std::time::Instant) -> Option<String> {
        if text.is_empty() {
            return None;
        }
        if self.first_queued_at.is_none() {
            self.first_queued_at = Some(now);
        }
        self.buf.push_str(text);
        let expired = self
            .first_queued_at
            .map(|t| now.saturating_duration_since(t) >= self.window)
            .unwrap_or(false);
        if self.buf.len() >= self.max_bytes || expired {
            return self.flush();
        }
        None
    }

    pub fn flush(&mut self) -> Option<String> {
        self.first_queued_at = None;
        if self.buf.is_empty() {
            None
        } else {
            Some(std::mem::take(&mut self.buf))
        }
    }

    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }
}

struct SinkState {
    redactor: crate::redact::StreamRedactor,
    coalescer: DeltaCoalescer,
    timer_armed: bool,
}

/// Combines Phase A1 streaming secret redaction with Phase A2 delta coalescing.
pub struct StreamingTextSink {
    app: AppHandle,
    request_id: u32,
    state: std::sync::Arc<std::sync::Mutex<SinkState>>,
}

impl StreamingTextSink {
    pub fn new(app: AppHandle, request_id: u32) -> Self {
        Self {
            app,
            request_id,
            state: std::sync::Arc::new(std::sync::Mutex::new(SinkState {
                redactor: crate::redact::StreamRedactor::new(),
                coalescer: DeltaCoalescer::default(),
                timer_armed: false,
            })),
        }
    }

    pub fn push(&self, chunk: &str) -> Result<(), String> {
        if chunk.is_empty() {
            return Ok(());
        }
        let mut to_emit: Option<String> = None;
        let mut arm_timer = false;
        if let Ok(mut st) = self.state.lock() {
            let safe = st.redactor.push(chunk);
            if !safe.is_empty() {
                to_emit = st.coalescer.push(&safe, std::time::Instant::now());
                if to_emit.is_none() && !st.coalescer.is_empty() && !st.timer_armed {
                    st.timer_armed = true;
                    arm_timer = true;
                }
            }
        }
        if let Some(batch) = to_emit {
            emit_batch(&self.app, self.request_id, &batch)?;
        }
        if arm_timer {
            let app = self.app.clone();
            let request_id = self.request_id;
            let state = std::sync::Arc::clone(&self.state);
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    tokio::time::sleep(COALESCE_WINDOW).await;
                    let batch = if let Ok(mut st) = state.lock() {
                        st.timer_armed = false;
                        st.coalescer.flush()
                    } else {
                        None
                    };
                    if let Some(text) = batch {
                        let _ = emit_batch(&app, request_id, &text);
                    }
                });
            }
        }
        Ok(())
    }

    /// Flush only the coalescer without ending the redactor's sliding tail.
    pub fn flush_coalesced(&self) {
        let batch = if let Ok(mut st) = self.state.lock() {
            st.timer_armed = false;
            st.coalescer.flush()
        } else {
            None
        };
        if let Some(text) = batch {
            let _ = emit_batch(&self.app, self.request_id, &text);
        }
    }

    /// Flush both the redactor tail and the coalescer at end of stream / tool call / error.
    pub fn finish(&self) {
        let batch = if let Ok(mut st) = self.state.lock() {
            st.timer_armed = false;
            let tail = st.redactor.finish();
            let mut out = st.coalescer.flush().unwrap_or_default();
            out.push_str(&tail);
            if out.is_empty() { None } else { Some(out) }
        } else {
            None
        };
        if let Some(text) = batch {
            let _ = emit_batch(&self.app, self.request_id, &text);
        }
    }
}

static TURN_BUFFER: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<u32, String>>> =
    std::sync::LazyLock::new(Default::default);

fn emit_batch(app: &AppHandle, request_id: u32, text: &str) -> Result<(), String> {
    if text.is_empty() {
        return Ok(());
    }
    if let Ok(mut map) = TURN_BUFFER.lock() {
        if let Some(buf) = map.get_mut(&request_id) {
            if buf.len() < 65_536 {
                buf.push_str(text);
            }
        }
    }
    app.emit(
        "chat-delta",
        ChatDelta {
            id: request_id,
            text: text.to_string(),
        },
    )
    .map_err(|err| format!("Could not update the chat window: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_content_and_ignores_reasoning() {
        let reasoning = r#"data: {"choices":[{"delta":{"reasoning_content":"hmm"}}]}"#;
        assert_eq!(parse_sse_line(reasoning), SsePiece::Ignore);
        let word = r#"data: {"choices":[{"delta":{"content":"Hi"}}]}"#;
        assert_eq!(parse_sse_line(word), SsePiece::Content("Hi".into()));
        assert_eq!(parse_sse_line("data: [DONE]"), SsePiece::Done);
        assert_eq!(parse_sse_line(""), SsePiece::Ignore);
    }

    #[test]
    fn rejoins_a_line_split_across_chunks() {
        let mut buffer = SseBuffer::default();
        let first = buffer.push("data: {\"choices\":[{\"delta\":{\"content\":\"Hel");
        assert!(first.is_empty());
        let second = buffer.push("lo\"}}]}\n");
        assert_eq!(second, vec![SsePiece::Content("Hello".into())]);
    }

    #[test]
    fn auth_errors_do_not_echo_the_response_body() {
        let message =
            friendly_http_error(401, "{\"error\":{\"message\":\"bad\"},\"key\":\"secret\"}");
        assert!(message.contains("API key"));
        assert!(!message.contains("secret"));
    }

    #[test]
    fn other_errors_use_xai_message() {
        let message = friendly_http_error(400, "{\"error\":{\"message\":\"model is retired\"}}");
        assert_eq!(message, "xAI says: model is retired");
    }

    #[test]
    fn drops_old_turns_and_requires_a_user_message() {
        let mut messages = Vec::new();
        // 0 is "user", so an odd count ends on a user message.
        for index in 0..31 {
            messages.push(IncomingMessage {
                role: if index % 2 == 0 { "user" } else { "assistant" }.into(),
                content: format!("m{index}"),
                image_data_url: None,
            });
        }
        let clean = sanitize(messages).unwrap();
        assert_eq!(clean.len(), 24);
        assert_eq!(clean.last().unwrap().role, "user");
        let err = sanitize(vec![IncomingMessage {
            role: "assistant".into(),
            content: "only a reply".into(),
            image_data_url: None,
        }]);
        assert!(err.is_err());
    }

    #[test]
    fn coalescer_batches_small_deltas_and_flushes_on_window_size_and_final() {
        let t0 = std::time::Instant::now();
        let mut c = DeltaCoalescer::new(Duration::from_millis(65), 16);
        assert_eq!(c.push("hel", t0), None);
        assert_eq!(c.push("lo ", t0 + Duration::from_millis(20)), None);
        // Window elapsed -> flushes combined deltas
        assert_eq!(
            c.push("world", t0 + Duration::from_millis(70)),
            Some("hello world".to_string())
        );
        // Size threshold -> immediate flush
        assert_eq!(
            c.push("0123456789abcdef", t0 + Duration::from_millis(75)),
            Some("0123456789abcdef".to_string())
        );
        // Final flush on end-of-stream
        assert_eq!(c.push("tail", t0 + Duration::from_millis(80)), None);
        assert_eq!(c.flush(), Some("tail".to_string()));
        assert_eq!(c.flush(), None);
    }
}

/// Window a native scroll request applies to: the window this sidekick is stuck to, else the
/// front window that isn't Sidekix.
#[cfg(target_os = "macos")]
fn scroll_target_window(owner: &str) -> isize {
    let mut target = crate::latch::anchor_for(owner);
    if target == 0 || !crate::winctx::exists(target) {
        target = crate::latch::meld_work_area_for(owner).first().copied().unwrap_or(0);
    }
    if target == 0 || !crate::winctx::exists(target) {
        target = crate::macos_win::front_target_skipping(&[]).unwrap_or(0);
    }
    target
}
