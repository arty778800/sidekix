//! Generalized two-layer Instant Actions <-> Chrome DevTools Protocol (CDP) bridge.
//!
//! - Layer 1 (`cdp_steps`): Deterministic multi-step CDP macro running inside Sidekix Chrome
//!   without moving the OS mouse or stealing focus.
//! - Layer 2 (`cdp_handoff`): Dedicated Sidekix Chrome window + optional CDP setup steps +
//!   spawned Web-linked Sidekick bound directly to that exact `targetId`.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::Path;
use std::time::Duration;
use tauri::{AppHandle, Manager};

const MAX_STEPS: usize = 20;
const MAX_WAIT_TIMEOUT_MS: u64 = 10_000;
const MAX_SLEEP_MS: u64 = 3_000;
const POLL_INTERVAL_MS: u64 = 200;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum CdpStep {
    Navigate {
        url: String,
    },
    WaitFor {
        #[serde(default)]
        selector: Option<String>,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        timeout_ms: Option<u64>,
    },
    Click {
        #[serde(default)]
        selector: Option<String>,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        aria_label: Option<String>,
        #[serde(default)]
        timeout_ms: Option<u64>,
        #[serde(default)]
        optional: bool,
    },
    Type {
        #[serde(default)]
        selector: Option<String>,
        text: String,
        #[serde(default)]
        optional: bool,
    },
    PressKey {
        key: String,
        #[serde(default)]
        optional: bool,
    },
    SleepMs {
        ms: u64,
    },
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CdpStepsSpec {
    #[serde(default = "default_true")]
    pub new_window: bool,
    #[serde(default)]
    pub start_url: Option<String>,
    #[serde(default)]
    pub steps: Vec<CdpStep>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CdpHandoffSpec {
    pub url: String,
    #[serde(default)]
    pub setup_steps: Vec<CdpStep>,
    #[serde(default = "default_true")]
    pub new_window: bool,
    #[serde(default)]
    pub companion_name: Option<String>,
    #[serde(default)]
    pub preferred_skin: Option<String>,
    pub mission_prompt: String,
    #[serde(default)]
    pub goal_summary: String,
    /// Optional deterministic runner ("stockfish_storm") that executes locally without an LLM sidekick.
    #[serde(default)]
    pub runner: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CdpHandoffPayload {
    pub buddy_id: String,
    pub chat_label: String,
    pub target_id: String,
    pub url: String,
    pub mission_prompt: String,
    pub goal_summary: String,
}

#[derive(Debug, Clone)]
pub struct CdpMacroOutcome {
    pub target_id: String,
    pub url: String,
    pub summary: String,
    pub steps_ok: usize,
    pub optional_skipped: usize,
}

fn url_encode_query_param(q: &str) -> String {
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

pub fn substitute_url_query(template: &str, query: Option<&str>) -> Result<String, String> {
    let resolved = if let Some(q) = query {
        template.replace("{query}", &url_encode_query_param(q))
    } else {
        template.to_string()
    };
    if resolved.contains("{query}") {
        return Err("Missing query parameter for CDP URL template.".into());
    }
    crate::app_probe::validate_probe_url(&resolved)?;
    Ok(resolved)
}

pub fn substitute_text_query(template: &str, query: Option<&str>) -> Result<String, String> {
    let resolved = if let Some(q) = query {
        template.replace("{query}", q)
    } else {
        template.to_string()
    };
    if resolved.contains("{query}") {
        return Err("Missing query parameter for CDP text step.".into());
    }
    Ok(resolved)
}

fn validate_url_template(raw: &str) -> Result<(), String> {
    let sample = raw.replace("{query}", "sample");
    crate::app_probe::validate_probe_url(&sample).map(|_| ())
}

fn validate_steps(steps: &[CdpStep]) -> Result<(), String> {
    if steps.len() > MAX_STEPS {
        return Err(format!("CDP macro exceeds maximum of {MAX_STEPS} steps."));
    }
    for (idx, step) in steps.iter().enumerate() {
        match step {
            CdpStep::Navigate { url } => {
                validate_url_template(url)
                    .map_err(|e| format!("Step {} navigate URL blocked: {e}", idx + 1))?;
            }
            CdpStep::WaitFor {
                selector,
                text,
                timeout_ms,
            } => {
                if selector.as_deref().map(str::trim).unwrap_or("").is_empty()
                    && text.as_deref().map(str::trim).unwrap_or("").is_empty()
                {
                    return Err(format!("Step {} wait_for needs selector or text.", idx + 1));
                }
                if let Some(ms) = timeout_ms {
                    if *ms > MAX_WAIT_TIMEOUT_MS {
                        return Err(format!(
                            "Step {} wait_for timeout exceeds {} ms.",
                            idx + 1,
                            MAX_WAIT_TIMEOUT_MS
                        ));
                    }
                }
            }
            CdpStep::Click {
                selector,
                text,
                aria_label,
                timeout_ms,
                ..
            } => {
                let has_target = !selector.as_deref().map(str::trim).unwrap_or("").is_empty()
                    || !text.as_deref().map(str::trim).unwrap_or("").is_empty()
                    || !aria_label.as_deref().map(str::trim).unwrap_or("").is_empty();
                if !has_target {
                    return Err(format!(
                        "Step {} click needs selector, text, or aria_label.",
                        idx + 1
                    ));
                }
                if let Some(ms) = timeout_ms {
                    if *ms > MAX_WAIT_TIMEOUT_MS {
                        return Err(format!(
                            "Step {} click timeout exceeds {} ms.",
                            idx + 1,
                            MAX_WAIT_TIMEOUT_MS
                        ));
                    }
                }
            }
            CdpStep::Type { text, .. } => {
                if text.is_empty() {
                    return Err(format!("Step {} type text cannot be empty.", idx + 1));
                }
            }
            CdpStep::PressKey { key, .. } => {
                if key.trim().is_empty() {
                    return Err(format!("Step {} press_key key cannot be empty.", idx + 1));
                }
            }
            CdpStep::SleepMs { ms } => {
                if *ms > MAX_SLEEP_MS {
                    return Err(format!(
                        "Step {} sleep_ms exceeds {} ms.",
                        idx + 1,
                        MAX_SLEEP_MS
                    ));
                }
            }
        }
    }
    Ok(())
}

pub fn parse_and_validate_steps(raw_json: &str) -> Result<CdpStepsSpec, String> {
    let spec: CdpStepsSpec = serde_json::from_str(raw_json)
        .map_err(|e| format!("Invalid cdp_steps JSON spec: {e}"))?;
    if let Some(ref u) = spec.start_url {
        validate_url_template(u)?;
    }
    if spec.start_url.is_none() && spec.steps.is_empty() {
        return Err("cdp_steps requires startUrl or at least one step.".into());
    }
    validate_steps(&spec.steps)?;
    Ok(spec)
}

pub fn parse_and_validate_handoff(raw_json: &str) -> Result<CdpHandoffSpec, String> {
    let spec: CdpHandoffSpec = serde_json::from_str(raw_json)
        .map_err(|e| format!("Invalid cdp_handoff JSON spec: {e}"))?;
    validate_url_template(&spec.url)?;
    if spec.mission_prompt.trim().is_empty() {
        return Err("cdp_handoff requires a non-empty missionPrompt.".into());
    }
    validate_steps(&spec.setup_steps)?;
    Ok(spec)
}

/// Build a safe JSON-encoded JS locator returning `{ found, x, y }` for a visible DOM element.
pub fn build_element_locator_js(
    selector: Option<&str>,
    text: Option<&str>,
    aria_label: Option<&str>,
    scroll_into_view: bool,
) -> String {
    let sel_json = serde_json::to_string(&selector.unwrap_or("")).unwrap_or_else(|_| "\"\"".into());
    let txt_json = serde_json::to_string(&text.unwrap_or("")).unwrap_or_else(|_| "\"\"".into());
    let aria_json = serde_json::to_string(&aria_label.unwrap_or("")).unwrap_or_else(|_| "\"\"".into());
    let scroll_flag = if scroll_into_view { "true" } else { "false" };
    format!(
        r#"(() => {{
  const sel = {sel_json}.trim();
  const txt = {txt_json}.trim().toLowerCase();
  const aria = {aria_json}.trim().toLowerCase();
  const isVisible = (el) => {{
    if (!el || typeof el.getBoundingClientRect !== 'function') return false;
    const r = el.getBoundingClientRect();
    if (r.width < 2 || r.height < 2) return false;
    const st = window.getComputedStyle(el);
    return st && st.visibility !== 'hidden' && st.display !== 'none' && parseFloat(st.opacity || '1') > 0.02;
  }};
  let el = null;
  if (sel) {{
    const all = Array.from(document.querySelectorAll(sel));
    el = all.find(isVisible) || null;
  }}
  if (!el && aria) {{
    const all = Array.from(document.querySelectorAll('[aria-label], button, a, [role="button"]'));
    el = all.find((n) => isVisible(n) && (n.getAttribute('aria-label') || '').toLowerCase().includes(aria)) || null;
  }}
  if (!el && txt) {{
    const all = Array.from(document.querySelectorAll('button, a, [role="button"], input[type="submit"], input[type="button"], [tabindex]'));
    el = all.find((n) => isVisible(n) && (n.innerText || n.textContent || n.value || '').trim().toLowerCase().includes(txt)) || null;
  }}
  if (!el) return {{ found: false }};
  if ({scroll_flag} && typeof el.scrollIntoView === 'function') {{
    el.scrollIntoView({{ block: 'center', inline: 'center', behavior: 'instant' }});
  }}
  const r = el.getBoundingClientRect();
  return {{ found: true, x: Math.round(r.left + r.width / 2), y: Math.round(r.top + r.height / 2) }};
}})()"#
    )
}

async fn eval_json(port: u16, session_id: &str, expr: &str) -> Result<Value, String> {
    let res = crate::cdp::send_on_session(
        port,
        session_id,
        "Runtime.evaluate",
        json!({
            "expression": expr,
            "returnByValue": true,
            "awaitPromise": false
        }),
        Duration::from_secs(4),
    )
    .await?;
    Ok(res
        .get("result")
        .and_then(|r| r.get("value"))
        .cloned()
        .unwrap_or(Value::Null))
}

async fn wait_for_element(
    port: u16,
    session_id: &str,
    selector: Option<&str>,
    text: Option<&str>,
    aria_label: Option<&str>,
    timeout_ms: u64,
    scroll: bool,
) -> Result<Option<(f64, f64)>, String> {
    let bounded = timeout_ms.min(MAX_WAIT_TIMEOUT_MS).max(200);
    let deadline = tokio::time::Instant::now() + Duration::from_millis(bounded);
    let js = build_element_locator_js(selector, text, aria_label, scroll);
    loop {
        if let Ok(val) = eval_json(port, session_id, &js).await {
            if val.get("found").and_then(Value::as_bool) == Some(true) {
                let x = val.get("x").and_then(Value::as_f64).unwrap_or(0.0);
                let y = val.get("y").and_then(Value::as_f64).unwrap_or(0.0);
                return Ok(Some((x, y)));
            }
        }
        if tokio::time::Instant::now() >= deadline {
            return Ok(None);
        }
        tokio::time::sleep(Duration::from_millis(POLL_INTERVAL_MS)).await;
    }
}

async fn dispatch_cdp_click(port: u16, session_id: &str, x: f64, y: f64) -> Result<(), String> {
    for (ev_type, buttons, click_count) in [
        ("mouseMoved", 0, 0),
        ("mousePressed", 1, 1),
        ("mouseReleased", 0, 1),
    ] {
        crate::cdp::send_on_session(
            port,
            session_id,
            "Input.dispatchMouseEvent",
            json!({
                "type": ev_type,
                "x": x,
                "y": y,
                "button": "left",
                "buttons": buttons,
                "clickCount": click_count
            }),
            Duration::from_secs(3),
        )
        .await?;
    }
    Ok(())
}

async fn run_steps_on_session(
    port: u16,
    session_id: &str,
    steps: &[CdpStep],
    query: Option<&str>,
    current_url: &mut String,
) -> Result<(usize, usize), String> {
    let mut ok_count = 0usize;
    let mut optional_skipped = 0usize;

    for (idx, step) in steps.iter().enumerate() {
        let step_num = idx + 1;
        match step {
            CdpStep::Navigate { url } => {
                let final_url = substitute_url_query(url, query)?;
                crate::cdp::send_on_session(
                    port,
                    session_id,
                    "Page.navigate",
                    json!({ "url": final_url }),
                    Duration::from_secs(5),
                )
                .await
                .map_err(|e| format!("Step {step_num} navigate failed: {e}"))?;
                *current_url = final_url;
                tokio::time::sleep(Duration::from_millis(450)).await;
                ok_count += 1;
            }
            CdpStep::WaitFor {
                selector,
                text,
                timeout_ms,
            } => {
                let found = wait_for_element(
                    port,
                    session_id,
                    selector.as_deref(),
                    text.as_deref(),
                    None,
                    timeout_ms.unwrap_or(5000),
                    false,
                )
                .await?;
                if found.is_none() {
                    return Err(format!("Step {step_num} wait_for timed out."));
                }
                ok_count += 1;
            }
            CdpStep::Click {
                selector,
                text,
                aria_label,
                timeout_ms,
                optional,
            } => {
                let found = wait_for_element(
                    port,
                    session_id,
                    selector.as_deref(),
                    text.as_deref(),
                    aria_label.as_deref(),
                    timeout_ms.unwrap_or(4500),
                    true,
                )
                .await?;
                match found {
                    Some((x, y)) => {
                        dispatch_cdp_click(port, session_id, x, y)
                            .await
                            .map_err(|e| format!("Step {step_num} click failed: {e}"))?;
                        ok_count += 1;
                    }
                    None if *optional => {
                        optional_skipped += 1;
                    }
                    None => {
                        return Err(format!(
                            "Step {step_num} click could not find target element."
                        ));
                    }
                }
            }
            CdpStep::Type {
                selector,
                text,
                optional,
            } => {
                let resolved = substitute_text_query(text, query)?;
                if let Some(sel) = selector.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    let found =
                        wait_for_element(port, session_id, Some(sel), None, None, 3500, true)
                            .await?;
                    match found {
                        Some((x, y)) => {
                            let _ = dispatch_cdp_click(port, session_id, x, y).await;
                        }
                        None if *optional => {
                            optional_skipped += 1;
                            continue;
                        }
                        None => {
                            return Err(format!(
                                "Step {step_num} type could not find input '{sel}'."
                            ));
                        }
                    }
                }
                crate::cdp::send_on_session(
                    port,
                    session_id,
                    "Input.insertText",
                    json!({ "text": resolved }),
                    Duration::from_secs(3),
                )
                .await
                .map_err(|e| format!("Step {step_num} type failed: {e}"))?;
                ok_count += 1;
            }
            CdpStep::PressKey { key, optional } => {
                let desc = crate::cdp::key_descriptor(key);
                let down = crate::cdp::send_on_session(
                    port,
                    session_id,
                    "Input.dispatchKeyEvent",
                    json!({
                        "type": "keyDown",
                        "key": desc.key,
                        "code": desc.code,
                        "windowsVirtualKeyCode": desc.vk,
                        "nativeVirtualKeyCode": desc.vk
                    }),
                    Duration::from_secs(3),
                )
                .await;
                let up = crate::cdp::send_on_session(
                    port,
                    session_id,
                    "Input.dispatchKeyEvent",
                    json!({
                        "type": "keyUp",
                        "key": desc.key,
                        "code": desc.code,
                        "windowsVirtualKeyCode": desc.vk,
                        "nativeVirtualKeyCode": desc.vk
                    }),
                    Duration::from_secs(3),
                )
                .await;
                if down.is_err() || up.is_err() {
                    if *optional {
                        optional_skipped += 1;
                    } else {
                        return Err(format!("Step {step_num} press_key '{key}' failed."));
                    }
                } else {
                    ok_count += 1;
                }
            }
            CdpStep::SleepMs { ms } => {
                tokio::time::sleep(Duration::from_millis((*ms).min(MAX_SLEEP_MS))).await;
                ok_count += 1;
            }
        }
    }

    Ok((ok_count, optional_skipped))
}

