//! v0.9.5: a local model instead of xAI for chat. Any OpenAI-compatible server works: LM Studio
//! (http://localhost:1234/v1), Ollama (http://localhost:11434/v1), or another machine on the
//! network (http://192.168.x.x:1234/v1). Model list from GET {base}/models, replies streamed from
//! POST {base}/chat/completions. No xAI tools (web search, files, apps) run on this path; attached
//! context files are read here and put into the prompt instead.

use futures_util::StreamExt;
use serde::Serialize;
use serde_json::{json, Value};
use std::time::Duration;
use tauri::{AppHandle, Emitter};

use crate::chat::{self, Outgoing, SseBuffer, SsePiece};
use crate::settings::{self, Settings};
use crate::tools::ContextFile;

fn client(timeout: u64) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(timeout))
        .build()
        .map_err(|err| format!("Could not start the network client: {err}"))
}

fn base_of(base: &str) -> Result<String, String> {
    let base = base.trim().trim_end_matches('/').to_string();
    if !(base.starts_with("http://") || base.starts_with("https://")) {
        return Err("The base URL should start with http:// (for example http://localhost:1234/v1).".into());
    }
    Ok(base)
}

fn reach_error(base: &str, err: &reqwest::Error) -> String {
    eprintln!("Sidekix: local model request failed: {err}");
    if err.is_timeout() {
        format!("The local model at {base} took too long to answer.")
    } else {
        format!("Couldn't reach the local model server at {base}. Is it running, and is the server started?")
    }
}

fn with_key(req: reqwest::RequestBuilder, key: &str) -> reqwest::RequestBuilder {
    if key.trim().is_empty() { req } else { req.bearer_auth(key.trim()) }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalModel {
    id: String,
    /// Context length in tokens, when the server reports it.
    context_tokens: Option<u64>,
}

fn context_of(item: &Value) -> Option<u64> {
    for key in ["max_context_length", "context_length", "context_window", "max_model_len", "max_context_tokens"] {
        if let Some(n) = item.get(key).and_then(Value::as_u64) {
            return Some(n);
        }
    }
    None
}

/// The models the local server offers.
#[tauri::command]
pub async fn local_models(base_url: String, api_key: Option<String>) -> Result<Vec<LocalModel>, String> {
    let base = base_of(&base_url)?;
    let key = api_key.unwrap_or_default();
    let response = with_key(client(20)?.get(format!("{base}/models")), &key)
        .send()
        .await
        .map_err(|err| reach_error(&base, &err))?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("The local server answered HTTP {} to /models.", status.as_u16()));
    }
    let body: Value = response.json().await.map_err(|_| "The local server's model list wasn't JSON.".to_string())?;
    let list = body.get("data").and_then(Value::as_array).or_else(|| body.get("models").and_then(Value::as_array)).cloned().unwrap_or_default();
    let mut out: Vec<LocalModel> = list
        .iter()
        .filter_map(|item| {
            let id = item.get("id").or_else(|| item.get("name")).and_then(Value::as_str)?;
            Some(LocalModel { id: id.to_string(), context_tokens: context_of(item) })
        })
        .collect();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

/// A tiny chat request to the chosen model. Ok(reply) or a plain error.
#[tauri::command]
pub async fn local_test(base_url: String, api_key: Option<String>, model: String) -> Result<String, String> {
    let base = base_of(&base_url)?;
    let key = api_key.unwrap_or_default();
    if model.trim().is_empty() {
        return Err("Pick a model first.".into());
    }
    let body = json!({
        "model": model.trim(),
        "messages": [{ "role": "user", "content": "Reply with the single word OK." }],
        "max_tokens": 16,
        "stream": false,
    });
    let started = std::time::Instant::now();
    let response = with_key(client(120)?.post(format!("{base}/chat/completions")), &key)
        .json(&body)
        .send()
        .await
        .map_err(|err| reach_error(&base, &err))?;
    let status = response.status();
    let text = response.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!("HTTP {}: {}", status.as_u16(), error_message(&text)));
    }
    let reply = serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|v| v.pointer("/choices/0/message/content").and_then(Value::as_str).map(|s| s.trim().to_string()))
        .unwrap_or_default();
    Ok(format!("OK: {} answered in {:.1} s{}", model.trim(), started.elapsed().as_secs_f64(), if reply.is_empty() { String::new() } else { format!(" (\"{}\")", reply.chars().take(40).collect::<String>()) }))
}

fn error_message(body: &str) -> String {
    if let Ok(v) = serde_json::from_str::<Value>(body) {
        for path in ["/error/message", "/error", "/message"] {
            if let Some(s) = v.pointer(path).and_then(Value::as_str) {
                return s.chars().take(240).collect();
            }
        }
    }
    body.trim().chars().take(240).collect()
}

fn message_json(role: &str, text: &str, image: Option<&str>) -> Value {
    match image {
        Some(url) => json!({
            "role": role,
            "content": [
                { "type": "text", "text": text },
                { "type": "image_url", "image_url": { "url": url } }
            ]
        }),
        None => json!({ "role": role, "content": text }),
    }
}

