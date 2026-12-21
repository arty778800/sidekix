//! Phase 1 additive subscription-auth transport: runs Grok Build (`grok`) as a
//! persistent warm background process over the Agent Client Protocol (ACP) stdio
//! JSON-RPC 2.0 interface, streaming tokens and tool/thinking updates into the
//! exact same `tools::Host` event pipeline that `responses.rs` uses.
//!
//! This sits strictly alongside the direct xAI API path (`responses.rs`). When
//! `provider_mode == "api_key"` (the default) or `subscription_cli_enabled == false`,
//! nothing in this module runs.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, LazyLock, Mutex as StdMutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::Mutex as TokioMutex;

use crate::chat::Outgoing;
use crate::settings::Settings;
use crate::tools::{ContextFile, Host};

const STARTUP_TIMEOUT: Duration = Duration::from_secs(20);
const TURN_IDLE_TIMEOUT: Duration = Duration::from_secs(180);
const STDERR_TAIL_LIMIT: usize = 4096;

/// Why a subscription CLI call failed before streaming any visible output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FallbackReason {
    BinaryMissing,
    AuthRequired,
    RateOrQuotaLimited,
    ProcessCrashed,
    StartupTimeout,
    TransportBroken,
}

impl FallbackReason {
    pub fn short_label(&self) -> &'static str {
        match self {
            Self::BinaryMissing => "Grok CLI not installed",
            Self::AuthRequired => "Grok CLI not signed in",
            Self::RateOrQuotaLimited => "SuperGrok usage limit reached",
            Self::ProcessCrashed => "Grok CLI process exited unexpectedly",
            Self::StartupTimeout => "Grok CLI timed out starting up",
            Self::TransportBroken => "Grok CLI connection dropped",
        }
    }
}

/// Structured error from the ACP CLI runner so `chat.rs` knows whether it is safe
/// to automatically fall back to the direct xAI API key path.
#[derive(Debug, Clone)]
pub struct CliError {
    pub message: String,
    pub fallback_reason: Option<FallbackReason>,
    pub streamed_any_text: bool,
}

impl CliError {
    pub fn eligible_for_fallback(&self) -> bool {
        !self.streamed_any_text && self.fallback_reason.is_some()
    }

    pub fn short_reason(&self) -> String {
        self.fallback_reason
            .as_ref()
            .map(|r| r.short_label().to_string())
            .unwrap_or_else(|| self.message.clone())
    }

    fn pre_output(reason: FallbackReason, message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            fallback_reason: Some(reason),
            streamed_any_text: false,
        }
    }

    fn non_fallback(message: impl Into<String>, streamed_any_text: bool) -> Self {
        Self {
            message: message.into(),
            fallback_reason: None,
            streamed_any_text,
        }
    }
}

/// Returned to Settings UI by `cli_auth_status`. Never includes any tokens or secrets.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliAuthStatus {
    pub provider: String,
    pub binary_found: bool,
    pub binary_path: Option<String>,
    pub signed_in: bool,
    pub account_email: Option<String>,
    pub warm_session_active: bool,
    pub warm_pid: Option<u32>,
    pub note: String,
}

/// Returned to Settings UI by `cli_start_login`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliLoginResult {
    pub started: bool,
    pub message: String,
    pub url: Option<String>,
}

#[derive(Debug, Clone)]
struct WarmMeta {
    pid: Option<u32>,
    account_email: Option<String>,
}

struct WarmSession {
    binary_path: PathBuf,
    cwd: PathBuf,
    child: Child,
    pid: Option<u32>,
    stdin: ChildStdin,
    stdout_lines: Lines<BufReader<ChildStdout>>,
    stderr_tail: Arc<StdMutex<String>>,
    session_id: String,
    next_rpc_id: u64,
    last_used: Instant,
    idle_timeout: Duration,
    turns_completed: u64,
}

impl WarmSession {
    fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    fn next_id(&mut self) -> u64 {
        let id = self.next_rpc_id;
        self.next_rpc_id = self.next_rpc_id.wrapping_add(1);
        id
    }

    async fn send_json(&mut self, value: &Value) -> Result<(), String> {
        let mut line = serde_json::to_string(value)
            .map_err(|err| format!("Failed to serialize ACP request: {err}"))?;
        line.push('\n');
        self.stdin
            .write_all(line.as_bytes())
            .await
            .map_err(|err| format!("Failed to write to Grok CLI stdin: {err}"))?;
        self.stdin
            .flush()
            .await
            .map_err(|err| format!("Failed to flush Grok CLI stdin: {err}"))
    }

    fn stderr_snippet(&self) -> String {
        self.stderr_tail
            .lock()
            .map(|buf| buf.trim().to_string())
            .unwrap_or_default()
    }

    async fn shutdown(&mut self) {
        let _ = self.child.start_kill();
        let _ = tokio::time::timeout(Duration::from_secs(2), self.child.wait()).await;
    }
}

/// Manages a single warm ACP CLI process and reaps it after `cli_idle_timeout_secs`.
pub struct WarmAcpManager {
    session: TokioMutex<Option<WarmSession>>,
    meta: StdMutex<Option<WarmMeta>>,
    reaper_gen: std::sync::atomic::AtomicU64,
}

impl WarmAcpManager {
    pub fn new() -> Self {
        Self {
            session: TokioMutex::new(None),
            meta: StdMutex::new(None),
            reaper_gen: std::sync::atomic::AtomicU64::new(0),
        }
    }

    fn set_meta(&self, meta: Option<WarmMeta>) {
        if let Ok(mut guard) = self.meta.lock() {
            *guard = meta;
        }
    }

    pub fn warm_meta(&self) -> (bool, Option<u32>, Option<String>) {
        if let Ok(guard) = self.meta.lock() {
            if let Some(m) = guard.as_ref() {
                return (true, m.pid, m.account_email.clone());
            }
        }
        (false, None, None)
    }

