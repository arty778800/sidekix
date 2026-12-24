//! Phase 1 + Phase 2 additive subscription-auth transport: runs subscription CLIs (`grok`) as a
//! persistent warm background process over the Agent Client Protocol (ACP) stdio
//! JSON-RPC 2.0 interface, streaming tokens and tool/thinking updates into the
//! exact same `tools::Host` event pipeline that `responses.rs` uses.
//!
//! This sits strictly alongside the direct xAI API path (`responses.rs`). When
//! `provider_mode == "api_key"` (the default) or `subscription_cli_enabled == false`,
//! nothing in this module runs.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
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
            Self::BinaryMissing => "Subscription CLI not installed",
            Self::AuthRequired => "Subscription CLI not signed in",
            Self::RateOrQuotaLimited => "Subscription usage limit reached",
            Self::ProcessCrashed => "Subscription CLI process exited unexpectedly",
            Self::StartupTimeout => "Subscription CLI timed out starting up",
            Self::TransportBroken => "Subscription CLI connection dropped",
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
    /// Phase 2: human label, e.g. "Claude Code".
    pub label: String,
    /// Phase 2: whether this flavor supports a Sidekix-triggered sign-in.
    pub supports_login: bool,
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
    flavor: ProviderFlavor,
    protocol: WireProtocol,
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
    generation: u64,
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
            .map_err(|err| format!("Failed to write to {} stdin: {err}", self.flavor.label()))?;
        self.stdin
            .flush()
            .await
            .map_err(|err| format!("Failed to flush {} stdin: {err}", self.flavor.label()))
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

/// Phase 2: per-provider warm session pool. Each `(flavor, resolved binary, args)`
/// key keeps its own warm process, so switching providers — or two Desktop Crew
/// companions on different providers — never kills each other's sessions.
/// (flavor, binary, launch args, Grok reasoning-effort profile, optional Web-linked owner for sidekix_web MCP).
type PoolKey = (ProviderFlavor, PathBuf, Vec<String>, String, Option<String>);

struct PoolEntry {
    session: Arc<TokioMutex<WarmSession>>,
    meta: WarmMeta,
}

/// Manages the warm CLI processes and reaps idle ones after `cli_idle_timeout_secs`.
pub struct WarmAcpManager {
    pool: TokioMutex<HashMap<PoolKey, PoolEntry>>,
    meta: StdMutex<HashMap<PoolKey, WarmMeta>>,
    generation: std::sync::atomic::AtomicU64,
}

impl WarmAcpManager {
    pub fn new() -> Self {
        Self {
            pool: TokioMutex::new(HashMap::new()),
            meta: StdMutex::new(HashMap::new()),
            generation: std::sync::atomic::AtomicU64::new(1),
        }
    }

    /// Phase A4: bump the warm-session generation so stale CLI sessions are cleanly recycled
    /// on the next turn after provider/auth/settings changes.
    pub fn bump_generation(&self) -> u64 {
        self.generation
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            + 1
    }

    pub fn current_generation(&self) -> u64 {
        self.generation.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn sync_meta(&self, pool: &HashMap<PoolKey, PoolEntry>) {
        if let Ok(mut guard) = self.meta.lock() {
            *guard = pool.iter().map(|(k, e)| (k.clone(), e.meta.clone())).collect();
        }
    }

    /// Phase 1 compatible: warm state of any live session (prefers Grok).
    pub fn warm_meta(&self) -> (bool, Option<u32>, Option<String>) {
        if let Ok(guard) = self.meta.lock() {
            let pick = guard
                .iter()
                .find(|(k, _)| k.0 == ProviderFlavor::Grok)
                .or_else(|| guard.iter().next());
            if let Some((_, m)) = pick {
                return (true, m.pid, m.account_email.clone());
            }
        }
        (false, None, None)
    }

    /// Warm PID for one flavor, if its session is alive.
    pub fn warm_pid_for(&self, flavor: ProviderFlavor) -> Option<u32> {
        let guard = self.meta.lock().ok()?;
        guard.iter().find(|(k, _)| k.0 == flavor).and_then(|(_, m)| m.pid)
    }

    /// Live warm sessions: (flavor, pid).
    pub fn warm_snapshot(&self) -> Vec<(ProviderFlavor, Option<u32>)> {
        self.meta
            .lock()
            .map(|g| g.iter().map(|(k, m)| (k.0, m.pid)).collect())
            .unwrap_or_default()
    }

    pub async fn shutdown(&self) {
        let mut pool = self.pool.lock().await;
        for (_, entry) in pool.drain() {
            let mut sess = entry.session.lock().await;
            sess.shutdown().await;
        }
        self.sync_meta(&pool);
    }

    /// Stop only the warm sessions of one flavor.
    pub async fn shutdown_flavor(&self, flavor: ProviderFlavor) {
        let mut pool = self.pool.lock().await;
        let keys: Vec<PoolKey> = pool.keys().filter(|k| k.0 == flavor).cloned().collect();
        for key in keys {
            if let Some(entry) = pool.remove(&key) {
                let mut sess = entry.session.lock().await;
                sess.shutdown().await;
            }
        }
        self.sync_meta(&pool);
    }

    fn schedule_reaper(self: &Arc<Self>) {
        let manager = Arc::clone(self);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(15)).await;
                let mut pool = manager.pool.lock().await;
                if pool.is_empty() {
                    return;
                }
                let mut expired = Vec::new();
                for (key, entry) in pool.iter() {
                    if let Ok(mut sess) = entry.session.try_lock() {
                        if sess.last_used.elapsed() >= sess.idle_timeout || !sess.is_alive() {
                            sess.shutdown().await;
                            expired.push(key.clone());
                        }
                    }
                }
                for key in expired {
                    pool.remove(&key);
                }
                manager.sync_meta(&pool);
            }
        });
    }

    /// Execute one chat turn over a warm (or freshly started) session for the
    /// flavor selected by `settings.cli_provider`.
    async fn ensure_session(
        self: &Arc<Self>,
        host: &dyn Host,
        settings: &Settings,
    ) -> Result<(PoolKey, Arc<TokioMutex<WarmSession>>), CliError> {
        let flavor = ProviderFlavor::from_id(&settings.cli_provider).unwrap_or(ProviderFlavor::Grok);
        let label = flavor.label();
        let Some(binary_path) = resolve_flavor_binary(flavor, settings) else {
            let hint = if flavor == ProviderFlavor::Custom {
                "Set the custom ACP binary path in Settings → Account.".to_string()
            } else {
                format!("Install {} or set its path in Settings.", flavor.display_name())
            };
            return Err(CliError::pre_output(
                FallbackReason::BinaryMissing,
                format!(
                    "Could not find the {} binary. {hint}",
                    flavor.binary_name().unwrap_or("custom ACP")
                ),
            ));
        };
        let launch_args = flavor_args(flavor, &settings.cli_custom_args);
        let effort = effort_profile(flavor, settings);

        let cwd = host.workspace();
        let _ = std::fs::create_dir_all(&cwd);
        let idle_timeout = Duration::from_secs(settings.cli_idle_timeout_secs.clamp(30, 86_400));
        let owner = crate::buddies::chat_for_request(host.request_id());
        let mcp_owner = if flavor == ProviderFlavor::Grok && crate::cdp::web_link_status(&owner).linked {
            Some(owner)
        } else {
            None
        };
        let key: PoolKey = (
            flavor,
            binary_path.clone(),
            launch_args.clone(),
            effort.clone(),
            mcp_owner.clone(),
        );

        let target_gen = self.current_generation();
        let entry_session = {
            let mut pool = self.pool.lock().await;
            // Drop dead sessions, stale-generation sessions, and sessions for the SAME owner whose binary/cwd changed.
            // Never evict another Web-linked sidekick's session so 4+ parallel sidekicks stay warm simultaneously.
            let mut stale = Vec::new();
            for (k, e) in pool.iter() {
                let mut sess = e.session.lock().await;
                let dead = !sess.is_alive();
                let stale_gen = sess.generation != target_gen;
                let moved = k.0 == flavor && k.4 == key.4 && (k != &key || sess.cwd != cwd);
                if dead || stale_gen || moved {
                    sess.shutdown().await;
                    stale.push(k.clone());
                }
            }
            for k in stale {
                pool.remove(&k);
            }
            let was_empty = pool.is_empty();
            if !pool.contains_key(&key) {
                host.status(&format!("Starting {label} session…"));
                let mut spawned = spawn_and_initialize(
                    flavor,
                    &launch_args,
                    &binary_path,
                    &cwd,
                    idle_timeout,
                    host,
                    &effort,
                    mcp_owner.as_deref(),
                )
                .await?;
                spawned.generation = target_gen;
                let meta = WarmMeta {
                    pid: spawned.pid,
                    account_email: None,
                };
                pool.insert(
                    key.clone(),
                    PoolEntry {
                        session: Arc::new(TokioMutex::new(spawned)),
                        meta,
                    },
                );
            }
            self.sync_meta(&pool);
            let session = Arc::clone(&pool.get(&key).expect("pool entry inserted").session);
            drop(pool);
            if was_empty {
                self.schedule_reaper();
            }
            session
        };
        Ok((key, entry_session))
    }

    pub async fn ask(
        self: &Arc<Self>,
        host: &dyn Host,
        settings: &Settings,
        history: &[Outgoing],
        research: bool,
        context: &[ContextFile],
    ) -> Result<(), CliError> {
        let (key, entry_session) = self.ensure_session(host, settings).await?;

        let mut sess_guard = entry_session.lock().await;
        let sess = &mut *sess_guard;
        let is_first_turn = sess.turns_completed == 0;
        let owner = crate::buddies::chat_for_request(host.request_id());
        let web_note = crate::cdp::prompt_status_note(&owner);
        let prompt_text = build_prompt(
            settings,
            history,
            research,
            context,
            is_first_turn,
            if web_note.is_empty() { None } else { Some(web_note.as_str()) },
        );

        let result = run_prompt_turn(sess, &prompt_text, host).await;
        match result {
            Ok(()) => {
                sess.turns_completed += 1;
                sess.last_used = Instant::now();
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
                    drop(sess_guard);
                    let mut pool = self.pool.lock().await;
                    pool.remove(&key);
                    self.sync_meta(&pool);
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

/// Phase 2: shut down every warm CLI session (all providers) on app exit.
pub async fn shutdown_all_warm_sessions() {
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

// ---------------------------------------------------------------------------
// Phase 2: provider flavor adapter table
// ---------------------------------------------------------------------------

/// Subscription CLI flavors supported by the warm runner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProviderFlavor {
    Grok,
    Claude,
    Codex,
    Gemini,
    Custom,
}

impl ProviderFlavor {
    pub const ALL: [ProviderFlavor; 5] = [
        ProviderFlavor::Grok,
        ProviderFlavor::Claude,
        ProviderFlavor::Codex,
        ProviderFlavor::Gemini,
        ProviderFlavor::Custom,
    ];

    pub fn from_id(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "grok" | "supergrok" | "grok_cli" => Some(Self::Grok),
            "claude" | "claude_code" | "claude-code" => Some(Self::Claude),
            "codex" | "openai_codex" => Some(Self::Codex),
            "gemini" | "gemini_cli" | "gemini-cli" => Some(Self::Gemini),
            "custom" | "custom_acp" | "acp" => Some(Self::Custom),
            _ => None,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Grok => "grok",
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Gemini => "gemini",
            Self::Custom => "custom",
        }
    }

    /// Short name of the product, e.g. "Claude Code".
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Grok => "Grok Build",
            Self::Claude => "Claude Code",
            Self::Codex => "Codex CLI",
            Self::Gemini => "Gemini CLI",
            Self::Custom => "Custom ACP",
        }
    }

    /// Label shown in the chat header pill and Settings.
    pub fn label(self) -> &'static str {
        match self {
            Self::Grok => "SuperGrok CLI",
            other => other.display_name(),
        }
    }

    pub fn binary_name(self) -> Option<&'static str> {
        match self {
            Self::Grok => Some("grok"),
            Self::Claude => Some("claude"),
            Self::Codex => Some("codex"),
            Self::Gemini => Some("gemini"),
            Self::Custom => None,
        }
    }

    fn protocol(self) -> WireProtocol {
        match self {
            Self::Claude => WireProtocol::ClaudeStreamJson,
            Self::Codex => WireProtocol::CodexAppServer,
            _ => WireProtocol::Acp,
        }
    }

    pub fn supports_login(self) -> bool {
        self != Self::Custom
    }
}