/// Text of an attached context file, for models that have no file tools.
fn context_text(context: &[ContextFile], budget: usize) -> String {
    let mut out = String::new();
    let mut left = budget;
    for file in context.iter().take(10) {
        if left < 400 {
            break;
        }
        let path = std::path::Path::new(&file.path);
        let ext = crate::files::ext_of(path);
        let text = if crate::markitdown::is_doc_ext(&ext) {
            crate::markitdown::convert(path).ok()
        } else {
            std::fs::read(path).ok().and_then(|bytes| crate::files::extract_text(&ext, &bytes).ok())
        };
        let Some(text) = text.filter(|t| !t.trim().is_empty()) else { continue };
        let take: String = text.chars().take(left).collect();
        left = left.saturating_sub(take.len());
        out.push_str(&format!("\n\n--- {} ---\n{}", file.name, take));
        if take.len() < text.len() {
            out.push_str("\n[Truncated to fit the context budget.]");
        }
    }
    out
}

/// Answer with the local model, streaming pieces to the page like the xAI path does.
pub async fn ask(app: &AppHandle, request_id: u32, settings: &Settings, mut history: Vec<Outgoing>, context: Vec<ContextFile>) -> Result<(), String> {
    let base = base_of(&settings.local_base_url)?;
    // Context budget: the model's own length when known (keep room for the reply), else ~24k tokens.
    let budget_chars = if settings.local_context_tokens > 0 {
        ((settings.local_context_tokens as usize).saturating_sub(2048).max(2048)) * 3
    } else {
        24_000 * 4
    };
    let attached = context_text(&context, budget_chars / 2);
    let mut system = String::from("You are a concise desktop companion in a small always-on-top window. Keep replies short and plain unless the user asks for more.");
    if !settings.user_name.trim().is_empty() {
        system.push_str(&format!("\nThe user's name is {}.", settings.user_name.trim()));
    }
    if !settings.about_me.trim().is_empty() {
        system.push_str(&format!("\n\nAbout the user, from their own note:\n{}", settings.about_me.trim()));
    }
    if !attached.is_empty() {
        system.push_str("\n\nFiles the user attached to this chat:");
        system.push_str(&attached);
    }
    // Drop oldest turns until everything fits.
    let size = |h: &[Outgoing]| h.iter().map(|m| m.text.len()).sum::<usize>();
    while history.len() > 1 && size(&history) + system.len() > budget_chars {
        history.remove(0);
    }
    let had_image = history.iter().any(|m| m.image.is_some());

    let build = |with_images: bool| {
        let mut messages = vec![message_json("system", &system, None)];
        for turn in &history {
            let image = if with_images { turn.image.as_deref() } else { None };
            let text = if !with_images && turn.image.is_some() {
                format!("{}\n(A picture was attached, but this local model can't see images.)", turn.text)
            } else {
                turn.text.clone()
            };
            messages.push(message_json(&turn.role, &text, image));
        }
        json!({ "model": settings.local_model, "messages": messages, "stream": true })
    };

    let client = client(600)?;
    let mut with_images = had_image;
    let response = loop {
        let response = with_key(client.post(format!("{base}/chat/completions")), &settings.local_api_key)
            .header("user-agent", concat!("Sidekix/", env!("CARGO_PKG_VERSION")))
            .json(&build(with_images))
            .send()
            .await
            .map_err(|err| reach_error(&base, &err))?;
        if response.status().is_success() {
            break response;
        }
        let code = response.status().as_u16();
        let text = response.text().await.unwrap_or_default();
        if with_images {
            // Probably a text-only model: try again without the picture.
            with_images = false;
            continue;
        }
        return Err(format!("The local model returned an error (HTTP {code}): {}", error_message(&text)));
    };

    let mut buffer = SseBuffer::default();
    let mut stream = response.bytes_stream();
    let mut any_text = false;
    let emit = |text: &str| -> Result<(), String> {
        if text.is_empty() {
            return Ok(());
        }
        app.emit("chat-delta", chat::ChatDelta { id: request_id, text: crate::redact::redact_str(text) }).map_err(|err| format!("Could not update the chat window: {err}"))
    };
    while let Some(chunk) = stream.next().await {
        let bytes = chunk.map_err(|err| reach_error(&base, &err))?;
        let text = String::from_utf8_lossy(&bytes);
        let mut batch = String::new();
        for piece in buffer.push(&text) {
            match piece {
                SsePiece::Content(part) => batch.push_str(&part),
                SsePiece::Done => {
                    emit(&batch)?;
                    return Ok(());
                }
                SsePiece::StreamError(message) => return Err(message),
                SsePiece::Ignore => {}
            }
        }
        if !batch.is_empty() {
            any_text = true;
            emit(&batch)?;
        }
    }
    if any_text {
        Ok(())
    } else {
        Err("The local model sent an empty reply. Try again.".into())
    }
}

/// Settings > Local model: is chat using a local model, and is an xAI key saved (for voice)?
#[tauri::command]
pub fn local_status(app: AppHandle) -> Value {
    let s = settings::load(&app).unwrap_or_default().normalized();
    json!({ "active": s.local_active(), "xaiKey": !s.api_key.is_empty(), "model": s.local_model })
}

#[allow(unused_imports)]
use chat::STOPPED;