    pub async fn shutdown(&self) {
        self.reaper_gen
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let mut guard = self.session.lock().await;
        if let Some(mut s) = guard.take() {
            s.shutdown().await;
        }
        self.set_meta(None);
    }

    fn schedule_reaper(self: &Arc<Self>, timeout: Duration) {
        let generation = self
            .reaper_gen
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            + 1;
        let manager = Arc::clone(self);
        tokio::spawn(async move {
            tokio::time::sleep(timeout).await;
            if manager.reaper_gen.load(std::sync::atomic::Ordering::SeqCst) != generation {
                return;
            }
            let mut guard = manager.session.lock().await;
            if let Some(sess) = guard.as_mut() {
                if sess.last_used.elapsed() >= sess.idle_timeout {
                    sess.shutdown().await;
                    *guard = None;
                    manager.set_meta(None);
                }
            }
        });
    }

    /// Execute one chat turn over a warm (or freshly started) Grok Build ACP session.
    pub async fn ask(
        self: &Arc<Self>,
        host: &dyn Host,
        settings: &Settings,
        history: &[Outgoing],
        research: bool,
        context: &[ContextFile],
    ) -> Result<(), CliError> {
        let Some(binary_path) = detect_cli_binary(&settings.cli_binary_path) else {
            return Err(CliError::pre_output(
                FallbackReason::BinaryMissing,
                "Could not find the `grok` CLI binary. Install Grok Build or set its path in Settings.",
            ));
        };

        let cwd = host.workspace();
        let _ = std::fs::create_dir_all(&cwd);
        let idle_timeout = Duration::from_secs(settings.cli_idle_timeout_secs.clamp(30, 86_400));

        let mut guard = self.session.lock().await;

        let need_spawn = match guard.as_mut() {
            Some(sess) => {
                if sess.binary_path == binary_path && sess.cwd == cwd && sess.is_alive() {
                    false
                } else {
                    sess.shutdown().await;
                    *guard = None;
                    self.set_meta(None);
                    true
                }
            }
            None => true,
        };

        if need_spawn {
            host.status("Starting Grok CLI session…");
            let spawned = spawn_and_initialize(&binary_path, &cwd, idle_timeout, host).await?;
            self.set_meta(Some(WarmMeta {
                pid: spawned.pid,
                account_email: None,
            }));
            *guard = Some(spawned);
        }

        let sess = guard.as_mut().expect("warm session initialized");
        let is_first_turn = sess.turns_completed == 0;
        let prompt_text = build_prompt(settings, history, research, context, is_first_turn);

        let result = run_prompt_turn(sess, &prompt_text, host).await;
        match result {
            Ok(()) => {
                sess.turns_completed += 1;
                sess.last_used = Instant::now();
                drop(guard);
                self.schedule_reaper(idle_timeout);
                Ok(())
            }
            Err(err) => {
                let fatal = matches!(
                    err.fallback_reason,
                    Some(
                        FallbackReason::ProcessCrashed
                            | FallbackReason::TransportBroken
                            | FallbackReason::StartupTimeout
                    )
                ) || !sess.is_alive();
                if fatal {
                    sess.shutdown().await;
                    *guard = None;
                    self.set_meta(None);
                }
                Err(err)
            }
        }
    }
}

static WARM_MANAGER: LazyLock<Arc<WarmAcpManager>> =
    LazyLock::new(|| Arc::new(WarmAcpManager::new()));

pub fn global_manager() -> &'static Arc<WarmAcpManager> {
    &WARM_MANAGER
}

pub async fn shutdown_warm_session() {
    WARM_MANAGER.shutdown().await;
}

/// Synchronous best-effort shutdown hook for Tauri app exit.
pub fn shutdown_warm_session_sync() {
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        handle.spawn(async {
            WARM_MANAGER.shutdown().await;
        });
    } else if let Ok(rt) = tokio::runtime::Runtime::new() {
        rt.block_on(WARM_MANAGER.shutdown());
    }
}