/// Layer 1: Execute a deterministic multi-step CDP macro in Sidekix Chrome.
pub async fn execute_cdp_steps(
    config_dir: &Path,
    raw_json: &str,
    query: Option<&str>,
) -> Result<CdpMacroOutcome, String> {
    let spec = parse_and_validate_steps(raw_json)?;
    let initial_url = match spec.start_url.as_deref() {
        Some(u) => substitute_url_query(u, query)?,
        None => "about:blank".to_string(),
    };
    let port = crate::cdp::ensure_sidekix_chrome(config_dir, Some("about:blank")).await?;
    let handle = crate::cdp::create_and_attach_target(port, &initial_url, spec.new_window).await?;
    if initial_url != "about:blank" {
        tokio::time::sleep(Duration::from_millis(650)).await;
    }
    let mut current_url = initial_url;
    let (steps_ok, optional_skipped) = run_steps_on_session(
        handle.port,
        &handle.session_id,
        &spec.steps,
        query,
        &mut current_url,
    )
    .await?;

    let summary = if optional_skipped > 0 {
        format!(
            "Ran {steps_ok} CDP step(s) in Sidekix Chrome ({optional_skipped} optional skipped) at {current_url}."
        )
    } else {
        format!("Ran {steps_ok} CDP step(s) in Sidekix Chrome at {current_url}.")
    };

    Ok(CdpMacroOutcome {
        target_id: handle.target_id,
        url: current_url,
        summary,
        steps_ok,
        optional_skipped,
    })
}