/// Wire protocol spoken by a flavor over stdio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WireProtocol {
    /// Agent Client Protocol JSON-RPC 2.0 (Grok Build, Gemini CLI `--acp`, custom ACP).
    Acp,
    /// Claude Code `--input-format stream-json --output-format stream-json` NDJSON.
    ClaudeStreamJson,
    /// Codex `app-server` JSON-RPC over stdio.
    CodexAppServer,
}

/// Split a custom argument string on whitespace, honouring single/double quotes.
pub fn split_custom_args(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut has = false;
    for ch in raw.chars() {
        match quote {
            Some(q) => {
                if ch == q {
                    quote = None;
                } else {
                    cur.push(ch);
                }
            }
            None => {
                if ch == '"' || ch == '\'' {
                    quote = Some(ch);
                    has = true;
                } else if ch.is_whitespace() {
                    if has {
                        out.push(std::mem::take(&mut cur));
                        has = false;
                    }
                } else {
                    cur.push(ch);
                    has = true;
                }
            }
        }
    }
    if has {
        out.push(cur);
    }
    out
}

/// Verified launch arguments for each flavor's stdio agent mode.
pub fn flavor_args(flavor: ProviderFlavor, custom_args: &str) -> Vec<String> {
    let args: Vec<&str> = match flavor {
        // OpenBot grok-client.ts: --no-auto-update --permission-mode default agent stdio
        ProviderFlavor::Grok => vec!["--no-auto-update", "--permission-mode", "default", "agent", "stdio"],
        // Claude Code headless streaming mode (Claude Agent SDK transport), kept warm across turns.
        ProviderFlavor::Claude => vec![
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
        ],
        // OpenBot app-server-client.ts: app-server --listen stdio://
        ProviderFlavor::Codex => vec!["app-server", "--listen", "stdio://"],
        // Gemini CLI ACP mode (geminicli.com/docs/cli/acp-mode).
        ProviderFlavor::Gemini => vec!["--acp"],
        ProviderFlavor::Custom => return split_custom_args(custom_args),
    };
    args.into_iter().map(str::to_string).collect()
}

/// Environment variables removed from the child so it uses the subscription login,
/// never an API key inherited from the environment.
fn flavor_env_removals(flavor: ProviderFlavor) -> &'static [&'static str] {
    match flavor {
        ProviderFlavor::Grok => &["XAI_API_KEY"],
        ProviderFlavor::Claude => &[
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_AUTH_TOKEN",
            "CLAUDE_CODE_USE_BEDROCK",
            "CLAUDE_CODE_USE_VERTEX",
        ],
        ProviderFlavor::Codex => &["OPENAI_API_KEY", "CODEX_API_KEY"],
        ProviderFlavor::Gemini => &["GEMINI_API_KEY", "GOOGLE_API_KEY"],
        ProviderFlavor::Custom => &[],
    }
}

/// Per-provider binary override: `cli_provider_paths[flavor]`, else the Phase 1
/// `cli_binary_path` for Grok (backward compatible) and Custom.
pub fn flavor_override_path(flavor: ProviderFlavor, settings: &Settings) -> String {
    if let Some(p) = settings.cli_provider_paths.get(flavor.id()) {
        if !p.trim().is_empty() {
            return p.trim().to_string();
        }
    }
    if matches!(flavor, ProviderFlavor::Grok | ProviderFlavor::Custom) {
        return settings.cli_binary_path.trim().to_string();
    }
    String::new()
}

fn resolve_flavor_binary(flavor: ProviderFlavor, settings: &Settings) -> Option<PathBuf> {
    detect_flavor_binary(flavor, &flavor_override_path(flavor, settings))
}