async fn spawn_and_initialize(
    binary_path: &Path,
    cwd: &Path,
    idle_timeout: Duration,
    host: &dyn Host,
) -> Result<WarmSession, CliError> {
    let mut cmd = Command::new(binary_path);
    cmd.args([
        "--no-auto-update",
        "--permission-mode",
        "default",
        "agent",
        "stdio",
    ])
    .current_dir(cwd)
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .kill_on_drop(true)
    .env("GROK_OAUTH2_REFERRER", "sidekix")
    // Ensure Grok CLI authenticates with the user's SuperGrok subscription login,
    // never silently consuming an API key from the environment.
    .env_remove("XAI_API_KEY");

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = cmd.spawn().map_err(|err| {
        CliError::pre_output(
            FallbackReason::ProcessCrashed,
            format!("Could not start Grok CLI ({}): {err}", binary_path.display()),
        )
    })?;

    let pid = child.id();
    let stdin = child.stdin.take().ok_or_else(|| {
        CliError::pre_output(
            FallbackReason::TransportBroken,
            "Grok CLI stdin pipe was unavailable.",
        )
    })?;
    let stdout = child.stdout.take().ok_or_else(|| {
        CliError::pre_output(
            FallbackReason::TransportBroken,
            "Grok CLI stdout pipe was unavailable.",
        )
    })?;
    let stderr_tail = Arc::new(StdMutex::new(String::new()));
    if let Some(stderr) = child.stderr.take() {
        let tail = Arc::clone(&stderr_tail);
        tokio::spawn(async move {
            let mut reader = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                if let Ok(mut buf) = tail.lock() {
                    if !buf.is_empty() {
                        buf.push('\n');
                    }
                    buf.push_str(&line);
                    if buf.len() > STDERR_TAIL_LIMIT {
                        let drain_to = buf.len() - STDERR_TAIL_LIMIT;
                        let boundary = buf.ceil_char_boundary(drain_to);
                        buf.drain(..boundary);
                    }
                }
            }
        });
    }

    let mut sess = WarmSession {
        binary_path: binary_path.to_path_buf(),
        cwd: cwd.to_path_buf(),
        child,
        pid,
        stdin,
        stdout_lines: BufReader::new(stdout).lines(),
        stderr_tail,
        session_id: String::new(),
        next_rpc_id: 1,
        last_used: Instant::now(),
        idle_timeout,
        turns_completed: 0,
    };

    // 1. ACP initialize
    let init_id = sess.next_id();
    let init_req = json!({
        "jsonrpc": "2.0",
        "id": init_id,
        "method": "initialize",
        "params": {
            "protocolVersion": 1,
            "clientInfo": {
                "name": "sidekix",
                "version": env!("CARGO_PKG_VERSION"),
            },
            "clientCapabilities": {},
        }
    });
    if let Err(err) = sess.send_json(&init_req).await {
        sess.shutdown().await;
        return Err(CliError::pre_output(FallbackReason::TransportBroken, err));
    }
    let init_res = match read_until_response(&mut sess, init_id, STARTUP_TIMEOUT, None).await {
        Ok(val) => val,
        Err(err) => {
            sess.shutdown().await;
            return Err(err);
        }
    };

    // 2. Optional authenticate with cached_token if advertised by Grok Build
    let advertised_cached = init_res
        .get("authMethods")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .any(|m| m.get("id").and_then(Value::as_str) == Some("cached_token"))
        })
        .unwrap_or(false);
    if advertised_cached {
        let auth_id = sess.next_id();
        let auth_req = json!({
            "jsonrpc": "2.0",
            "id": auth_id,
            "method": "authenticate",
            "params": { "methodId": "cached_token" },
        });
        if sess.send_json(&auth_req).await.is_ok() {
            if let Err(err) = read_until_response(&mut sess, auth_id, STARTUP_TIMEOUT, None).await {
                if err.fallback_reason == Some(FallbackReason::AuthRequired) {
                    sess.shutdown().await;
                    return Err(err);
                }
            }
        }
    }

    // 3. ACP session/new
    let new_id = sess.next_id();
    let new_req = json!({
        "jsonrpc": "2.0",
        "id": new_id,
        "method": "session/new",
        "params": {
            "cwd": cwd.to_string_lossy(),
            "mcpServers": [],
        }
    });
    if let Err(err) = sess.send_json(&new_req).await {
        sess.shutdown().await;
        return Err(CliError::pre_output(FallbackReason::TransportBroken, err));
    }
    let new_res = match read_until_response(&mut sess, new_id, STARTUP_TIMEOUT, None).await {
        Ok(val) => val,
        Err(err) => {
            sess.shutdown().await;
            return Err(err);
        }
    };

    let session_id = new_res
        .get("sessionId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .ok_or_else(|| {
            CliError::pre_output(
                FallbackReason::TransportBroken,
                "Grok CLI did not return a sessionId from session/new.",
            )
        })?;

    sess.session_id = session_id;
    host.log(&format!(
        "acp_cli: warm session ready (pid={:?}, session={})",
        sess.pid, sess.session_id
    ));
    Ok(sess)
}

async fn run_prompt_turn(
    sess: &mut WarmSession,
    prompt_text: &str,
    host: &dyn Host,
) -> Result<(), CliError> {
    let prompt_id = sess.next_id();
    let req = json!({
        "jsonrpc": "2.0",
        "id": prompt_id,
        "method": "session/prompt",
        "params": {
            "sessionId": sess.session_id,
            "prompt": [
                { "type": "text", "text": prompt_text }
            ]
        }
    });

    host.progress(json!({
        "round": 0,
        "phase": "thinking",
        "elapsedMs": 0,
        "idleMs": 0,
    }));

    if let Err(err) = sess.send_json(&req).await {
        return Err(CliError::pre_output(FallbackReason::TransportBroken, err));
    }

    let _ = read_until_response(sess, prompt_id, TURN_IDLE_TIMEOUT, Some(host)).await?;
    Ok(())
}

async fn read_until_response(
    sess: &mut WarmSession,
    target_id: u64,
    idle_limit: Duration,
    host: Option<&dyn Host>,
) -> Result<Value, CliError> {
    let mut streamed_any_text = false;
    let started = Instant::now();

    loop {
        let next_line = tokio::time::timeout(idle_limit, sess.stdout_lines.next_line()).await;
        let line = match next_line {
            Ok(Ok(Some(line))) => line,
            Ok(Ok(None)) => {
                let stderr = sess.stderr_snippet();
                let reason = classify_failure_text(&stderr, FallbackReason::ProcessCrashed);
                let msg = if stderr.is_empty() {
                    "Grok CLI exited before completing the reply.".to_string()
                } else {
                    format!("Grok CLI exited unexpectedly: {}", truncate_chars(&stderr, 220))
                };
                return Err(if streamed_any_text {
                    CliError::non_fallback(msg, true)
                } else {
                    CliError::pre_output(reason, msg)
                });
            }
            Ok(Err(err)) => {
                let msg = format!("Error reading from Grok CLI: {err}");
                return Err(if streamed_any_text {
                    CliError::non_fallback(msg, true)
                } else {
                    CliError::pre_output(FallbackReason::TransportBroken, msg)
                });
            }
            Err(_) => {
                let msg = "Grok CLI timed out before replying.".to_string();
                return Err(if streamed_any_text {
                    CliError::non_fallback(msg, true)
                } else {
                    CliError::pre_output(FallbackReason::StartupTimeout, msg)
                });
            }
        };

        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(msg) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };

        if msg.get("id").and_then(Value::as_u64) == Some(target_id)
            && msg.get("method").is_none()
        {
            if let Some(err_obj) = msg.get("error") {
                let code = err_obj.get("code").and_then(Value::as_i64).unwrap_or(0);
                let err_msg = err_obj
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("Grok CLI returned an error")
                    .to_string();
                let data_text = err_obj
                    .get("data")
                    .map(|v| v.to_string())
                    .unwrap_or_default();
                let combined = format!("{err_msg} {data_text}");
                if streamed_any_text {
                    return Err(CliError::non_fallback(err_msg, true));
                }
                let reason = classify_rpc_error(code, &combined);
                return Err(CliError::pre_output(reason, err_msg));
            }
            return Ok(msg.get("result").cloned().unwrap_or(Value::Null));
        }

        if let Some(method) = msg.get("method").and_then(Value::as_str) {
            if msg.get("id").is_some() {
                let reply = build_server_request_reply(&msg, method);
                let _ = sess.send_json(&reply).await;
                continue;
            }

            if method == "session/update" {
                if let Some(host) = host {
                    handle_session_update(
                        msg.get("params"),
                        host,
                        started,
                        &mut streamed_any_text,
                    )?;
                }
            }
        }
    }
}