/// Layer 2: Open a dedicated Sidekix Chrome window, run optional CDP setup steps,
/// spawn a Web-linked Sidekick bound exclusively to that `targetId`, and hand off the mission.
pub async fn execute_cdp_handoff(
    app: &AppHandle,
    raw_json: &str,
    query: Option<&str>,
) -> Result<(String, Option<CdpHandoffPayload>), String> {
    let spec = parse_and_validate_handoff(raw_json)?;
    let final_url = substitute_url_query(&spec.url, query)?;
    let mission_prompt = substitute_text_query(&spec.mission_prompt, query)?;
    let goal_summary = if spec.goal_summary.trim().is_empty() {
        format!("Web-linked mission on {final_url}")
    } else {
        substitute_text_query(&spec.goal_summary, query)?
    };

    let config_dir = app
        .path()
        .app_config_dir()
        .map_err(|e| format!("Could not find Sidekix config folder: {e}"))?;

    let port = crate::cdp::ensure_sidekix_chrome(&config_dir, Some("about:blank")).await?;
    let handle = crate::cdp::create_and_attach_target(port, &final_url, spec.new_window).await?;
    tokio::time::sleep(Duration::from_millis(650)).await;

    let mut current_url = final_url.clone();
    if !spec.setup_steps.is_empty() {
        let _ = run_steps_on_session(
            handle.port,
            &handle.session_id,
            &spec.setup_steps,
            query,
            &mut current_url,
        )
        .await?;
    }

    if spec.runner.as_deref() == Some("stockfish_storm") {
        let reply = crate::chess_loop::start_storm_loop(
            app.clone(),
            handle,
            current_url,
            goal_summary,
        )?;
        return Ok((reply, None));
    }

    let (buddy_id, chat_label) =
        crate::buddies::spawn_for_handoff(app, spec.preferred_skin.as_deref()).await?;

    let title = spec
        .companion_name
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&goal_summary);

    crate::cdp::bind_target_to_owner(
        Some(app),
        &buddy_id,
        handle.port,
        &handle.target_id,
        &handle.session_id,
        &current_url,
        title,
    )?;

    crate::island::buddy_set_active(app, &buddy_id, "working", &goal_summary);
    crate::buddies::deliver_handoff_prompt(app, &chat_label, &mission_prompt)?;

    let payload = CdpHandoffPayload {
        buddy_id: buddy_id.clone(),
        chat_label,
        target_id: handle.target_id,
        url: current_url,
        mission_prompt,
        goal_summary: goal_summary.clone(),
    };
    let skin = crate::buddies::skin_for(&buddy_id);
    let display = sidekick_display_name(&buddy_id, skin.as_deref());
    let reply = format!(
        "Spawned Web-linked sidekick ({display}) on a dedicated Sidekix Chrome window for {goal_summary}."
    );
    Ok((reply, Some(payload)))
}