/// Locate a flavor's CLI binary from an explicit override, `PATH`, or common install paths.
pub fn detect_flavor_binary(flavor: ProviderFlavor, override_path: &str) -> Option<PathBuf> {
    if flavor == ProviderFlavor::Grok {
        return detect_cli_binary(override_path);
    }
    let trimmed = override_path.trim();
    if !trimmed.is_empty() {
        let candidate = expand_tilde(trimmed);
        if candidate.is_file() {
            return Some(candidate);
        }
        if !trimmed.contains(std::path::MAIN_SEPARATOR) && !trimmed.contains('/') {
            return find_flavor_on_path(trimmed);
        }
        return None;
    }
    let name = flavor.binary_name()?;
    if let Some(found) = find_flavor_on_path(name) {
        return Some(found);
    }
    for candidate in flavor_standard_locations(name) {
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn find_flavor_on_path(name: &str) -> Option<PathBuf> {
    if let Some(found) = find_on_path(name) {
        return Some(found);
    }
    #[cfg(windows)]
    {
        for ext in [".cmd", ".exe"] {
            if let Some(found) = find_on_path(&format!("{name}{ext}")) {
                return Some(found);
            }
        }
    }
    None
}

fn flavor_standard_locations(name: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(home) = user_home_dir() {
        for sub in [
            ".local/bin",
            ".npm-global/bin",
            ".volta/bin",
            ".bun/bin",
            ".claude/local",
            "bin",
            "Library/pnpm",
            ".local/share/pnpm",
        ] {
            out.push(home.join(sub).join(name));
        }
        if let Ok(entries) = std::fs::read_dir(home.join(".nvm/versions/node")) {
            for entry in entries.flatten() {
                out.push(entry.path().join("bin").join(name));
            }
        }
    }
    out.push(PathBuf::from("/opt/homebrew/bin").join(name));
    out.push(PathBuf::from("/usr/local/bin").join(name));
    #[cfg(windows)]
    {
        if let Ok(app_data) = std::env::var("APPDATA") {
            out.push(PathBuf::from(app_data).join("npm").join(format!("{name}.cmd")));
        }
        if let Some(home) = user_home_dir() {
            out.push(home.join(".local\\bin").join(format!("{name}.exe")));
        }
    }
    out
}

fn file_nonempty(path: &Path) -> bool {
    std::fs::metadata(path).map(|m| m.is_file() && m.len() > 2).unwrap_or(false)
}

/// Non-sensitive sign-in presence per flavor (never reads or returns tokens).
fn check_flavor_sign_in(flavor: ProviderFlavor) -> (bool, Option<String>) {
    let home = user_home_dir();
    match flavor {
        ProviderFlavor::Grok => check_sign_in_state(),
        ProviderFlavor::Claude => {
            let dir = std::env::var_os("CLAUDE_CONFIG_DIR")
                .map(PathBuf::from)
                .or_else(|| home.as_ref().map(|h| h.join(".claude")));
            if let Some(dir) = &dir {
                if file_nonempty(&dir.join(".credentials.json")) {
                    return (true, None);
                }
            }
            #[cfg(target_os = "macos")]
            {
                // Existence check only (no `-w`), so the secret is never read or shown.
                let found = std::process::Command::new("/usr/bin/security")
                    .args(["find-generic-password", "-s", "Claude Code-credentials"])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false);
                if found {
                    return (true, None);
                }
            }
            let _ = dir;
            (false, None)
        }
        ProviderFlavor::Codex => {
            let dir = std::env::var_os("CODEX_HOME")
                .map(PathBuf::from)
                .or_else(|| home.as_ref().map(|h| h.join(".codex")));
            let signed = dir
                .as_ref()
                .map(|d| {
                    std::fs::read_to_string(d.join("auth.json"))
                        .ok()
                        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
                        .map(|v| {
                            v.get("tokens").map(|t| !t.is_null()).unwrap_or(false)
                                || v.get("OPENAI_API_KEY").map(|t| !t.is_null()).unwrap_or(false)
                        })
                        .unwrap_or(false)
                })
                .unwrap_or(false);
            (signed, None)
        }
        ProviderFlavor::Gemini => {
            let signed = home
                .as_ref()
                .map(|h| {
                    let g = h.join(".gemini");
                    file_nonempty(&g.join("oauth_creds.json"))
                        || std::fs::read_to_string(g.join("settings.json"))
                            .ok()
                            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
                            .map(|v| {
                                v.pointer("/security/auth/selectedType")
                                    .and_then(Value::as_str)
                                    .map(|s| !s.is_empty())
                                    .unwrap_or(false)
                            })
                            .unwrap_or(false)
                })
                .unwrap_or(false);
            (signed, None)
        }
        ProviderFlavor::Custom => (true, None),
    }
}

async fn spawn_and_initialize(
    flavor: ProviderFlavor,
    launch_args: &[String],
    binary_path: &Path,
    cwd: &Path,
    idle_timeout: Duration,
    host: &dyn Host,
    effort: &str,
    mcp_owner: Option<&str>,
) -> Result<WarmSession, CliError> {
    let mut cmd = Command::new(binary_path);
    cmd.args(launch_args);
    #[cfg(windows)]
    {
        // npm-installed CLIs are .cmd shims on Windows; run them through cmd.exe.
        let lower = binary_path.to_string_lossy().to_ascii_lowercase();
        if lower.ends_with(".cmd") || lower.ends_with(".bat") {
            let mut shell_cmd = Command::new("cmd");
            shell_cmd.arg("/C").arg(binary_path).args(launch_args);
            std::mem::swap(&mut cmd, &mut shell_cmd);
        }
    }

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    cmd.current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if flavor == ProviderFlavor::Grok {
        cmd.env("GROK_OAUTH2_REFERRER", "sidekix");
    }
    for var in flavor_env_removals(flavor) {
        cmd.env_remove(var);
    }

    let mut child = cmd.spawn().map_err(|err| {
        CliError::pre_output(
            FallbackReason::ProcessCrashed,
            format!("Could not start {} ({}): {err}", flavor.label(), binary_path.display()),
        )
    })?;

    let pid = child.id();
    let stdin = child.stdin.take().ok_or_else(|| {
        CliError::pre_output(
            FallbackReason::TransportBroken,
            format!("{} stdin pipe was unavailable.", flavor.label()),
        )
    })?;
    let stdout = child.stdout.take().ok_or_else(|| {
        CliError::pre_output(
            FallbackReason::TransportBroken,
            format!("{} stdout pipe was unavailable.", flavor.label()),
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
        flavor,
        protocol: flavor.protocol(),
        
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
        generation: 1,
    };

    match flavor.protocol() {
        WireProtocol::Acp => {}
        WireProtocol::ClaudeStreamJson => {
            // Claude Code stream-json needs no handshake; the process stays warm and
            // accepts one NDJSON user message per turn.
            sess.session_id = "claude-stream".into();
            return Ok(sess);
        }
        WireProtocol::CodexAppServer => {
            if let Err(err) = codex_initialize(&mut sess, cwd).await {
                sess.shutdown().await;
                return Err(err);
            }
            return Ok(sess);
        }
    }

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

    // 3. ACP session/new (attach target-bound sidekix_web MCP bridge for Web-linked owners)
    let mut mcp_servers: Vec<Value> = Vec::new();
    if let Some(owner) = mcp_owner {
        match crate::cdp_mcp::ensure_started().await {
            Ok(ep) => {
                host.log(&format!(
                    "acp_cli: attaching sidekix_web MCP bridge for owner={owner} on 127.0.0.1:{}",
                    ep.port
                ));
                mcp_servers.push(ep.acp_server_entry(owner));
            }
            Err(err) => {
                host.log(&format!(
                    "acp_cli: could not start sidekix_web MCP bridge for owner={owner}: {err}"
                ));
            }
        }
    }
    let new_id = sess.next_id();
    let new_req = json!({
        "jsonrpc": "2.0",
        "id": new_id,
        "method": "session/new",
        "params": {
            "cwd": cwd.to_string_lossy(),
            "mcpServers": mcp_servers,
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
    if flavor == ProviderFlavor::Grok && !effort.is_empty() {
        apply_grok_speed_profile(&mut sess, effort).await;
    }
    Ok(sess)
}

/// The Grok reasoning-effort profile for the pool key ("" for non-Grok flavors).
pub fn effort_profile(flavor: ProviderFlavor, settings: &Settings) -> String {
    if flavor != ProviderFlavor::Grok {
        return String::new();
    }
    match settings.cli_reasoning_effort.trim().to_ascii_lowercase().as_str() {
        "medium" => "medium".into(),
        "high" => "high".into(),
        "xhigh" => "xhigh".into(),
        _ => "low".into(),
    }
}

/// Speed-up: the stdio Grok agent ignores the --reasoning-effort flag and starts at "high".
/// Set the session's reasoning effort (and Grok's "fast" mode for the low/Fast profile) over
/// ACP instead. Best effort: any failure leaves the CLI defaults and the session still works.
async fn apply_grok_speed_profile(sess: &mut WarmSession, effort: &str) {
    let fast = effort == "low";
    for (config_id, value) in [("reasoning_effort", effort), ("fast", if fast { "true" } else { "false" })] {
        let id = sess.next_id();
        let req = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "session/set_config_option",
            "params": {
                "sessionId": sess.session_id,
                "configId": config_id,
                "value": value,
            }
        });
        if sess.send_json(&req).await.is_err() {
            return;
        }
        let _ = read_until_response(sess, id, STARTUP_TIMEOUT, None).await;
    }
}

/// Startup pre-warm: start (initialize + session/new) the warm session for the CLI flavor
/// Sidekix would route chat to, so the first prompt skips the cold start. Uses the same
/// pool key as a real turn, so the first prompt reuses this process.
pub async fn prewarm(host: &dyn Host, settings: &Settings) -> Result<(), CliError> {
    let flavor = ProviderFlavor::from_id(&settings.cli_provider).unwrap_or(ProviderFlavor::Grok);
    if resolve_flavor_binary(flavor, settings).is_none() {
        return Err(CliError::pre_output(
            FallbackReason::BinaryMissing,
            format!("prewarm: {} binary not found", flavor.label()),
        ));
    }
    let _ = flavor;
    let (_key, session) = global_manager().ensure_session(host, settings).await?;
    // Mark it freshly used so the idle reaper counts from now.
    if let Ok(mut sess) = session.try_lock() {
        sess.last_used = Instant::now();
    }
    Ok(())
}

async fn run_prompt_turn(
    sess: &mut WarmSession,
    prompt_text: &str,
    host: &dyn Host,
) -> Result<(), CliError> {
    match sess.protocol {
        WireProtocol::ClaudeStreamJson => return claude_prompt_turn(sess, prompt_text, host).await,
        WireProtocol::CodexAppServer => return codex_prompt_turn(sess, prompt_text, host).await,
        WireProtocol::Acp => {}
    }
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
    web_link_note: Option<&str>,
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
        if let Some(note) = web_link_note.filter(|s| !s.trim().is_empty()) {
            out.push_str(note);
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

fn status_for_flavor(
    flavor: ProviderFlavor,
    settings: &Settings,
    override_path: Option<String>,
) -> CliAuthStatus {
    let path = override_path
        .filter(|p| !p.trim().is_empty())
        .unwrap_or_else(|| flavor_override_path(flavor, settings));
    let found = detect_flavor_binary(flavor, &path);
    let (signed_in, file_email) = check_flavor_sign_in(flavor);
    let warm_pid = WARM_MANAGER.warm_pid_for(flavor);
    let warm_active = warm_pid.is_some();
    let name = flavor.display_name();
    let bin = flavor.binary_name().unwrap_or("custom ACP binary");
    let note = match (&found, signed_in) {
        (None, _) if flavor == ProviderFlavor::Custom => {
            "No custom ACP binary set. Enter the full path to an ACP agent that speaks JSON-RPC over stdio.".to_string()
        }
        (None, _) => format!("{name} (`{bin}`) was not found. Install it or enter its binary path below."),
        (Some(_), _) if flavor == ProviderFlavor::Custom => {
            if warm_active {
                "Custom ACP binary found. Warm session is active for fast follow-ups.".to_string()
            } else {
                "Custom ACP binary found. It uses its own sign-in; a warm session starts on your next message.".to_string()
            }
        }
        (Some(_), false) => format!(
            "{name} found, but no active sign-in was detected. Click \"Sign in\"{} to log in.",
            if flavor == ProviderFlavor::Gemini { " (opens Terminal)" } else { "" }
        ),
        (Some(_), true) => {
            if warm_active {
                format!("Signed in to {name}. Warm session is active for fast follow-ups.")
            } else {
                format!("Signed in to {name}. A warm session will start on your next message.")
            }
        }
    };
    CliAuthStatus {
        provider: flavor.id().into(),
        binary_found: found.is_some(),
        binary_path: found.as_ref().map(|p| p.to_string_lossy().to_string()),
        signed_in: found.is_some() && signed_in,
        account_email: file_email,
        warm_session_active: warm_active,
        warm_pid,
        note,
        label: flavor.label().into(),
        supports_login: flavor.supports_login(),
    }
}

fn load_settings_or_default(app: &tauri::AppHandle) -> Settings {
    crate::settings::load(app).map(|s| s.normalized()).unwrap_or_default()
}

fn parse_flavor(flavor: Option<String>) -> Result<ProviderFlavor, String> {
    match flavor {
        None => Ok(ProviderFlavor::Grok),
        Some(f) if f.trim().is_empty() => Ok(ProviderFlavor::Grok),
        Some(f) => ProviderFlavor::from_id(&f).ok_or_else(|| format!("Unknown subscription provider: {f}")),
    }
}

/// Phase 1 compatible (no `flavor` = Grok). Phase 2: pass `flavor` for any provider.
#[tauri::command]
pub async fn cli_auth_status(
    app: tauri::AppHandle,
    binary_path: Option<String>,
    flavor: Option<String>,
) -> Result<CliAuthStatus, String> {
    let flavor = parse_flavor(flavor)?;
    let settings = load_settings_or_default(&app);
    Ok(status_for_flavor(flavor, &settings, binary_path))
}

/// Status of all five subscription providers for the Settings picker.
#[tauri::command]
pub async fn list_cli_providers(app: tauri::AppHandle) -> Result<Vec<CliAuthStatus>, String> {
    let settings = load_settings_or_default(&app);
    Ok(ProviderFlavor::ALL
        .iter()
        .map(|f| status_for_flavor(*f, &settings, None))
        .collect())
}

fn shell_quote(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', "'\\''"))
}

#[tauri::command]
pub async fn cli_start_login(
    app: tauri::AppHandle,
    binary_path: Option<String>,
    flavor: Option<String>,
) -> Result<CliLoginResult, String> {
    let flavor = parse_flavor(flavor)?;
    let settings = load_settings_or_default(&app);
    let path = binary_path
        .filter(|p| !p.trim().is_empty())
        .unwrap_or_else(|| flavor_override_path(flavor, &settings));
    let bin_name = flavor.binary_name().unwrap_or("custom ACP binary");
    let Some(bin) = detect_flavor_binary(flavor, &path) else {
        return Err(format!(
            "Could not find `{bin_name}`. Install {} first or set its binary path in Settings.",
            flavor.display_name()
        ));
    };

    if flavor == ProviderFlavor::Custom {
        return Ok(CliLoginResult {
            started: false,
            message: "Custom ACP agents manage their own sign-in. Sign in with that agent's own CLI, then click Refresh status.".into(),
            url: None,
        });
    }

    if flavor == ProviderFlavor::Gemini {
        // Gemini CLI signs in interactively (Login with Google) inside its TUI.
        #[cfg(target_os = "macos")]
        {
            let script = format!(
                "tell application \"Terminal\"\nactivate\ndo script \"{}\"\nend tell",
                shell_quote(&bin).replace('"', "\\\"")
            );
            std::process::Command::new("/usr/bin/osascript")
                .arg("-e")
                .arg(script)
                .stdin(Stdio::null())
                .spawn()
                .map_err(|err| format!("Could not open Terminal for Gemini sign-in: {err}"))?;
            return Ok(CliLoginResult {
                started: true,
                message: "Opened Gemini CLI in Terminal. Choose \"Login with Google\", finish in your browser, then click Refresh status.".into(),
                url: None,
            });
        }
        #[cfg(not(target_os = "macos"))]
        {
            return Ok(CliLoginResult {
                started: false,
                message: format!("Run `{}` in a terminal and choose \"Login with Google\", then click Refresh status.", bin.display()),
                url: None,
            });
        }
    }

    let mut cmd = Command::new(&bin);
    match flavor {
        ProviderFlavor::Grok => {
            cmd.args(["--no-auto-update", "login"]).env("GROK_OAUTH2_REFERRER", "sidekix");
        }
        // OpenBot provider-drivers.ts: claude auth login --claudeai
        ProviderFlavor::Claude => {
            cmd.args(["auth", "login", "--claudeai"]);
        }
        ProviderFlavor::Codex => {
            cmd.args(["login"]);
        }
        _ => {}
    }
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    for var in flavor_env_removals(flavor) {
        cmd.env_remove(var);
    }

    let mut child = cmd
        .spawn()
        .map_err(|err| format!("Failed to launch {} sign-in: {err}", flavor.display_name()))?;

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

    let name = flavor.display_name();
    Ok(CliLoginResult {
        started: true,
        message: if url.is_some() {
            format!("{name} login started. Finish signing in with your browser, then click Refresh status.")
        } else {
            format!("Launched {name} login. Complete sign-in in your browser, then click Refresh status.")
        },
        url,
    })
}

/// Phase 1 compatible (no `flavor` = restart every warm session). Phase 2: pass a flavor
/// to restart only that provider's warm session.
#[tauri::command]
pub async fn cli_restart_warm_session(flavor: Option<String>) -> Result<(), String> {
    match flavor.filter(|f| !f.trim().is_empty()) {
        Some(f) => {
            let flavor = ProviderFlavor::from_id(&f).ok_or_else(|| format!("Unknown subscription provider: {f}"))?;
            WARM_MANAGER.shutdown_flavor(flavor).await;
        }
        None => shutdown_all_warm_sessions().await,
    }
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

// ---------------------------------------------------------------------------
// Phase A4: Ordered backup model chain + per-slot cooldowns
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct CooldownEntry {
    until: Instant,
    failures: u32,
    expired_once: bool,
}

/// Tracks per-slot failover cooldowns with exponential backoff and automatic primary return probes.
#[derive(Debug, Default)]
pub struct SlotCooldownTracker {
    entries: HashMap<String, CooldownEntry>,
}

impl SlotCooldownTracker {
    pub fn slot_key(provider: &str, model: &str) -> String {
        format!(
            "{}:{}",
            provider.trim().to_ascii_lowercase(),
            model.trim().to_ascii_lowercase()
        )
    }

    pub fn base_cooldown_for_reason(reason: FallbackReason) -> Duration {
        match reason {
            FallbackReason::RateOrQuotaLimited => Duration::from_secs(180),
            FallbackReason::AuthRequired | FallbackReason::BinaryMissing => Duration::from_secs(300),
            FallbackReason::ProcessCrashed
            | FallbackReason::TransportBroken
            | FallbackReason::StartupTimeout => Duration::from_secs(60),
        }
    }

    /// Record a slot failure and return the applied cooldown duration (capped at 15 min).
    pub fn record_failure(&mut self, key: &str, reason: FallbackReason, now: Instant) -> Duration {
        let base = Self::base_cooldown_for_reason(reason);
        let prev_failures = self.entries.get(key).map(|e| e.failures).unwrap_or(0);
        let failures = prev_failures.saturating_add(1);
        let shift = (failures.saturating_sub(1)).min(4);
        let dur = Duration::from_secs((base.as_secs().saturating_mul(1u64 << shift)).min(900));
        self.entries.insert(
            key.to_string(),
            CooldownEntry {
                until: now + dur,
                failures,
                expired_once: false,
            },
        );
        dur
    }

    pub fn record_success(&mut self, key: &str) {
        self.entries.remove(key);
    }

    /// Remaining cooldown duration if the slot is still cooling down at `now`.
    pub fn remaining(&self, key: &str, now: Instant) -> Option<Duration> {
        let entry = self.entries.get(key)?;
        if now < entry.until {
            Some(entry.until.saturating_duration_since(now))
        } else {
            None
        }
    }

    /// Order candidate slots from primary + up to 8 backups, skipping slots in active cooldown.
    /// When primary's cooldown expires and `auto_return_primary` is true, primary is probed first.
    pub fn select_candidates(
        &self,
        primary: crate::settings::BackupModelSlot,
        backups: &[crate::settings::BackupModelSlot],
        auto_return_primary: bool,
        now: Instant,
    ) -> Vec<crate::settings::BackupModelSlot> {
        let mut deduped: Vec<crate::settings::BackupModelSlot> = Vec::new();
        let mut seen = std::collections::HashSet::new();

        let p_key = Self::slot_key(&primary.provider, &primary.model);
        seen.insert(p_key.clone());
        deduped.push(primary.clone());

        for slot in backups.iter().take(crate::settings::MAX_BACKUP_MODEL_SLOTS) {
            if slot.provider.trim().is_empty() {
                continue;
            }
            let k = Self::slot_key(&slot.provider, &slot.model);
            if seen.insert(k) {
                deduped.push(slot.clone());
            }
        }

        let primary_had_failure = self.entries.contains_key(&p_key);
        let primary_cooling = self.remaining(&p_key, now).is_some();

        let mut ready: Vec<crate::settings::BackupModelSlot> = Vec::new();
        let mut cooling: Vec<(Duration, crate::settings::BackupModelSlot)> = Vec::new();

        // Decide whether primary goes first or after ready backups (when auto_return_primary is off).
        let primary_first = !primary_cooling && (!primary_had_failure || auto_return_primary);

        if primary_first {
            ready.push(deduped[0].clone());
        } else if let Some(rem) = self.remaining(&p_key, now) {
            cooling.push((rem, deduped[0].clone()));
        }

        for slot in deduped.iter().skip(1) {
            let k = Self::slot_key(&slot.provider, &slot.model);
            if let Some(rem) = self.remaining(&k, now) {
                cooling.push((rem, slot.clone()));
            } else {
                ready.push(slot.clone());
            }
        }

        if !primary_first && !primary_cooling {
            ready.push(deduped[0].clone());
        }

        if !ready.is_empty() {
            ready
        } else {
            // All slots are in cooldown: return the one closest to expiry as last resort.
            cooling.sort_by_key(|(rem, _)| *rem);
            cooling.into_iter().take(1).map(|(_, s)| s).collect()
        }
    }
}

static SLOT_COOLDOWNS: LazyLock<StdMutex<SlotCooldownTracker>> =
    LazyLock::new(|| StdMutex::new(SlotCooldownTracker::default()));

pub fn global_cooldowns() -> &'static StdMutex<SlotCooldownTracker> {
    &SLOT_COOLDOWNS
}

/// Phase A4 ordered backup chain runner: tries primary, then up to 8 configured backup slots
/// (skipping cooled-down slots and probing primary again after cooldown expiry), then falls back
/// to the legacy xAI API key path when `cli_fallback_to_api` is enabled.
pub async fn execute_with_chain<FApi, FutApi, FNotice>(
    manager: &Arc<WarmAcpManager>,
    host: &dyn Host,
    settings: &Settings,
    history: Vec<Outgoing>,
    research: bool,
    context: Vec<ContextFile>,
    mut on_fallback: FNotice,
    mut api_fallback: FApi,
) -> Result<(), String>
where
    FApi: FnMut(Settings, Vec<Outgoing>, Vec<ContextFile>) -> FutApi,
    FutApi: std::future::Future<Output = Result<(), String>>,
    FNotice: FnMut(&str),
{
    let primary = crate::settings::BackupModelSlot {
        provider: settings.cli_provider.clone(),
        model: settings.model.clone(),
    };
    let candidates = if settings.backup_models.is_empty() {
        vec![primary.clone()]
    } else {
        let now = Instant::now();
        SLOT_COOLDOWNS
            .lock()
            .map(|t| {
                t.select_candidates(
                    primary.clone(),
                    &settings.backup_models,
                    settings.backup_auto_return_primary,
                    now,
                )
            })
            .unwrap_or_else(|_| vec![primary.clone()])
    };

    let mut last_err: Option<CliError> = None;
    let primary_key = SlotCooldownTracker::slot_key(&primary.provider, &primary.model);

    for (idx, slot) in candidates.iter().enumerate() {
        let prov = slot.provider.trim().to_ascii_lowercase();
        let slot_key = SlotCooldownTracker::slot_key(&prov, &slot.model);
        let is_primary = idx == 0 && slot_key == primary_key;

        if prov == crate::settings::PROVIDER_API_KEY || prov == "xai" {
            if settings.api_key.is_empty() {
                continue;
            }
            let mut slot_settings = settings.clone();
            if !slot.model.trim().is_empty() {
                slot_settings.model = slot.model.trim().to_string();
            }
            if let Some(model_err) = slot_settings.model_error() {
                return Err(model_err);
            }
            let reason = last_err
                .as_ref()
                .map(|e| e.short_reason())
                .unwrap_or_else(|| "primary in cooldown".to_string());
            if !is_primary {
                host.log(&format!(
                    "acp_cli: failover slot #{} -> xAI API ({}) [{}]",
                    idx, slot_settings.model, reason
                ));
                on_fallback(&reason);
            }
            match api_fallback(slot_settings, history.clone(), context.clone()).await {
                Ok(()) => {
                    if let Ok(mut t) = SLOT_COOLDOWNS.lock() {
                        t.record_success(&slot_key);
                    }
                    return Ok(());
                }
                Err(err) => {
                    if let Ok(mut t) = SLOT_COOLDOWNS.lock() {
                        let r = classify_failure_text(&err, FallbackReason::TransportBroken);
                        t.record_failure(&slot_key, r, Instant::now());
                    }
                    last_err = Some(CliError::pre_output(FallbackReason::TransportBroken, err));
                    continue;
                }
            }
        }

        // Subscription CLI flavor slot
        let mut slot_settings = settings.clone();
        if ProviderFlavor::from_id(&prov).is_some() {
            slot_settings.cli_provider = prov.clone();
        }
        if !slot.model.trim().is_empty() {
            slot_settings.model = slot.model.trim().to_string();
        }
        if !is_primary {
            let reason = last_err
                .as_ref()
                .map(|e| e.short_reason())
                .unwrap_or_else(|| "primary in cooldown".to_string());
            host.log(&format!(
                "acp_cli: failover slot #{} -> CLI {} [{}]",
                idx, slot_settings.cli_provider, reason
            ));
            on_fallback(&format!("backup: {}", slot_settings.cli_provider));
        }

        match manager.ask(host, &slot_settings, &history, research, &context).await {
            Ok(()) => {
                if let Ok(mut t) = SLOT_COOLDOWNS.lock() {
                    t.record_success(&slot_key);
                }
                return Ok(());
            }
            Err(cli_err) => {
                if !cli_err.eligible_for_fallback() {
                    return Err(cli_err.message);
                }
                if let Some(reason) = cli_err.fallback_reason.clone() {
                    if let Ok(mut t) = SLOT_COOLDOWNS.lock() {
                        t.record_failure(&slot_key, reason, Instant::now());
                    }
                }
                last_err = Some(cli_err);
            }
        }
    }

    // Legacy 1-hop fallback if backup_models was empty or all CLI slots failed and API key is available.
    if let Some(cli_err) = last_err {
        if cli_err.eligible_for_fallback() {
            let reason = cli_err.short_reason();
            let already_tried_api = candidates.iter().any(|s| {
                let p = s.provider.trim().to_ascii_lowercase();
                p == crate::settings::PROVIDER_API_KEY || p == "xai"
            });
            if !already_tried_api && settings.cli_fallback_to_api && !settings.api_key.is_empty() {
                if let Some(model_err) = settings.model_error() {
                    return Err(model_err);
                }
                host.log(&format!(
                    "acp_cli: falling back to xAI API key ({reason}): {}",
                    cli_err.message
                ));
                on_fallback(&reason);
                return api_fallback(settings.clone(), history, context).await;
            }
            if settings.api_key.is_empty() {
                return Err(format!(
                    "Grok CLI session unavailable ({reason}) — run `grok login` or add an xAI API key in Settings for automatic fallback."
                ));
            }
        }
        return Err(cli_err.message);
    }

    Err("No available model slots.".into())
}

/// Backward-compatible helper used by existing tests and callers.
pub async fn execute_with_fallback<FApi, FutApi, FNotice>(
    manager: &Arc<WarmAcpManager>,
    host: &dyn Host,
    settings: &Settings,
    history: Vec<Outgoing>,
    research: bool,
    context: Vec<ContextFile>,
    on_fallback: FNotice,
    api_fallback: FApi,
) -> Result<(), String>
where
    FApi: FnOnce(Vec<Outgoing>, Vec<ContextFile>) -> FutApi,
    FutApi: std::future::Future<Output = Result<(), String>>,
    FNotice: FnMut(&str),
{
    let mut once = Some(api_fallback);
    execute_with_chain(
        manager,
        host,
        settings,
        history,
        research,
        context,
        on_fallback,
        move |_slot_settings, h, c| {
            let f = once.take();
            async move {
                match f {
                    Some(cb) => cb(h, c).await,
                    None => Err("API fallback already attempted.".into()),
                }
            }
        },
    )
    .await
}

// ---------------------------------------------------------------------------
// Phase 2: Claude Code stream-json transport
// ---------------------------------------------------------------------------

async fn read_line_classified(
    sess: &mut WarmSession,
    idle_limit: Duration,
    streamed_any_text: bool,
) -> Result<Option<String>, CliError> {
    let label = sess.flavor.label();
    match tokio::time::timeout(idle_limit, sess.stdout_lines.next_line()).await {
        Ok(Ok(line)) => Ok(line),
        Ok(Err(err)) => {
            let msg = format!("Error reading from {label}: {err}");
            Err(if streamed_any_text {
                CliError::non_fallback(msg, true)
            } else {
                CliError::pre_output(FallbackReason::TransportBroken, msg)
            })
        }
        Err(_) => {
            let msg = format!("{label} timed out before replying.");
            Err(if streamed_any_text {
                CliError::non_fallback(msg, true)
            } else {
                CliError::pre_output(FallbackReason::StartupTimeout, msg)
            })
        }
    }
}

fn exited_error(sess: &WarmSession, streamed_any_text: bool) -> CliError {
    let label = sess.flavor.label();
    let stderr = sess.stderr_snippet();
    let reason = classify_failure_text(&stderr, FallbackReason::ProcessCrashed);
    let msg = if stderr.is_empty() {
        format!("{label} exited before completing the reply.")
    } else {
        format!("{label} exited unexpectedly: {}", truncate_chars(&stderr, 220))
    };
    if streamed_any_text {
        CliError::non_fallback(msg, true)
    } else {
        CliError::pre_output(reason, msg)
    }
}

fn thinking_progress(host: &dyn Host, started: Instant) {
    host.status("Thinking…");
    host.progress(json!({
        "round": 0,
        "phase": "thinking",
        "elapsedMs": started.elapsed().as_millis() as u64,
        "idleMs": 0,
    }));
}

async fn claude_prompt_turn(
    sess: &mut WarmSession,
    prompt_text: &str,
    host: &dyn Host,
) -> Result<(), CliError> {
    let req = json!({
        "type": "user",
        "message": { "role": "user", "content": [{ "type": "text", "text": prompt_text }] },
        "parent_tool_use_id": null,
        "session_id": "",
    });
    thinking_progress(host, Instant::now());
    if let Err(err) = sess.send_json(&req).await {
        return Err(CliError::pre_output(FallbackReason::TransportBroken, err));
    }

    let started = Instant::now();
    let mut streamed_any_text = false;
    loop {
        let Some(line) = read_line_classified(sess, TURN_IDLE_TIMEOUT, streamed_any_text).await? else {
            return Err(exited_error(sess, streamed_any_text));
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(msg) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        match msg.get("type").and_then(Value::as_str).unwrap_or("") {
            "stream_event" => {
                let event = msg.get("event").cloned().unwrap_or(Value::Null);
                match event.get("type").and_then(Value::as_str).unwrap_or("") {
                    "content_block_delta" => {
                        let delta = event.get("delta").cloned().unwrap_or(Value::Null);
                        match delta.get("type").and_then(Value::as_str).unwrap_or("") {
                            "text_delta" => {
                                if let Some(text) = delta.get("text").and_then(Value::as_str) {
                                    if !text.is_empty() {
                                        streamed_any_text = true;
                                        host.text(text)
                                            .map_err(|err| CliError::non_fallback(err, true))?;
                                    }
                                }
                            }
                            "thinking_delta" => thinking_progress(host, started),
                            _ => {}
                        }
                    }
                    "content_block_start" => {
                        if event.pointer("/content_block/type").and_then(Value::as_str)
                            == Some("tool_use")
                        {
                            let name = event
                                .pointer("/content_block/name")
                                .and_then(Value::as_str)
                                .unwrap_or("tool");
                            host.step(&format!("Using {name}"));
                        }
                    }
                    _ => {}
                }
            }
            "assistant" if !streamed_any_text => {
                // Older CLIs without partial messages: emit the whole assistant text.
                if let Some(parts) = msg.pointer("/message/content").and_then(Value::as_array) {
                    for part in parts {
                        if part.get("type").and_then(Value::as_str) == Some("text") {
                            if let Some(text) = part.get("text").and_then(Value::as_str) {
                                if !text.is_empty() {
                                    streamed_any_text = true;
                                    host.text(text)
                                        .map_err(|err| CliError::non_fallback(err, true))?;
                                }
                            }
                        }
                    }
                }
            }
            "control_request" => {
                // Sidekix chat does not grant Claude Code tool permissions; deny politely.
                let id = msg.get("request_id").cloned().unwrap_or(Value::Null);
                let reply = json!({
                    "type": "control_response",
                    "response": {
                        "subtype": "success",
                        "request_id": id,
                        "response": { "behavior": "deny", "message": "Sidekix chat does not allow tools." }
                    }
                });
                let _ = sess.send_json(&reply).await;
            }
            "result" => {
                let is_error = msg.get("is_error").and_then(Value::as_bool).unwrap_or(false)
                    || msg
                        .get("subtype")
                        .and_then(Value::as_str)
                        .map(|s| s.starts_with("error"))
                        .unwrap_or(false);
                if is_error {
                    let detail = msg
                        .get("result")
                        .and_then(Value::as_str)
                        .or_else(|| msg.get("subtype").and_then(Value::as_str))
                        .unwrap_or("Claude Code returned an error")
                        .to_string();
                    if streamed_any_text {
                        return Err(CliError::non_fallback(detail, true));
                    }
                    let reason = classify_failure_text(&detail, FallbackReason::ProcessCrashed);
                    return Err(CliError::pre_output(reason, detail));
                }
                if !streamed_any_text {
                    if let Some(text) = msg.get("result").and_then(Value::as_str) {
                        if !text.is_empty() {
                            host.text(text).map_err(|err| CliError::non_fallback(err, true))?;
                        }
                    }
                }
                return Ok(());
            }
            _ => {}
        }
    }
}

// ---------------------------------------------------------------------------
// Phase 2: Codex app-server transport
// ---------------------------------------------------------------------------

/// Read JSON-RPC lines until the response with `target_id` arrives. Server
/// requests (approvals) are declined; notifications are ignored.
async fn codex_wait_response(
    sess: &mut WarmSession,
    target_id: u64,
    idle_limit: Duration,
) -> Result<Value, CliError> {
    loop {
        let Some(line) = read_line_classified(sess, idle_limit, false).await? else {
            return Err(exited_error(sess, false));
        };
        let Ok(msg) = serde_json::from_str::<Value>(line.trim()) else {
            continue;
        };
        if msg.get("method").is_some() && msg.get("id").is_some() {
            let reply = codex_decline_reply(&msg);
            let _ = sess.send_json(&reply).await;
            continue;
        }
        if msg.get("id").and_then(Value::as_u64) == Some(target_id) {
            if let Some(err_obj) = msg.get("error") {
                let text = err_obj
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("Codex app-server returned an error")
                    .to_string();
                let reason = classify_failure_text(&text, FallbackReason::ProcessCrashed);
                return Err(CliError::pre_output(reason, text));
            }
            return Ok(msg.get("result").cloned().unwrap_or(Value::Null));
        }
    }
}

fn codex_decline_reply(req: &Value) -> Value {
    let id = req.get("id").cloned().unwrap_or(Value::Null);
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");
    if method.contains("requestApproval") || method.contains("RequestApproval") {
        json!({ "jsonrpc": "2.0", "id": id, "result": { "decision": "decline" } })
    } else {
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32601, "message": "Sidekix chat does not support this request." }
        })
    }
}

async fn codex_initialize(sess: &mut WarmSession, cwd: &Path) -> Result<(), CliError> {
    let init_id = sess.next_id();
    sess.send_json(&json!({
        "jsonrpc": "2.0",
        "id": init_id,
        "method": "initialize",
        "params": { "clientInfo": { "name": "sidekix", "title": "SIDEKIX", "version": env!("CARGO_PKG_VERSION") } }
    }))
    .await
    .map_err(|err| CliError::pre_output(FallbackReason::TransportBroken, err))?;
    codex_wait_response(sess, init_id, STARTUP_TIMEOUT).await?;
    sess.send_json(&json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }))
        .await
        .map_err(|err| CliError::pre_output(FallbackReason::TransportBroken, err))?;

    let thread_id = sess.next_id();
    sess.send_json(&json!({
        "jsonrpc": "2.0",
        "id": thread_id,
        "method": "thread/start",
        "params": {
            "cwd": cwd.to_string_lossy(),
            "approvalPolicy": "never",
            "sandbox": "read-only",
            "serviceName": "sidekix",
        }
    }))
    .await
    .map_err(|err| CliError::pre_output(FallbackReason::TransportBroken, err))?;
    let res = codex_wait_response(sess, thread_id, STARTUP_TIMEOUT).await?;
    let id = res
        .pointer("/thread/id")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| {
            CliError::pre_output(
                FallbackReason::TransportBroken,
                "Codex app-server did not return a thread id.",
            )
        })?;
    sess.session_id = id;
    Ok(())
}

async fn codex_prompt_turn(
    sess: &mut WarmSession,
    prompt_text: &str,
    host: &dyn Host,
) -> Result<(), CliError> {
    let turn_id = sess.next_id();
    sess.send_json(&json!({
        "jsonrpc": "2.0",
        "id": turn_id,
        "method": "turn/start",
        "params": {
            "threadId": sess.session_id,
            "input": [{ "type": "text", "text": prompt_text }],
        }
    }))
    .await
    .map_err(|err| CliError::pre_output(FallbackReason::TransportBroken, err))?;

    let started = Instant::now();
    thinking_progress(host, started);
    let mut streamed_any_text = false;
    let mut acked = false;
    loop {
        let Some(line) = read_line_classified(sess, TURN_IDLE_TIMEOUT, streamed_any_text).await? else {
            return Err(exited_error(sess, streamed_any_text));
        };
        let Ok(msg) = serde_json::from_str::<Value>(line.trim()) else {
            continue;
        };
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        if !method.is_empty() && msg.get("id").is_some() {
            let reply = codex_decline_reply(&msg);
            let _ = sess.send_json(&reply).await;
            continue;
        }
        if method.is_empty() && msg.get("id").and_then(Value::as_u64) == Some(turn_id) {
            if let Some(err_obj) = msg.get("error") {
                let text = err_obj
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("Codex turn failed")
                    .to_string();
                if streamed_any_text {
                    return Err(CliError::non_fallback(text, true));
                }
                let reason = classify_failure_text(&text, FallbackReason::ProcessCrashed);
                return Err(CliError::pre_output(reason, text));
            }
            acked = true;
            continue;
        }
        match method {
            "item/agentMessage/delta" => {
                if let Some(delta) = msg.pointer("/params/delta").and_then(Value::as_str) {
                    if !delta.is_empty() {
                        streamed_any_text = true;
                        host.text(delta).map_err(|err| CliError::non_fallback(err, true))?;
                    }
                }
            }
            "item/reasoning/summaryTextDelta" | "item/reasoning/textDelta" => {
                thinking_progress(host, started);
            }
            "item/started" => {
                let kind = msg.pointer("/params/item/type").and_then(Value::as_str).unwrap_or("");
                if matches!(kind, "commandExecution" | "webSearch" | "mcpToolCall" | "fileChange") {
                    host.step(&format!("Codex: {kind}"));
                }
            }
            "error" => {
                let text = msg
                    .pointer("/params/error/message")
                    .or_else(|| msg.pointer("/params/message"))
                    .and_then(Value::as_str)
                    .unwrap_or("Codex reported an error")
                    .to_string();
                let will_retry = msg.pointer("/params/willRetry").and_then(Value::as_bool).unwrap_or(false);
                if !will_retry {
                    if streamed_any_text {
                        return Err(CliError::non_fallback(text, true));
                    }
                    let reason = classify_failure_text(&text, FallbackReason::ProcessCrashed);
                    return Err(CliError::pre_output(reason, text));
                }
            }
            "turn/completed" => {
                let status = msg.pointer("/params/turn/status").and_then(Value::as_str).unwrap_or("");
                if status == "failed" {
                    let text = msg
                        .pointer("/params/turn/error/message")
                        .and_then(Value::as_str)
                        .unwrap_or("Codex turn failed")
                        .to_string();
                    if streamed_any_text {
                        return Err(CliError::non_fallback(text, true));
                    }
                    let reason = classify_failure_text(&text, FallbackReason::ProcessCrashed);
                    return Err(CliError::pre_output(reason, text));
                }
                let _ = acked;
                return Ok(());
            }
            _ => {}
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

    // ---------------- Phase 2 tests ----------------

    #[test]
    fn phase2_flavor_resolution_and_custom_args() {
        assert_eq!(ProviderFlavor::from_id("grok"), Some(ProviderFlavor::Grok));
        assert_eq!(ProviderFlavor::from_id(" Claude "), Some(ProviderFlavor::Claude));
        assert_eq!(ProviderFlavor::from_id("codex"), Some(ProviderFlavor::Codex));
        assert_eq!(ProviderFlavor::from_id("gemini-cli"), Some(ProviderFlavor::Gemini));
        assert_eq!(ProviderFlavor::from_id("custom"), Some(ProviderFlavor::Custom));
        assert_eq!(ProviderFlavor::from_id("mystery"), None);
        assert_eq!(ProviderFlavor::ALL.len(), 5);

        assert_eq!(
            flavor_args(ProviderFlavor::Grok, ""),
            vec!["--no-auto-update", "--permission-mode", "default", "agent", "stdio"]
        );
        assert_eq!(flavor_args(ProviderFlavor::Gemini, ""), vec!["--acp"]);
        assert_eq!(flavor_args(ProviderFlavor::Codex, ""), vec!["app-server", "--listen", "stdio://"]);
        let claude = flavor_args(ProviderFlavor::Claude, "");
        assert!(claude.windows(2).any(|w| w == ["--output-format", "stream-json"]));
        assert!(claude.iter().any(|a| a == "--include-partial-messages"));

        assert_eq!(
            flavor_args(ProviderFlavor::Custom, "--acp --label \"my agent\" 'x y'"),
            vec!["--acp", "--label", "my agent", "x y"]
        );
        assert!(flavor_args(ProviderFlavor::Custom, "   ").is_empty());

        assert_eq!(ProviderFlavor::Claude.protocol(), WireProtocol::ClaudeStreamJson);
        assert_eq!(ProviderFlavor::Codex.protocol(), WireProtocol::CodexAppServer);
        assert_eq!(ProviderFlavor::Gemini.protocol(), WireProtocol::Acp);
        assert_eq!(ProviderFlavor::Custom.protocol(), WireProtocol::Acp);
        assert_eq!(ProviderFlavor::Grok.label(), "SuperGrok CLI");
        assert_eq!(ProviderFlavor::Claude.label(), "Claude Code");
    }

    #[test]
    fn phase2_per_provider_binary_overrides() {
        let mut settings = Settings::default();
        settings.cli_binary_path = "/phase1/grok".into();
        settings
            .cli_provider_paths
            .insert("claude".into(), "/opt/claude".into());
        assert_eq!(flavor_override_path(ProviderFlavor::Grok, &settings), "/phase1/grok");
        assert_eq!(flavor_override_path(ProviderFlavor::Claude, &settings), "/opt/claude");
        assert_eq!(flavor_override_path(ProviderFlavor::Codex, &settings), "");
        // Custom falls back to the Phase 1 binary path field when no per-provider path is set.
        assert_eq!(flavor_override_path(ProviderFlavor::Custom, &settings), "/phase1/grok");
        settings
            .cli_provider_paths
            .insert("grok".into(), "/new/grok".into());
        assert_eq!(flavor_override_path(ProviderFlavor::Grok, &settings), "/new/grok");
    }

    #[cfg(unix)]
    const MOCK_ACP: &str = r#"#!/usr/bin/env python3
import json, os, sys
for raw in sys.stdin:
    raw = raw.strip()
    if not raw: continue
    msg = json.loads(raw)
    method = msg.get("method")
    rpc_id = msg.get("id")
    if method == "initialize":
        print(json.dumps({"jsonrpc":"2.0","id":rpc_id,"result":{"protocolVersion":1}}), flush=True)
    elif method == "session/new":
        print(json.dumps({"jsonrpc":"2.0","id":rpc_id,"result":{"sessionId":"s"}}), flush=True)
    elif method == "session/prompt":
        text = "acp pid=%d|" % os.getpid()
        print(json.dumps({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":text}}}}), flush=True)
        print(json.dumps({"jsonrpc":"2.0","id":rpc_id,"result":{"stopReason":"end_turn"}}), flush=True)
"#;

    #[cfg(unix)]
    const MOCK_CLAUDE: &str = r#"#!/usr/bin/env python3
import json, os, sys
for raw in sys.stdin:
    raw = raw.strip()
    if not raw: continue
    msg = json.loads(raw)
    if msg.get("type") == "user":
        for piece in ["claude ", "pid=%d|" % os.getpid()]:
            print(json.dumps({"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":piece}}}), flush=True)
        print(json.dumps({"type":"result","subtype":"success","is_error":False,"result":"claude pid=%d|" % os.getpid()}), flush=True)
"#;

    #[cfg(unix)]
    const MOCK_CODEX: &str = r#"#!/usr/bin/env python3
import json, os, sys
for raw in sys.stdin:
    raw = raw.strip()
    if not raw: continue
    msg = json.loads(raw)
    method = msg.get("method")
    rpc_id = msg.get("id")
    if method == "initialize":
        print(json.dumps({"id":rpc_id,"result":{"userAgent":"mock"}}), flush=True)
    elif method == "thread/start":
        print(json.dumps({"id":rpc_id,"result":{"thread":{"id":"thr_1"}}}), flush=True)
    elif method == "turn/start":
        print(json.dumps({"id":rpc_id,"result":{"turn":{"id":"t"}}}), flush=True)
        print(json.dumps({"method":"item/agentMessage/delta","params":{"delta":"codex pid=%d|" % os.getpid()}}), flush=True)
        print(json.dumps({"method":"turn/completed","params":{"turn":{"id":"t","status":"completed"}}}), flush=True)
"#;

    #[cfg(unix)]
    fn cli_settings(flavor: &str, bin: &Path) -> Settings {
        let mut s = Settings {
            provider_mode: crate::settings::PROVIDER_SUBSCRIPTION_CLI.into(),
            subscription_cli_enabled: true,
            cli_idle_timeout_secs: 300,
            ..Settings::default()
        };
        if flavor == "grok" {
            s.cli_binary_path = bin.to_string_lossy().to_string();
        } else {
            s.cli_provider_paths
                .insert(flavor.into(), bin.to_string_lossy().to_string());
        }
        s.cli_provider = flavor.into();
        s.normalized()
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn phase2_pool_keeps_separate_warm_pids_per_flavor_and_cleans_up() {
        let host = RecordingHost::new("pool-isolation");
        let grok = write_mock_acp_script(&host.workspace, "mock-grok", MOCK_ACP);
        let gemini = write_mock_acp_script(&host.workspace, "mock-gemini", MOCK_ACP);
        let claude = write_mock_acp_script(&host.workspace, "mock-claude", MOCK_CLAUDE);
        let codex = write_mock_acp_script(&host.workspace, "mock-codex", MOCK_CODEX);
        let manager = Arc::new(WarmAcpManager::new());

        let g = cli_settings("grok", &grok);
        let m = cli_settings("gemini", &gemini);
        let c = cli_settings("claude", &claude);
        let x = cli_settings("codex", &codex);

        manager.ask(&host, &g, &one_user_turn("hi"), false, &[]).await.expect("grok 1");
        let grok_pid = manager.warm_pid_for(ProviderFlavor::Grok).expect("grok warm");
        manager.ask(&host, &c, &one_user_turn("hi"), false, &[]).await.expect("claude 1");
        let claude_pid = manager.warm_pid_for(ProviderFlavor::Claude).expect("claude warm");
        manager.ask(&host, &x, &one_user_turn("hi"), false, &[]).await.expect("codex 1");
        let codex_pid = manager.warm_pid_for(ProviderFlavor::Codex).expect("codex warm");
        manager.ask(&host, &m, &one_user_turn("hi"), false, &[]).await.expect("gemini 1");
        let gemini_pid = manager.warm_pid_for(ProviderFlavor::Gemini).expect("gemini warm");

        // Switching providers did not kill the earlier sessions.
        assert_eq!(manager.warm_pid_for(ProviderFlavor::Grok), Some(grok_pid));
        assert_eq!(manager.warm_pid_for(ProviderFlavor::Claude), Some(claude_pid));
        assert_eq!(manager.warm_pid_for(ProviderFlavor::Codex), Some(codex_pid));
        let pids: std::collections::HashSet<u32> = [grok_pid, claude_pid, codex_pid, gemini_pid].into_iter().collect();
        assert_eq!(pids.len(), 4, "each flavor gets its own warm process");
        assert_eq!(manager.warm_snapshot().len(), 4);

        // Second turns reuse each flavor's own warm PID.
        manager.ask(&host, &g, &one_user_turn("again"), false, &[]).await.expect("grok 2");
        manager.ask(&host, &c, &one_user_turn("again"), false, &[]).await.expect("claude 2");
        assert_eq!(manager.warm_pid_for(ProviderFlavor::Grok), Some(grok_pid));
        assert_eq!(manager.warm_pid_for(ProviderFlavor::Claude), Some(claude_pid));

        let text = host.joined_text();
        assert_eq!(text.matches(&format!("acp pid={grok_pid}|")).count(), 2);
        assert_eq!(text.matches(&format!("claude pid={claude_pid}|")).count(), 2, "claude stream-json deltas stream once, result not duplicated");
        assert!(text.contains(&format!("codex pid={codex_pid}|")));
        assert!(text.contains(&format!("acp pid={gemini_pid}|")));

        // Restarting one provider leaves the others warm.
        manager.shutdown_flavor(ProviderFlavor::Claude).await;
        assert_eq!(manager.warm_pid_for(ProviderFlavor::Claude), None);
        assert_eq!(manager.warm_pid_for(ProviderFlavor::Grok), Some(grok_pid));

        manager.shutdown().await;
        assert!(manager.warm_snapshot().is_empty());
        assert!(!manager.warm_meta().0);
        for pid in [grok_pid, codex_pid, gemini_pid] {
            // Give the OS a moment to reap, then confirm the process is gone.
            tokio::time::sleep(Duration::from_millis(100)).await;
            let alive = std::process::Command::new("kill")
                .args(["-0", &pid.to_string()])
                .stderr(Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            assert!(!alive, "warm pid {pid} should be cleaned up");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn phase2_custom_acp_uses_custom_args_and_falls_back_when_missing() {
        let host = RecordingHost::new("custom-acp");
        let args_file = host.workspace.join("args.txt");
        let script = format!(
            r#"#!/usr/bin/env python3
import json, sys
open({args_file:?}, "w").write(" ".join(sys.argv[1:]))
for raw in sys.stdin:
    msg = json.loads(raw)
    method = msg.get("method")
    rpc_id = msg.get("id")
    if method == "initialize":
        print(json.dumps({{"jsonrpc":"2.0","id":rpc_id,"result":{{"protocolVersion":1}}}}), flush=True)
    elif method == "session/new":
        print(json.dumps({{"jsonrpc":"2.0","id":rpc_id,"result":{{"sessionId":"c"}}}}), flush=True)
    elif method == "session/prompt":
        print(json.dumps({{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"c","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"custom ok"}}}}}}}}), flush=True)
        print(json.dumps({{"jsonrpc":"2.0","id":rpc_id,"result":{{"stopReason":"end_turn"}}}}), flush=True)
"#,
            args_file = args_file.to_string_lossy()
        );
        let bin = write_mock_acp_script(&host.workspace, "mock-custom", &script);
        let mut s = cli_settings("custom", &bin);
        s.cli_custom_args = "--acp \"sidekix mode\"".into();
        let manager = Arc::new(WarmAcpManager::new());
        manager.ask(&host, &s, &one_user_turn("hi"), false, &[]).await.expect("custom ok");
        assert_eq!(host.joined_text(), "custom ok");
        assert_eq!(std::fs::read_to_string(&args_file).unwrap(), "--acp sidekix mode");
        manager.shutdown().await;

        let mut missing = s.clone();
        missing.cli_provider_paths.insert("custom".into(), "/nonexistent/custom-acp".into());
        missing.api_key = "xai-key".into();
        let fell_back = Arc::new(AtomicBool::new(false));
        let fb = Arc::clone(&fell_back);
        execute_with_fallback(
            &manager,
            &host,
            &missing,
            one_user_turn("hi"),
            false,
            vec![],
            |_| {},
            move |_, _| async move {
                fb.store(true, Ordering::SeqCst);
                Ok(())
            },
        )
        .await
        .expect("fallback ok");
        assert!(fell_back.load(Ordering::SeqCst));
    }


    #[test]
    fn cooldown_tracker_orders_chain_skips_cooling_and_probes_primary_after_expiry() {
        use crate::settings::BackupModelSlot;
        let mut tracker = SlotCooldownTracker::default();
        let t0 = Instant::now();
        let primary = BackupModelSlot { provider: "grok".into(), model: "".into() };
        let backups = vec![
            BackupModelSlot { provider: "claude".into(), model: "".into() },
            BackupModelSlot { provider: "api_key".into(), model: "grok-4.7".into() },
        ];

        let order0 = tracker.select_candidates(primary.clone(), &backups, true, t0);
        assert_eq!(order0.len(), 3);
        assert_eq!(order0[0].provider, "grok");
        assert_eq!(order0[1].provider, "claude");
        assert_eq!(order0[2].provider, "api_key");

        let cd = tracker.record_failure(
            &SlotCooldownTracker::slot_key("grok", ""),
            FallbackReason::RateOrQuotaLimited,
            t0,
        );
        assert_eq!(cd, Duration::from_secs(180));
        let order1 = tracker.select_candidates(primary.clone(), &backups, true, t0 + Duration::from_secs(30));
        assert_eq!(order1.len(), 2);
        assert_eq!(order1[0].provider, "claude");
        assert_eq!(order1[1].provider, "api_key");

        let order2 = tracker.select_candidates(primary.clone(), &backups, true, t0 + Duration::from_secs(200));
        assert_eq!(order2[0].provider, "grok");

        let order3 = tracker.select_candidates(primary.clone(), &backups, false, t0 + Duration::from_secs(200));
        assert_eq!(order3[0].provider, "claude");
        assert_eq!(order3.last().unwrap().provider, "grok");

        tracker.record_success(&SlotCooldownTracker::slot_key("grok", ""));
        assert!(tracker.remaining(&SlotCooldownTracker::slot_key("grok", ""), t0 + Duration::from_secs(10)).is_none());
    }

    #[test]
    fn warm_manager_generation_bumps_monotonically() {
        let mgr = WarmAcpManager::new();
        assert_eq!(mgr.current_generation(), 1);
        assert_eq!(mgr.bump_generation(), 2);
        assert_eq!(mgr.current_generation(), 2);
        assert_eq!(mgr.bump_generation(), 3);
    }
}