fn build_server_request_reply(req: &Value, method: &str) -> Value {
    let id = req.get("id").cloned().unwrap_or(Value::Null);
    if method == "session/request_permission" {
        if let Some(option_id) = req
            .pointer("/params/options")
            .and_then(Value::as_array)
            .and_then(|opts| {
                opts.iter()
                    .find(|o| {
                        let kind = o.get("kind").and_then(Value::as_str).unwrap_or("");
                        kind == "allow_once" || kind == "allow_always"
                    })
                    .or_else(|| opts.first())
            })
            .and_then(|o| o.get("optionId").and_then(Value::as_str))
        {
            return json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "outcome": {
                        "outcome": "selected",
                        "optionId": option_id,
                    }
                }
            });
        }
        return json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "outcome": { "outcome": "cancelled" }
            }
        });
    }
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": {}
    })
}

fn handle_session_update(
    params: Option<&Value>,
    host: &dyn Host,
    started: Instant,
    streamed_any_text: &mut bool,
) -> Result<(), CliError> {
    let Some(params) = params else {
        return Ok(());
    };
    let update = params.get("update").unwrap_or(params);
    let kind = update
        .get("sessionUpdate")
        .and_then(Value::as_str)
        .unwrap_or("");

    match kind {
        "agent_message_chunk" => {
            if let Some(text) = extract_chunk_text(update) {
                if !text.is_empty() {
                    *streamed_any_text = true;
                    host.text(&text)
                        .map_err(|err| CliError::non_fallback(err, true))?;
                }
            }
        }
        "agent_thought_chunk" => {
            host.status("Thinking…");
            host.progress(json!({
                "round": 0,
                "phase": "thinking",
                "elapsedMs": started.elapsed().as_millis() as u64,
                "idleMs": 0,
            }));
        }
        "tool_call" | "tool_call_update" => {
            let label = update
                .get("title")
                .and_then(Value::as_str)
                .or_else(|| update.get("name").and_then(Value::as_str))
                .or_else(|| update.get("kind").and_then(Value::as_str))
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Using tool");
            host.step(label);
        }
        _ => {}
    }
    Ok(())
}

fn extract_chunk_text(update: &Value) -> Option<String> {
    if let Some(text) = update.pointer("/content/text").and_then(Value::as_str) {
        return Some(text.to_string());
    }
    if let Some(arr) = update.get("content").and_then(Value::as_array) {
        let joined: String = arr
            .iter()
            .filter_map(|item| item.get("text").and_then(Value::as_str))
            .collect();
        if !joined.is_empty() {
            return Some(joined);
        }
    }
    if let Some(text) = update.get("text").and_then(Value::as_str) {
        return Some(text.to_string());
    }
    if let Some(text) = update.get("delta").and_then(Value::as_str) {
        return Some(text.to_string());
    }
    None
}

fn classify_rpc_error(_code: i64, text: &str) -> FallbackReason {
    classify_failure_text(text, FallbackReason::ProcessCrashed)
}

pub fn classify_failure_text(text: &str, default_reason: FallbackReason) -> FallbackReason {
    let lower = text.to_ascii_lowercase();
    if lower.contains("rate limit")
        || lower.contains("usage limit")
        || lower.contains("weekly limit")
        || lower.contains("quota")
        || lower.contains("429")
        || lower.contains("too many requests")
        || lower.contains("exhausted")
        || lower.contains("limit reached")
        || lower.contains("limit exceeded")
    {
        return FallbackReason::RateOrQuotaLimited;
    }
    if lower.contains("unauthenticated")
        || lower.contains("not signed in")
        || lower.contains("not logged in")
        || lower.contains("grok login")
        || lower.contains("auth required")
        || lower.contains("authentication")
        || lower.contains("unauthorized")
        || lower.contains("401")
        || lower.contains("token expired")
        || lower.contains("login required")
    {
        return FallbackReason::AuthRequired;
    }
    if lower.contains("timed out") || lower.contains("timeout") {
        return FallbackReason::StartupTimeout;
    }
    if lower.contains("no such file") || lower.contains("not found") {
        return FallbackReason::BinaryMissing;
    }
    default_reason
}