/// User-facing name for a spawned sidekick ("Tama", "Visi", ...) instead of the raw id ("buddy-1").
/// Falls back to the raw buddy id when the skin is missing or has no known display name.
pub(crate) fn sidekick_display_name(buddy_id: &str, skin: Option<&str>) -> String {
    let Some(skin) = skin.map(str::trim).filter(|s| !s.is_empty()) else {
        return buddy_id.to_string();
    };
    let (name, _) = crate::island::skin_default_meta(skin, None);
    let name = name.trim();
    // "Sidekix" is skin_default_meta's generic fallback for unknown skins.
    if name.is_empty() || name == "Sidekix" {
        buddy_id.to_string()
    } else {
        name.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spawn_reply_uses_sidekick_display_name_with_id_fallback() {
        assert_eq!(sidekick_display_name("buddy-1", Some("tama")), "Tama");
        assert_eq!(sidekick_display_name("buddy-2", Some("visi")), "Visi");
        assert_eq!(sidekick_display_name("buddy-1", None), "buddy-1");
        assert_eq!(sidekick_display_name("buddy-1", Some("  ")), "buddy-1");
        assert_eq!(sidekick_display_name("buddy-1", Some("unknown-skin")), "buddy-1");
    }

    #[test]
    fn cdp_steps_validation_blocks_ssrf_and_unsafe_schemes() {
        for bad_url in [
            "file:///etc/passwd",
            "chrome://settings",
            "javascript:alert(1)",
            "http://127.0.0.1:9222/",
            "http://localhost/admin",
            "http://192.168.1.1/",
        ] {
            let raw = json!({
                "startUrl": bad_url,
                "steps": [{ "op": "sleep_ms", "ms": 100 }]
            })
            .to_string();
            assert!(
                parse_and_validate_steps(&raw).is_err(),
                "expected blocked startUrl: {bad_url}"
            );
        }

        let bad_nav = json!({
            "startUrl": "https://lichess.org/storm",
            "steps": [{ "op": "navigate", "url": "http://169.254.169.254/latest/meta-data/" }]
        })
        .to_string();
        assert!(parse_and_validate_steps(&bad_nav).is_err());

        let too_long_sleep = json!({
            "startUrl": "https://lichess.org/storm",
            "steps": [{ "op": "sleep_ms", "ms": 9999 }]
        })
        .to_string();
        assert!(parse_and_validate_steps(&too_long_sleep).is_err());

        let ok_raw = json!({
            "newWindow": true,
            "startUrl": "https://music.youtube.com/search?q={query}",
            "steps": [
                { "op": "wait_for", "selector": "ytmusic-responsive-list-item-renderer", "timeout_ms": 6000 },
                { "op": "click", "selector": "ytmusic-responsive-list-item-renderer button", "optional": true }
            ]
        })
        .to_string();
        let parsed = parse_and_validate_steps(&ok_raw).unwrap();
        assert!(parsed.new_window);
        assert_eq!(parsed.steps.len(), 2);
    }

    #[test]
    fn query_substitution_encodes_urls_safely_and_rejects_missing_query() {
        let u = substitute_url_query(
            "https://music.youtube.com/search?q={query}",
            Some("Drake & 21 Savage"),
        )
        .unwrap();
        assert_eq!(u, "https://music.youtube.com/search?q=Drake+%26+21+Savage");
        assert!(substitute_url_query("https://music.youtube.com/search?q={query}", None).is_err());
    }

    #[test]
    fn cdp_handoff_parsing_and_locator_escaping() {
        let raw = json!({
            "url": "https://lichess.org/#ai",
            "newWindow": true,
            "setupSteps": [{ "op": "click", "text": "Play with the computer", "optional": true }],
            "missionPrompt": "Play chess vs Stockfish using web_look and web_click.",
            "goalSummary": "Auto-Play vs Bot (Stockfish)"
        })
        .to_string();
        let spec = parse_and_validate_handoff(&raw).unwrap();
        assert_eq!(spec.url, "https://lichess.org/#ai");
        assert_eq!(spec.setup_steps.len(), 1);

        let js = build_element_locator_js(
            Some(r#"button[data-id="go"]"#),
            Some("Start 'Storm'"),
            None,
            true,
        );
        assert!(js.contains("scrollIntoView"));
        assert!(!js.contains(r#"button[data-id="go"]"#)); // JSON-escaped inside JS string
    }
}