fn build_prompt(
    settings: &Settings,
    history: &[Outgoing],
    research: bool,
    context: &[ContextFile],
    include_preamble: bool,
) -> String {
    let mut out = String::new();
    if include_preamble {
        out.push_str(
            "You are Grok inside Sidekix, a concise desktop companion. \
             Keep replies clear, direct, and helpful unless the user asks for detail.",
        );
        let name = settings.user_name.trim();
        if !name.is_empty() {
            out.push_str("\nThe user's name is ");
            out.push_str(name);
            out.push('.');
        }
        let about = settings.about_me.trim();
        if !about.is_empty() {
            out.push_str("\nAbout the user:\n");
            out.push_str(about);
        }
        if research {
            out.push_str("\nProvide a well-researched, sourced answer when appropriate.");
        }
        out.push_str("\n\n");
    }

    if !context.is_empty() {
        out.push_str("Attached context files:\n");
        for f in context {
            out.push_str(&format!("- {} ({})\n", f.name, f.path));
        }
        out.push('\n');
    }

    if include_preamble && history.len() > 1 {
        out.push_str("Recent conversation:\n");
        for turn in &history[..history.len() - 1] {
            let speaker = if turn.role == "user" { "User" } else { "Assistant" };
            out.push_str(&format!("{speaker}: {}\n", turn.text));
        }
        out.push('\n');
    }

    if let Some(last) = history.last() {
        if include_preamble && history.len() > 1 {
            out.push_str("User: ");
        }
        out.push_str(&last.text);
    }
    out
}

fn truncate_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_string()
    } else {
        let mut s: String = text.chars().take(max).collect();
        s.push('…');
        s
    }
}

/// Locate the `grok` CLI binary from an explicit override, `PATH`, or common install paths.
pub fn detect_cli_binary(override_path: &str) -> Option<PathBuf> {
    let trimmed = override_path.trim();
    if !trimmed.is_empty() {
        let candidate = expand_tilde(trimmed);
        if candidate.is_file() {
            return Some(candidate);
        }
        if !trimmed.contains(std::path::MAIN_SEPARATOR) && !trimmed.contains('/') {
            if let Some(found) = find_on_path(trimmed) {
                return Some(found);
            }
        }
        return None;
    }

    #[cfg(windows)]
    let names = ["grok.exe", "grok.cmd", "grok"];
    #[cfg(not(windows))]
    let names = ["grok"];

    for name in names {
        if let Some(found) = find_on_path(name) {
            return Some(found);
        }
    }

    for candidate in standard_cli_locations() {
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn expand_tilde(raw: &str) -> PathBuf {
    if let Some(rest) = raw.strip_prefix("~/") {
        if let Some(home) = user_home_dir() {
            return home.join(rest);
        }
    }
    PathBuf::from(raw)
}

fn find_on_path(binary_name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let full = dir.join(binary_name);
        if full.is_file() {
            return Some(full);
        }
    }
    None
}

fn user_home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

fn grok_home_dir() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("GROK_HOME") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    user_home_dir().map(|h| h.join(".grok"))
}

fn grok_sign_in_file() -> Option<PathBuf> {
    grok_home_dir().map(|d| d.join("auth.json"))
}

fn standard_cli_locations() -> Vec<PathBuf> {
    let mut out = Vec::new();
    #[cfg(not(windows))]
    {
        if let Some(home) = user_home_dir() {
            out.push(home.join(".local/bin/grok"));
            out.push(home.join(".grok/bin/grok"));
            out.push(home.join(".npm-global/bin/grok"));
            out.push(home.join(".volta/bin/grok"));
            out.push(home.join(".bun/bin/grok"));
            out.push(home.join("bin/grok"));
        }
        out.push(PathBuf::from("/opt/homebrew/bin/grok"));
        out.push(PathBuf::from("/usr/local/bin/grok"));
    }
    #[cfg(windows)]
    {
        if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
            out.push(PathBuf::from(&local_app).join("Programs\\grok\\grok.exe"));
            out.push(PathBuf::from(&local_app).join("grok\\grok.exe"));
        }
        if let Ok(app_data) = std::env::var("APPDATA") {
            out.push(PathBuf::from(app_data).join("npm\\grok.cmd"));
        }
        if let Some(home) = user_home_dir() {
            out.push(home.join(".local\\bin\\grok.exe"));
            out.push(home.join(".grok\\bin\\grok.exe"));
        }
    }
    out
}

/// Read non-sensitive sign-in presence from `~/.grok/auth.json` without leaking tokens.
fn check_sign_in_state() -> (bool, Option<String>) {
    let Some(auth_path) = grok_sign_in_file() else {
        return (false, None);
    };
    if !auth_path.is_file() {
        return (false, None);
    }
    let Ok(raw) = std::fs::read_to_string(&auth_path) else {
        return (true, None);
    };
    let Ok(val) = serde_json::from_str::<Value>(&raw) else {
        return (!raw.trim().is_empty(), None);
    };
    let email = val
        .get("email")
        .or_else(|| val.pointer("/account/email"))
        .or_else(|| val.pointer("/user/email"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 160)
        .map(str::to_string);
    let has_content = val.as_object().map(|obj| !obj.is_empty()).unwrap_or(false);
    (has_content, email)
}

#[tauri::command]
pub async fn cli_auth_status(
    app: tauri::AppHandle,
    binary_path: Option<String>,
) -> Result<CliAuthStatus, String> {
    let override_path = match binary_path {
        Some(p) => p,
        None => crate::settings::load(&app)
            .map(|s| s.normalized().cli_binary_path)
            .unwrap_or_default(),
    };
    let found = detect_cli_binary(&override_path);
    let (signed_in, file_email) = check_sign_in_state();
    let (warm_active, warm_pid, warm_email) = WARM_MANAGER.warm_meta();
    let account_email = warm_email.or(file_email);

    let note = match (&found, signed_in) {
        (None, _) => {
            "Grok CLI (`grok`) was not found. Install Grok Build or enter its binary path below.".into()
        }
        (Some(_), false) => {
            "Grok CLI found, but no active SuperGrok login was detected. Click \"Sign in with Grok\" to run `grok login`.".into()
        }
        (Some(_), true) => {
            if warm_active {
                "Signed in with SuperGrok. Warm Grok CLI session is active for fast follow-ups.".into()
            } else {
                "Signed in with SuperGrok. A warm Grok CLI session will start on your next message.".into()
            }
        }
    };

    Ok(CliAuthStatus {
        provider: "grok".into(),
        binary_found: found.is_some(),
        binary_path: found.map(|p| p.to_string_lossy().to_string()),
        signed_in,
        account_email,
        warm_session_active: warm_active,
        warm_pid,
        note,
    })
}

#[tauri::command]
pub async fn cli_start_login(
    app: tauri::AppHandle,
    binary_path: Option<String>,
) -> Result<CliLoginResult, String> {
    let override_path = match binary_path {
        Some(p) => p,
        None => crate::settings::load(&app)
            .map(|s| s.normalized().cli_binary_path)
            .unwrap_or_default(),
    };
    let Some(bin) = detect_cli_binary(&override_path) else {
        return Err(
            "Could not find `grok` CLI. Install Grok Build first or set the CLI binary path in Settings.".into(),
        );
    };

    let mut cmd = Command::new(&bin);
    cmd.args(["--no-auto-update", "login"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("GROK_OAUTH2_REFERRER", "sidekix")
        .env_remove("XAI_API_KEY");

    let mut child = cmd
        .spawn()
        .map_err(|err| format!("Failed to launch `grok login`: {err}"))?;

    let mut url: Option<String> = None;
    if let Some(stdout) = child.stdout.take() {
        let mut lines = BufReader::new(stdout).lines();
        let deadline = Instant::now() + Duration::from_millis(1500);
        while Instant::now() < deadline {
            let remaining = deadline.saturating_duration_since(Instant::now());
            match tokio::time::timeout(remaining, lines.next_line()).await {
                Ok(Ok(Some(line))) => {
                    if let Some(found_url) = extract_https_url(&line) {
                        url = Some(found_url);
                        break;
                    }
                }
                _ => break,
            }
        }
        tokio::spawn(async move {
            while let Ok(Some(_)) = lines.next_line().await {}
            let _ = child.wait().await;
        });
    } else {
        tokio::spawn(async move {
            let _ = child.wait().await;
        });
    }

    Ok(CliLoginResult {
        started: true,
        message: if url.is_some() {
            "Grok login started. Finish signing in with your browser, then click Refresh status.".into()
        } else {
            "Launched `grok login`. Complete sign-in in your browser, then click Refresh status.".into()
        },
        url,
    })
}

#[tauri::command]
pub async fn cli_restart_warm_session() -> Result<(), String> {
    shutdown_warm_session().await;
    Ok(())
}

fn extract_https_url(line: &str) -> Option<String> {
    for token in line.split_whitespace() {
        let cleaned = token.trim_matches(|c: char| {
            matches!(c, '(' | ')' | '<' | '>' | '"' | '\'' | ',' | '.')
        });
        if cleaned.starts_with("https://") || cleaned.starts_with("http://") {
            return Some(cleaned.to_string());
        }
    }
    None
}

/// Testable routing helper shared with `chat.rs`: runs the subscription CLI turn and,
/// when eligible and configured, transparently falls back to the API key path.
pub async fn execute_with_fallback<FApi, FutApi, FNotice>(
    manager: &Arc<WarmAcpManager>,
    host: &dyn Host,
    settings: &Settings,
    history: Vec<Outgoing>,
    research: bool,
    context: Vec<ContextFile>,
    mut on_fallback: FNotice,
    api_fallback: FApi,
) -> Result<(), String>
where
    FApi: FnOnce(Vec<Outgoing>, Vec<ContextFile>) -> FutApi,
    FutApi: std::future::Future<Output = Result<(), String>>,
    FNotice: FnMut(&str),
{
    match manager.ask(host, settings, &history, research, &context).await {
        Ok(()) => Ok(()),
        Err(cli_err) => {
            if cli_err.eligible_for_fallback() {
                let reason = cli_err.short_reason();
                if settings.cli_fallback_to_api && !settings.api_key.is_empty() {
                    if let Some(model_err) = settings.model_error() {
                        return Err(model_err);
                    }
                    host.log(&format!(
                        "acp_cli: falling back to xAI API key ({reason}): {}",
                        cli_err.message
                    ));
                    on_fallback(&reason);
                    return api_fallback(history, context).await;
                }
                if settings.api_key.is_empty() {
                    return Err(format!(
                        "Grok CLI session unavailable ({reason}) — run `grok login` or add an xAI API key in Settings for automatic fallback."
                    ));
                }
            }
            Err(cli_err.message)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::{Ask, Decision, OutputDoc, Pending};
    use std::sync::atomic::{AtomicBool, Ordering};

    struct RecordingHost {
        workspace: PathBuf,
        texts: StdMutex<Vec<String>>,
        statuses: StdMutex<Vec<String>>,
        steps: StdMutex<Vec<String>>,
        logs: StdMutex<Vec<String>>,
        progress_count: std::sync::atomic::AtomicUsize,
    }

    impl RecordingHost {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "sidekix-acp-test-{}-{}-{}",
                name,
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            let _ = std::fs::create_dir_all(&dir);
            Self {
                workspace: dir,
                texts: StdMutex::new(Vec::new()),
                statuses: StdMutex::new(Vec::new()),
                steps: StdMutex::new(Vec::new()),
                logs: StdMutex::new(Vec::new()),
                progress_count: std::sync::atomic::AtomicUsize::new(0),
            }
        }

        fn joined_text(&self) -> String {
            self.texts.lock().unwrap().join("")
        }
    }

    impl Drop for RecordingHost {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.workspace);
        }
    }

    impl Host for RecordingHost {
        fn text(&self, text: &str) -> Result<(), String> {
            self.texts.lock().unwrap().push(text.to_string());
            Ok(())
        }
        fn status(&self, text: &str) {
            self.statuses.lock().unwrap().push(text.to_string());
        }
        fn step(&self, label: &str) {
            self.steps.lock().unwrap().push(label.to_string());
        }
        fn sources(&self, _sources: Value) {}
        fn output(&self, _doc: OutputDoc) {}
        fn ask(&self, _ask: Ask) -> Pending<'_> {
            Box::pin(async { Decision::Deny })
        }
        fn config_dir(&self) -> PathBuf {
            self.workspace.clone()
        }
        fn workspace(&self) -> PathBuf {
            self.workspace.clone()
        }
        fn log(&self, text: &str) {
            self.logs.lock().unwrap().push(text.to_string());
        }
        fn progress(&self, _progress: Value) {
            self.progress_count.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[cfg(unix)]
    fn write_mock_acp_script(dir: &Path, name: &str, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let script_path = dir.join(name);
        std::fs::write(&script_path, body).unwrap();
        let mut perms = std::fs::metadata(&script_path).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&script_path, perms).unwrap();
        script_path
    }

    fn one_user_turn(text: &str) -> Vec<Outgoing> {
        vec![Outgoing {
            role: "user".into(),
            text: text.into(),
            image: None,
        }]
    }

    #[tokio::test]
    async fn binary_missing_classifies_for_fallback_and_routes_to_api() {
        let host = RecordingHost::new("missing-bin");
        let manager = Arc::new(WarmAcpManager::new());
        let settings = Settings {
            api_key: "xai-test-key".into(),
            provider_mode: crate::settings::PROVIDER_SUBSCRIPTION_CLI.into(),
            subscription_cli_enabled: true,
            cli_binary_path: "/nonexistent/path/to/grok-cli".into(),
            cli_fallback_to_api: true,
            ..Settings::default()
        }
        .normalized();

        let fallback_called = Arc::new(AtomicBool::new(false));
        let fallback_reason = Arc::new(StdMutex::new(String::new()));
        let fb_called = Arc::clone(&fallback_called);
        let fb_reason = Arc::clone(&fallback_reason);

        let res = execute_with_fallback(
            &manager,
            &host,
            &settings,
            one_user_turn("Hello"),
            false,
            vec![],
            |reason| {
                *fb_reason.lock().unwrap() = reason.to_string();
            },
            |_hist, _ctx| async move {
                fb_called.store(true, Ordering::SeqCst);
                Ok(())
            },
        )
        .await;

        assert!(res.is_ok());
        assert!(fallback_called.load(Ordering::SeqCst));
        assert_eq!(
            fallback_reason.lock().unwrap().as_str(),
            FallbackReason::BinaryMissing.short_label()
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn warm_session_reuses_process_and_streams_chunks_in_order() {
        let host = RecordingHost::new("warm-reuse");
        let init_count_file = host.workspace.join("init_count.txt");
        let script = format!(
            r#"#!/usr/bin/env python3
import json, os, sys

init_file = {init_file:?}
turn = 0
for raw in sys.stdin:
    raw = raw.strip()
    if not raw:
        continue
    msg = json.loads(raw)
    method = msg.get("method")
    rpc_id = msg.get("id")
    if method == "initialize":
        count = 0
        if os.path.exists(init_file):
            count = int(open(init_file).read().strip() or "0")
        with open(init_file, "w") as f:
            f.write(str(count + 1))
        print(json.dumps({{"jsonrpc":"2.0","id":rpc_id,"result":{{"protocolVersion":1,"authMethods":[{{"id":"cached_token"}}]}}}}), flush=True)
    elif method == "authenticate":
        print(json.dumps({{"jsonrpc":"2.0","id":rpc_id,"result":{{}}}}), flush=True)
    elif method == "session/new":
        print(json.dumps({{"jsonrpc":"2.0","id":rpc_id,"result":{{"sessionId":"sess-warm-1"}}}}), flush=True)
    elif method == "session/prompt":
        turn += 1
        print(json.dumps({{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"sess-warm-1","update":{{"sessionUpdate":"agent_thought_chunk","content":{{"type":"text","text":"pondering"}}}}}}}}), flush=True)
        print(json.dumps({{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"sess-warm-1","update":{{"sessionUpdate":"tool_call","title":"Reading workspace"}}}}}}), flush=True)
        for piece in [f"Turn {{turn}} ", "from ", f"pid={{os.getpid()}}|"]:
            print(json.dumps({{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"sess-warm-1","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":piece}}}}}}}}), flush=True)
        print(json.dumps({{"jsonrpc":"2.0","id":rpc_id,"result":{{"stopReason":"end_turn"}}}}), flush=True)
"#,
            init_file = init_count_file.to_string_lossy()
        );
        let bin = write_mock_acp_script(&host.workspace, "mock-grok-warm", &script);
        let manager = Arc::new(WarmAcpManager::new());
        let settings = Settings {
            provider_mode: crate::settings::PROVIDER_SUBSCRIPTION_CLI.into(),
            subscription_cli_enabled: true,
            cli_binary_path: bin.to_string_lossy().to_string(),
            cli_idle_timeout_secs: 300,
            ..Settings::default()
        }
        .normalized();

        manager
            .ask(&host, &settings, &one_user_turn("first"), false, &[])
            .await
            .expect("turn 1 ok");
        let (active1, pid1, _) = manager.warm_meta();
        assert!(active1);
        assert!(pid1.is_some());

        manager
            .ask(&host, &settings, &one_user_turn("second"), false, &[])
            .await
            .expect("turn 2 ok");
        let (active2, pid2, _) = manager.warm_meta();
        assert!(active2);
        assert_eq!(pid1, pid2, "second turn must reuse the same warm PID");

        let init_count: u32 = std::fs::read_to_string(&init_count_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert_eq!(init_count, 1, "initialize should only be called once across warm turns");

        let expected = format!(
            "Turn 1 from pid={p}|Turn 2 from pid={p}|",
            p = pid1.unwrap()
        );
        assert_eq!(host.joined_text(), expected);
        assert!(host.statuses.lock().unwrap().iter().any(|s| s == "Thinking…"));
        assert!(host.steps.lock().unwrap().iter().any(|s| s == "Reading workspace"));
        assert!(host.progress_count.load(Ordering::SeqCst) >= 2);

        manager.shutdown().await;
        assert!(!manager.warm_meta().0);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn crash_before_output_triggers_fallback_to_api() {
        let host = RecordingHost::new("crash-fallback");
        let script = r#"#!/usr/bin/env python3
import sys
sys.stderr.write("fatal: unexpected crash\n")
sys.stderr.flush()
sys.exit(1)
"#;
        let bin = write_mock_acp_script(&host.workspace, "mock-grok-crash", script);
        let manager = Arc::new(WarmAcpManager::new());
        let settings = Settings {
            api_key: "xai-fallback-key".into(),
            provider_mode: crate::settings::PROVIDER_SUBSCRIPTION_CLI.into(),
            subscription_cli_enabled: true,
            cli_binary_path: bin.to_string_lossy().to_string(),
            cli_fallback_to_api: true,
            ..Settings::default()
        }
        .normalized();

        let fell_back = Arc::new(AtomicBool::new(false));
        let fb_clone = Arc::clone(&fell_back);
        let reason_seen = Arc::new(StdMutex::new(String::new()));
        let r_clone = Arc::clone(&reason_seen);

        let res = execute_with_fallback(
            &manager,
            &host,
            &settings,
            one_user_turn("Hello"),
            false,
            vec![],
            |reason| {
                *r_clone.lock().unwrap() = reason.to_string();
            },
            |_hist, _ctx| async move {
                fb_clone.store(true, Ordering::SeqCst);
                Ok(())
            },
        )
        .await;

        assert!(res.is_ok());
        assert!(fell_back.load(Ordering::SeqCst));
        assert_eq!(
            reason_seen.lock().unwrap().as_str(),
            FallbackReason::ProcessCrashed.short_label()
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn rate_limit_error_before_output_triggers_fallback() {
        let host = RecordingHost::new("rate-limit");
        let script = r#"#!/usr/bin/env python3
import json, sys
for raw in sys.stdin:
    raw = raw.strip()
    if not raw: continue
    msg = json.loads(raw)
    method = msg.get("method")
    rpc_id = msg.get("id")
    if method == "initialize":
        print(json.dumps({"jsonrpc":"2.0","id":rpc_id,"result":{"protocolVersion":1}}), flush=True)
    elif method == "session/new":
        print(json.dumps({"jsonrpc":"2.0","id":rpc_id,"result":{"sessionId":"sess-rl"}}), flush=True)
    elif method == "session/prompt":
        print(json.dumps({"jsonrpc":"2.0","id":rpc_id,"error":{"code":-32000,"message":"SuperGrok weekly usage limit exceeded"}}), flush=True)
"#;
        let bin = write_mock_acp_script(&host.workspace, "mock-grok-rl", script);
        let manager = Arc::new(WarmAcpManager::new());
        let settings = Settings {
            api_key: "xai-fallback-key".into(),
            provider_mode: crate::settings::PROVIDER_SUBSCRIPTION_CLI.into(),
            subscription_cli_enabled: true,
            cli_binary_path: bin.to_string_lossy().to_string(),
            cli_fallback_to_api: true,
            ..Settings::default()
        }
        .normalized();

        let err = manager
            .ask(&host, &settings, &one_user_turn("hi"), false, &[])
            .await
            .expect_err("should fail with rate limit");
        assert!(err.eligible_for_fallback());
        assert_eq!(err.fallback_reason, Some(FallbackReason::RateOrQuotaLimited));
        manager.shutdown().await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn mid_stream_crash_does_not_trigger_fallback() {
        let host = RecordingHost::new("mid-stream-crash");
        let script = r#"#!/usr/bin/env python3
import json, sys
for raw in sys.stdin:
    raw = raw.strip()
    if not raw: continue
    msg = json.loads(raw)
    method = msg.get("method")
    rpc_id = msg.get("id")
    if method == "initialize":
        print(json.dumps({"jsonrpc":"2.0","id":rpc_id,"result":{"protocolVersion":1}}), flush=True)
    elif method == "session/new":
        print(json.dumps({"jsonrpc":"2.0","id":rpc_id,"result":{"sessionId":"sess-mid"}}), flush=True)
    elif method == "session/prompt":
        print(json.dumps({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"sess-mid","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Partial answer..."}}}}), flush=True)
        sys.exit(1)
"#;
        let bin = write_mock_acp_script(&host.workspace, "mock-grok-mid", script);
        let manager = Arc::new(WarmAcpManager::new());
        let settings = Settings {
            api_key: "xai-fallback-key".into(),
            provider_mode: crate::settings::PROVIDER_SUBSCRIPTION_CLI.into(),
            subscription_cli_enabled: true,
            cli_binary_path: bin.to_string_lossy().to_string(),
            cli_fallback_to_api: true,
            ..Settings::default()
        }
        .normalized();

        let err = manager
            .ask(&host, &settings, &one_user_turn("hi"), false, &[])
            .await
            .expect_err("should fail mid-stream");
        assert!(err.streamed_any_text);
        assert!(!err.eligible_for_fallback(), "never double-stream after partial output");
        assert_eq!(host.joined_text(), "Partial answer...");
        manager.shutdown().await;
    }
}
