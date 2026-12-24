//! v0.8.23: Grok's own tools, run by Sidekix when Grok calls them through xAI function calling.
//!
//! One registry (`TOOLS`) holds each tool's name, description and JSON parameters; `run` does the
//! work. New tools (apps, web, commands) slot in by adding a spec and a match arm.
//!
//! Files and permissions:
//! - The workspace is `Documents\Sidekix` (made if missing). A relative path means "in the workspace".
//! - Reading is free for files in the chat's context, inside the workspace, inside folders the user
//!   chose "Always allow" for, and files Grok wrote. Writing a new file is free in the workspace
//!   and always-allowed folders.
//! - Anything else asks first with an Allow / Deny card in the chat: reading elsewhere, writing
//!   outside the workspace, and overwriting any existing file (unless its folder is always
//!   allowed). Deny goes back to Grok as a "denied" result.
//! - There is no delete tool. Paths are resolved to real paths (symlinks and `..` included)
//!   before any check, so a path can't climb out of an allowed folder.

use std::collections::HashMap;
use std::future::Future;
use std::path::{Component, Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};

use crate::files;
use crate::perms::{add_allowed, load_permissions, Permissions, ReadRule, ReplaceRule, WriteRule};

/// What the user answered on a permission card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Allow,
    Always,
    Deny,
}

/// A permission card: what Grok wants to do, to which path.
#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Ask {
    /// "read", "write" or "overwrite"; v0.8.26: "mcp" for a connector tool.
    pub action: &'static str,
    pub tool: String,
    pub path: String,
    /// The folder "Always allow this folder" would cover. Empty: not offered (a drive root).
    pub folder: String,
    /// v0.8.26, connector tools: the server's name and the call's arguments (pretty JSON).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub server: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub args: String,
}

/// A file Grok wrote: it becomes an Output card in the chat's tray.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutputDoc {
    pub name: String,
    pub path: String,
    pub size: u64,
    pub preview: String,
}

/// A file in the chat's Context tray, sent along with each request.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextFile {
    pub name: String,
    pub path: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub kind: String,
}

pub type Pending<'a> = Pin<Box<dyn Future<Output = Decision> + Send + 'a>>;

/// Where a Grok request reports to: the chat window, or a test.
pub trait Host: Send + Sync {
    fn text(&self, text: &str) -> Result<(), String>;
    /// Flush any buffered/held-back streaming text (called on stream finish, tool call, or error).
    fn flush_text(&self) {}
    fn status(&self, text: &str);
    fn step(&self, label: &str);
    fn sources(&self, sources: Value);
    fn output(&self, doc: OutputDoc);
    /// Live preview/scratchpad card payload pushed to the chat panel.
    fn preview(&self, _payload: Value) {}
    fn ask(&self, ask: Ask) -> Pending<'_>;
    fn config_dir(&self) -> PathBuf;
    fn workspace(&self) -> PathBuf;
    /// v0.9.5.2: the chat request this belongs to (0 when unknown), for playbook / learned-allow memory.
    fn request_id(&self) -> u32 {
        0
    }
    fn log(&self, text: &str);
    /// v0.8.24: record one tool action for Settings > Permissions > Recent activity.
    fn activity(&self, _entry: Activity) {}
    /// v0.9.6: a live heartbeat from the model call (phase, elapsed, idle), so the chat can tell
    /// "still thinking" from "stuck".
    fn progress(&self, _progress: Value) {}
    /// Temporarily lower any Sidekix always-on-top windows overlapping `frame` during
    /// `window_act`, returning a guard that restores them when dropped.
    fn lower_for_control(&self, _frame: (i32, i32, i32, i32)) -> Box<dyn Send> {
        Box::new(())
    }
}

/// One line in Recent activity.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Activity {
    /// Milliseconds since 1970 (UTC); the page shows it in local time.
    pub at: u64,
    /// read, write, overwrite, list, search, open_url, open_app.
    pub action: String,
    pub tool: String,
    pub path: String,
    /// allowed, asked_allowed, denied, error, off (think rounds: ok, timeout, error).
    pub result: String,
    /// v0.9.6: how long the tool call (or the model's think round) took, in milliseconds.
    /// Optional so logs written before 0.9.6 still load.
    #[serde(rename = "duration_ms", alias = "durationMs", default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
}

/// Milliseconds since the start, for Activity::duration_ms.
pub(crate) fn ms_since(started: std::time::Instant) -> Option<u64> {
    Some(started.elapsed().as_millis() as u64)
}

pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

// ---------------------------------------------------------------- the registry

pub struct ToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub parameters: fn() -> Value,
}

pub const TOOLS: &[ToolSpec] = &[
    ToolSpec {
        name: "read_file",
        description: "Read a file on the user's PC: text and code files, .docx and .pdf (their text). Long files come back in pieces of lines; use offset to read on. A relative path is in Sidekix's workspace.",
        parameters: || json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Full path, or a path relative to the workspace" },
                "offset": { "type": "integer", "description": "First line to read, from 1 (default 1)" },
                "limit": { "type": "integer", "description": "How many lines (default 2000, at most 5000)" }
            },
            "required": ["path"]
        }),
    },
    ToolSpec {
        name: "write_file",
        description: "Create a text file on the user's PC (any text: .txt, .md, .csv, .json, code). Parent folders are made. A relative path is in Sidekix's workspace, where writing needs no permission. If the file exists, this fails unless overwrite is true, and overwriting asks the user first.",
        parameters: || json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Full path, or a path relative to the workspace" },
                "content": { "type": "string", "description": "The whole file content" },
                "overwrite": { "type": "boolean", "description": "Replace an existing file (asks the user)" }
            },
            "required": ["path", "content"]
        }),
    },
    ToolSpec {
        name: "list_dir",
        description: "List a folder: subfolders first, then files with sizes. No path means the workspace.",
        parameters: || json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Folder path; empty for the workspace" }
            }
        }),
    },
    ToolSpec {
        name: "search_files",
        description: "Find files under a folder (default the workspace) whose name contains the query, and lines inside text files that contain it. Results are capped.",
        parameters: || json!({
            "type": "object",
            "properties": {
                "query": { "type": "string", "description": "Words to look for (not case sensitive)" },
                "folder": { "type": "string", "description": "Folder to search; empty for the workspace" }
            },
            "required": ["query"]
        }),
    },
    ToolSpec {
        name: "open_url",
        description: "Open an http or https page in the user's own default browser. Use this ONLY when the user explicitly asks to open a page in their own, normal or default browser. For every other request to open, pull up, go to or look at a website, use the Playwright browser connector's browser_navigate instead, so the page opens in the Edge window you can see and read.",
        parameters: || json!({
            "type": "object",
            "properties": { "url": { "type": "string", "description": "The http or https address" } },
            "required": ["url"]
        }),
    },
    ToolSpec {
        name: "open_app",
        description: "Launch an installed Windows app by its Start Menu name, such as QuickBooks, Outlook, or Excel.",
        parameters: || json!({
            "type": "object",
            "properties": { "name": { "type": "string", "description": "The app name" } },
            "required": ["name"]
        }),
    },
    // v0.9.6: the window engagement skill (engage.rs).
    ToolSpec {
        name: crate::engage::LOOK,
        description: crate::engage::LOOK_DESCRIPTION,
        parameters: crate::engage::look_parameters,
    },
    ToolSpec {
        name: crate::engage::ACT,
        description: crate::engage::ACT_DESCRIPTION,
        parameters: crate::engage::act_parameters,
    },
    // Universal Context Control: OS Accessibility UI tree, structured UI actions, and live preview cards.
    ToolSpec {
        name: crate::ui_tree::INSPECT_TOOL,
        description: crate::ui_tree::INSPECT_DESCRIPTION,
        parameters: crate::ui_tree::inspect_parameters,
    },
    ToolSpec {
        name: crate::ui_tree::ACT_TOOL,
        description: crate::ui_tree::ACT_DESCRIPTION,
        parameters: crate::ui_tree::act_parameters,
    },
    ToolSpec {
        name: crate::ui_tree::PREVIEW_TOOL,
        description: crate::ui_tree::PREVIEW_DESCRIPTION,
        parameters: crate::ui_tree::preview_parameters,
    },
    ToolSpec {
        name: crate::cdp::WEB_LOOK,
        description: crate::cdp::WEB_LOOK_DESCRIPTION,
        parameters: crate::cdp::web_look_parameters,
    },
    ToolSpec {
        name: crate::cdp::WEB_CLICK,
        description: crate::cdp::WEB_CLICK_DESCRIPTION,
        parameters: crate::cdp::web_click_parameters,
    },
    ToolSpec {
        name: crate::cdp::WEB_DRAG,
        description: crate::cdp::WEB_DRAG_DESCRIPTION,
        parameters: crate::cdp::web_drag_parameters,
    },
    ToolSpec {
        name: crate::cdp::WEB_KEY_HOLD,
        description: crate::cdp::WEB_KEY_HOLD_DESCRIPTION,
        parameters: crate::cdp::web_key_hold_parameters,
    },
    ToolSpec {
        name: crate::cdp::WEB_TYPE,
        description: crate::cdp::WEB_TYPE_DESCRIPTION,
        parameters: crate::cdp::web_type_parameters,
    },
    ToolSpec {
        name: crate::cdp::WEB_EVAL,
        description: crate::cdp::WEB_EVAL_DESCRIPTION,
        parameters: crate::cdp::web_eval_parameters,
    },
];

/// The function tools in the Responses API shape.
pub fn definitions() -> Vec<Value> {
    definitions_for(&Permissions::default())
}

/// The tools Grok is offered: all but the ones switched off in Settings > Permissions.
pub fn definitions_for(perms: &Permissions) -> Vec<Value> {
    TOOLS
        .iter()
        .filter(|spec| !perms.tool_off(spec.name))
        .map(|spec| json!({
            "type": "function",
            "name": spec.name,
            "description": spec.description,
            "parameters": (spec.parameters)(),
        }))
        .collect()
}

/// One request's view: who to report to, and the real paths of its context files.
pub struct ToolCtx<'a> {
    pub host: &'a dyn Host,
    pub workspace: PathBuf,
    pub context: Vec<PathBuf>,
    /// v0.8.24: Settings > Permissions, re-read before each tool call.
    pub perms: std::sync::Mutex<Permissions>,
    /// How the last permission check went (for Recent activity).
    verdict: Mutex<Option<&'static str>>,
    /// write_file found the file already there.
    existed: Mutex<bool>,
    /// v0.9.6: windows the user allowed window_act in during this request.
    pub(crate) engaged: Mutex<Vec<isize>>,
    /// v0.9.6: pictures a tool took (mime, base64) for the next round, so Grok can see them.
    pub(crate) pictures: Mutex<Vec<(String, String)>>,
}

impl<'a> ToolCtx<'a> {
    pub fn new(host: &'a dyn Host, context: &[ContextFile]) -> Self {
        let raw = host.workspace();
        let _ = std::fs::create_dir_all(&raw);
        let workspace = std::fs::canonicalize(&raw).unwrap_or(raw);
        let context = context
            .iter()
            .filter_map(|file| std::fs::canonicalize(&file.path).ok())
            .collect();
        let perms = load_permissions(&host.config_dir());
        ToolCtx { host, workspace, context, perms: std::sync::Mutex::new(perms), verdict: Mutex::default(), existed: Mutex::new(false), engaged: Mutex::default(), pictures: Mutex::default() }
    }

    fn verdict(&self, word: &'static str) {
        *self.verdict.lock().unwrap() = Some(word);
    }
}

/// Run one tool call. Always returns text for Grok: the result, "error: ..." or "denied: ...".
pub async fn run(ctx: &ToolCtx<'_>, name: &str, arguments: &str) -> String {
    let started = std::time::Instant::now();
    let args: Value = serde_json::from_str(arguments).unwrap_or(Value::Null);
    let text = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or("").to_string();
    *ctx.verdict.lock().unwrap() = None;
    let known = TOOLS.iter().any(|spec| spec.name == name);
    *ctx.perms.lock().unwrap() = load_permissions(&ctx.host.config_dir());
    let result = if known && ctx.perms.lock().unwrap().tool_off(name) {
        *ctx.verdict.lock().unwrap() = Some("off");
        Err(format!("The {name} tool is turned off in Sidekix's Settings > Permissions."))
    } else {
        match name {
        "read_file" => read_file(ctx, &text("path"), args.get("offset").and_then(Value::as_u64), args.get("limit").and_then(Value::as_u64)).await,
        "write_file" => write_file(ctx, &text("path"), &text("content"), args.get("overwrite").and_then(Value::as_bool).unwrap_or(false)).await,
        "list_dir" => list_dir(ctx, &text("path")).await,
        "search_files" => search_files(ctx, &text("query"), &text("folder")).await,
        "open_url" => {
            ctx.host.step("Opening a page");
            let out = crate::apps::open_url(&text("url")).unwrap_or_else(|err| err);
            ctx.host.status(&out);
            Ok(out)
        }
        "open_app" => {
            ctx.host.step(&format!("Opening {}", short(&text("name"))));
            let out = crate::apps::open_app(&text("name")).unwrap_or_else(|err| err);
            ctx.host.status(&out);
            Ok(out)
        }
        crate::engage::LOOK => crate::engage::look(ctx, &args).await,
        crate::engage::ACT => crate::engage::act(ctx, &args).await,
        crate::ui_tree::INSPECT_TOOL => crate::ui_tree::inspect_window_ui(ctx, &args).await,
        crate::ui_tree::ACT_TOOL => crate::ui_tree::act_on_ui_element(ctx, &args).await,
        crate::ui_tree::PREVIEW_TOOL => crate::ui_tree::present_preview(ctx, &args).await,
        crate::cdp::WEB_LOOK => crate::cdp::web_look(ctx, &args).await,
        crate::cdp::WEB_CLICK => crate::cdp::web_click(ctx, &args).await,
        crate::cdp::WEB_DRAG => crate::cdp::web_drag(ctx, &args).await,
        crate::cdp::WEB_KEY_HOLD => crate::cdp::web_key_hold(ctx, &args).await,
        crate::cdp::WEB_TYPE => crate::cdp::web_type(ctx, &args).await,
        crate::cdp::WEB_EVAL => crate::cdp::web_eval(ctx, &args).await,
        _ => Err(format!("Sidekix does not have a tool named {name}.")),
        }
    };
    // v0.9.5.5: playbook memory records open_url as a navigation step.
    if name == "open_url" {
        let mut nav = serde_json::Map::new();
        nav.insert("url".into(), Value::String(text("url")));
        let ok = matches!(&result, Ok(out) if !out.starts_with("error") && !out.starts_with("denied"));
        crate::playbook::on_connector(ctx.host.request_id(), "open_url", &nav, result.as_deref().unwrap_or(""), ok);
    }
    let summary = match &result {
        Ok(_) => "ok".to_string(),
        Err(err) => err.chars().take(160).collect(),
    };
    let target = ["path", "folder", "url", "name", "window"].iter().map(|k| text(k)).find(|v| !v.is_empty()).unwrap_or_default();
    // v0.8.27: the log gets a file name or a web host, never a full path or a whole URL.
    let shown = if target.starts_with("http://") || target.starts_with("https://") {
        target.split('/').nth(2).unwrap_or("").to_string()
    } else {
        crate::diag::scrub_paths(&target)
    };
    let took = ms_since(started);
    ctx.host.log(&format!("tool: {name} {shown} -> {summary} ({} ms)", took.unwrap_or(0)));
    if known {
        let denied = result.as_ref().err().is_some_and(|e| e.starts_with("denied:"));
        let result_word = match (*ctx.verdict.lock().unwrap(), &result) {
            (Some("off"), _) => "off",
            _ if denied => "denied",
            (_, Err(_)) => "error",
            (Some(word), Ok(_)) => word,
            (None, Ok(_)) => "allowed",
        };
        let action = match name {
            "read_file" => "read",
            "write_file" => if args.get("overwrite").and_then(Value::as_bool).unwrap_or(false) && *ctx.existed.lock().unwrap() { "overwrite" } else { "write" },
            "list_dir" => "list",
            "search_files" => "search",
            crate::engage::LOOK => "look",
            crate::engage::ACT => "window",
            other => other,
        };
        ctx.host.activity(Activity { at: now_ms(), action: action.to_string(), tool: name.to_string(), path: target, result: result_word.to_string(), duration_ms: took });
    }
    result.unwrap_or_else(|err| if err.starts_with("denied:") { err } else { format!("error: {err}") })
}

// ---------------------------------------------------------------- paths and permissions

fn short(text: &str) -> String {
    let t: String = text.chars().take(40).collect();
    if text.chars().count() > 40 { format!("{t}…") } else { t }
}

fn name_of(path: &Path) -> String {
    path.file_name().and_then(|n| n.to_str()).map(str::to_string).unwrap_or_else(|| files::plain(path))
}

/// `%USERPROFILE%\x`, `~\x` and the like, expanded.
fn expand(raw: &str) -> String {
    let mut text = raw.trim().trim_matches('"').to_string();
    if let Some(rest) = text.strip_prefix('~') {
        if let Ok(home) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
            text = format!("{home}{rest}");
        }
    }
    while let Some(start) = text.find('%') {
        let Some(len) = text[start + 1..].find('%') else { break };
        let var = &text[start + 1..start + 1 + len];
        match std::env::var(var) {
            Ok(value) if !var.is_empty() => text.replace_range(start..start + len + 2, &value),
            _ => break,
        }
    }
    text
}

/// A path as a real absolute path. Relative paths are in the workspace. The part that exists is
/// resolved by the OS (symlinks, `..`); the part that doesn't may not contain `..` or `.`.
pub fn resolve(workspace: &Path, raw: &str) -> Result<PathBuf, String> {
    let text = expand(raw);
    if text.is_empty() {
        return Ok(workspace.to_path_buf());
    }
    let given = PathBuf::from(&text);
    let full = if given.is_absolute() { given } else { workspace.join(given) };
    let mut existing = full.clone();
    let mut rest: Vec<std::ffi::OsString> = Vec::new();
    while !existing.exists() {
        match existing.components().next_back() {
            Some(Component::Normal(part)) => {
                rest.push(part.to_os_string());
                existing.pop();
            }
            _ => return Err(format!("{text} is not a usable path.")),
        }
    }
    let mut out = std::fs::canonicalize(&existing).map_err(|err| format!("Could not open {text}: {err}"))?;
    for part in rest.iter().rev() {
        out.push(part);
    }
    Ok(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Read,
    Write,
    Overwrite,
}

fn load_list(dir: &Path, file: &str) -> Vec<PathBuf> {
    std::fs::read_to_string(dir.join(file))
        .ok()
        .and_then(|text| serde_json::from_str::<Vec<String>>(&text).ok())
        .unwrap_or_default()
        .into_iter()
        .map(PathBuf::from)
        .collect()
}

fn add_to_list(dir: &Path, file: &str, path: &Path, cap: usize) {
    let mut list = load_list(dir, file);
    if list.iter().any(|have| have == path) {
        return;
    }
    list.push(path.to_path_buf());
    if list.len() > cap {
        let extra = list.len() - cap;
        list.drain(0..extra);
    }
    let text: Vec<String> = list.iter().map(|p| p.display().to_string()).collect();
    let _ = std::fs::create_dir_all(dir);
    let _ = std::fs::write(dir.join(file), serde_json::to_string_pretty(&text).unwrap_or_default());
}

pub(crate) const ALLOWED: &str = "allowed_folders.json";
const WRITTEN: &str = "written_files.json";

/// Is this a drive root (C:\) or similar, too broad to "always allow"?
pub(crate) fn too_broad(folder: &Path) -> bool {
    folder.components().filter(|c| matches!(c, Component::Normal(_))).count() < 2
}

/// What to do with an access that isn't free.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gate {
    Free,
    Ask,
    Never,
}

/// Settings > Permissions rules applied on top of the free places.
pub fn gate(ctx: &ToolCtx<'_>, access: Access, path: &Path) -> Gate {
    let fresh = load_permissions(&ctx.host.config_dir());
    let allowed = fresh.allowed();
    let in_allowed = allowed.iter().any(|root| path.starts_with(root));
    let in_workspace = path.starts_with(&ctx.workspace);
    match access {
        Access::Read => {
            let free = ctx.context.iter().any(|file| file == path)
                || in_workspace
                || in_allowed
                || load_list(&ctx.host.config_dir(), WRITTEN).iter().any(|file| file == path);
            match (free, fresh.read_outside) {
                (true, _) | (false, ReadRule::Allow) => Gate::Free,
                (false, ReadRule::Ask) => Gate::Ask,
                (false, ReadRule::Never) => Gate::Never,
            }
        }
        Access::Write => match (in_workspace || in_allowed, fresh.write_outside) {
            (true, _) => Gate::Free,
            (false, WriteRule::Ask) => Gate::Ask,
            (false, WriteRule::Never) => Gate::Never,
        },
        Access::Overwrite => match (in_allowed, in_workspace, fresh.replace) {
            (true, _, _) | (false, true, ReplaceRule::WorkspaceOnly) => Gate::Free,
            (false, false, ReplaceRule::WorkspaceOnly) => Gate::Never,
            _ => Gate::Ask,
        },
    }
}

/// Kept for the v0.8.23 tests: free without asking?
pub fn is_free(ctx: &ToolCtx<'_>, access: Access, path: &Path) -> bool {
    gate(ctx, access, path) == Gate::Free
}

/// Allow, ask or refuse. Ok: go ahead. Err: the "denied: ..." text for Grok.
pub async fn permit(ctx: &ToolCtx<'_>, access: Access, path: &Path, tool: &str) -> Result<(), String> {
    let action = match access {
        Access::Read => "read",
        Access::Write => "write",
        Access::Overwrite => "overwrite",
    };
    match gate(ctx, access, path) {
        Gate::Free => {
            ctx.verdict("allowed");
            return Ok(());
        }
        Gate::Never => {
            ctx.verdict("denied");
            let why = if access == Access::Overwrite {
                "Settings > Permissions only allows replacing files inside the workspace and always-allowed folders"
            } else {
                "Settings > Permissions says never"
            };
            return Err(format!("denied: Sidekix may not {action} {} ({why}). Don't try again unless the user changes that.", files::plain(path)));
        }
        Gate::Ask => {}
    }
    let folder = if access == Access::Read && path.is_dir() { path.to_path_buf() } else { path.parent().map(Path::to_path_buf).unwrap_or_default() };
    let ask = Ask {
        action,
        tool: tool.to_string(),
        path: files::plain(path),
        folder: if too_broad(&folder) { String::new() } else { files::plain(&folder) },
        ..Ask::default()
    };
    ctx.host.step(&format!("Waiting for you to allow {action} {}", short(&name_of(path))));
    match ctx.host.ask(ask).await {
        Decision::Allow => {
            ctx.verdict("asked_allowed");
            Ok(())
        }
        Decision::Always => {
            ctx.verdict("asked_allowed");
            if !too_broad(&folder) {
                add_allowed(&ctx.host.config_dir(), &folder);
            }
            Ok(())
        }
        Decision::Deny => {
            ctx.verdict("denied");
            Err(format!("denied: The user did not allow Sidekix to {action} {}. Don't try again unless the user asks.", files::plain(path)))
        }
    }
}

/// Output cards may open files Grok wrote (v0.8.23): in the workspace, an always-allowed
/// folder, or a file Sidekix recorded writing.
pub fn is_known_output(app: &AppHandle, path: &Path) -> bool {
    let Ok(dir) = app.path().app_config_dir() else { return false };
    let workspace = std::fs::canonicalize(workspace_dir(app)).ok();
    workspace.is_some_and(|w| path.starts_with(w))
        || load_permissions(&dir).allowed().iter().any(|root| path.starts_with(root))
        || load_list(&dir, WRITTEN).iter().any(|file| file == path)
}

/// The workspace: the folder chosen in Settings > Permissions, else `Documents\Sidekix`. Made if missing.
pub fn workspace_dir(app: &AppHandle) -> PathBuf {
    if let Ok(dir) = app.path().app_config_dir() {
        if let Some(custom) = load_permissions(&dir).workspace.filter(|w| !w.trim().is_empty()) {
            let path = PathBuf::from(custom);
            if path.is_dir() && !too_broad(&path) {
                return path;
            }
        }
    }
    default_workspace_dir(app)
}

pub(crate) fn default_workspace_dir(app: &AppHandle) -> PathBuf {
    let docs = app
        .path()
        .document_dir()
        .ok()
        .or_else(|| std::env::var("USERPROFILE").ok().map(|home| PathBuf::from(home).join("Documents")))
        .unwrap_or_else(std::env::temp_dir);
    let dir = docs.join("Sidekix");
    let legacy = docs.join("Kibo");
    if !dir.exists() && legacy.is_dir() {
        // Workspace made before the rename: keep the user's files where they are.
        return legacy;
    }
    let _ = std::fs::create_dir_all(&dir);
    dir
}

// ---------------------------------------------------------------- the tools

const READ_CHAR_CAP: usize = 40_000;
const WRITE_CAP: usize = 5_000_000;

async fn read_file(ctx: &ToolCtx<'_>, raw: &str, offset: Option<u64>, limit: Option<u64>) -> Result<String, String> {
    if raw.trim().is_empty() {
        return Err("read_file needs a path.".into());
    }
    let path = resolve(&ctx.workspace, raw)?;
    if !path.exists() {
        return Err(format!("There is no file at {}.", files::plain(&path)));
    }
    if path.is_dir() {
        return Err(format!("{} is a folder. Use list_dir.", files::plain(&path)));
    }
    permit(ctx, Access::Read, &path, "read_file").await?;
    ctx.host.step(&format!("Reading {}", short(&name_of(&path))));
    let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    if size > files::MAX_READ {
        return Err(format!("{} is over 25 MB, too big to read.", name_of(&path)));
    }
    let bytes = std::fs::read(&path).map_err(|err| format!("Could not read {}: {err}", name_of(&path)))?;
    let text = files::extract_text(&files::ext_of(&path), &bytes).map_err(|note| format!("{}: {note}.", name_of(&path)))?;
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let total = lines.len().max(1);
    let first = offset.unwrap_or(1).max(1) as usize;
    let count = limit.unwrap_or(2000).clamp(1, 5000) as usize;
    if first > total {
        return Ok(format!("{} has {total} lines; nothing at line {first}.", files::plain(&path)));
    }
    let mut body = String::new();
    let mut last = first - 1;
    for line in lines.iter().skip(first - 1).take(count) {
        if body.len() + line.len() > READ_CHAR_CAP && !body.is_empty() {
            break;
        }
        body.push_str(line);
        last += 1;
    }
    let mut out = format!("File: {} ({size} bytes, lines {first}-{last} of {total})\n----\n{body}", files::plain(&path));
    if last < total {
        out.push_str(&format!("\n----\n[More: call read_file with offset {}]", last + 1));
    }
    Ok(out)
}

async fn write_file(ctx: &ToolCtx<'_>, raw: &str, content: &str, overwrite: bool) -> Result<String, String> {
    if raw.trim().is_empty() {
        return Err("write_file needs a path.".into());
    }
    if content.len() > WRITE_CAP {
        return Err("That content is over 5 MB, too big to write.".into());
    }
    let path = resolve(&ctx.workspace, raw)?;
    if path.is_dir() {
        return Err(format!("{} is a folder; give a file name.", files::plain(&path)));
    }
    let exists = path.exists();
    *ctx.existed.lock().unwrap() = exists;
    if exists && !overwrite {
        return Err(format!(
            "{} already exists. Pick another name, or call write_file again with overwrite: true to replace it (Sidekix will ask the user).",
            files::plain(&path)
        ));
    }
    permit(ctx, if exists { Access::Overwrite } else { Access::Write }, &path, "write_file").await?;
    ctx.host.step(&format!("Writing {}", short(&name_of(&path))));
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|err| format!("Could not make the folder: {err}"))?;
    }
    std::fs::write(&path, content.as_bytes()).map_err(|err| format!("Could not write {}: {err}", name_of(&path)))?;
    let real = std::fs::canonicalize(&path).unwrap_or(path.clone());
    add_to_list(&ctx.host.config_dir(), WRITTEN, &real, 500);
    ctx.host.output(OutputDoc {
        name: name_of(&real),
        path: files::plain(&real),
        size: content.len() as u64,
        preview: content.chars().take(2000).collect(),
    });
    Ok(format!("Wrote {} bytes to {}.", content.len(), files::plain(&real)))
}

async fn list_dir(ctx: &ToolCtx<'_>, raw: &str) -> Result<String, String> {
    let path = resolve(&ctx.workspace, raw)?;
    if !path.is_dir() {
        return Err(format!("{} is not a folder.", files::plain(&path)));
    }
    permit(ctx, Access::Read, &path, "list_dir").await?;
    ctx.host.step(&format!("Looking in {}", short(&name_of(&path))));
    let mut dirs = Vec::new();
    let mut found = Vec::new();
    for entry in std::fs::read_dir(&path).map_err(|err| format!("Could not list it: {err}"))?.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        match entry.metadata() {
            Ok(meta) if meta.is_dir() => dirs.push(format!("[folder] {name}")),
            Ok(meta) => found.push(format!("{name} ({} bytes)", meta.len())),
            Err(_) => found.push(name),
        }
    }
    dirs.sort_by_key(|n| n.to_lowercase());
    found.sort_by_key(|n| n.to_lowercase());
    let total = dirs.len() + found.len();
    let mut lines: Vec<String> = dirs.into_iter().chain(found).take(300).collect();
    if total > 300 {
        lines.push(format!("… and {} more", total - 300));
    }
    if lines.is_empty() {
        lines.push("(empty)".into());
    }
    Ok(format!("Folder: {}\n{}", files::plain(&path), lines.join("\n")))
}

async fn search_files(ctx: &ToolCtx<'_>, query: &str, folder: &str) -> Result<String, String> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Err("search_files needs a query.".into());
    }
    let root = resolve(&ctx.workspace, folder)?;
    if !root.is_dir() {
        return Err(format!("{} is not a folder.", files::plain(&root)));
    }
    permit(ctx, Access::Read, &root, "search_files").await?;
    ctx.host.step(&format!("Searching {}", short(&name_of(&root))));
    let started = Instant::now();
    let mut names = Vec::new();
    let mut hits = Vec::new();
    let mut queue = std::collections::VecDeque::from([(root.clone(), 0usize)]);
    let mut seen = 0usize;
    while let Some((dir, depth)) = queue.pop_front() {
        if seen > 20_000 || started.elapsed() > Duration::from_secs(8) || (names.len() >= 50 && hits.len() >= 50) {
            break;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            seen += 1;
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || matches!(name.as_str(), "node_modules" | "target" | "$RECYCLE.BIN" | "AppData") {
                continue;
            }
            let path = entry.path();
            let Ok(meta) = entry.metadata() else { continue };
            if name.to_lowercase().contains(&query) && names.len() < 50 {
                names.push(files::plain(&path));
            }
            if meta.is_dir() {
                if depth < 8 {
                    queue.push_back((path, depth + 1));
                }
            } else if hits.len() < 50 && meta.len() <= 1_000_000 && files::is_text_ext(&files::ext_of(&path)) {
                if let Ok(text) = std::fs::read_to_string(&path) {
                    for (index, line) in text.lines().enumerate().filter(|(_, l)| l.to_lowercase().contains(&query)).take(3) {
                        let snippet: String = line.trim().chars().take(160).collect();
                        hits.push(format!("{}:{}: {snippet}", files::plain(&path), index + 1));
                    }
                }
            }
        }
    }
    let mut out = format!("Search for \"{query}\" in {}\n", files::plain(&root));
    out.push_str(&format!("Names matching ({}):\n", names.len()));
    out.push_str(if names.is_empty() { "(none)\n" } else { "" });
    for name in &names {
        out.push_str(name);
        out.push('\n');
    }
    out.push_str(&format!("Lines matching in text files ({}):\n", hits.len()));
    out.push_str(if hits.is_empty() { "(none)\n" } else { "" });
    for hit in &hits {
        out.push_str(hit);
        out.push('\n');
    }
    Ok(out)
}

// ---------------------------------------------------------------- the chat window as host

static PENDING: LazyLock<Mutex<HashMap<u64, tokio::sync::oneshot::Sender<Decision>>>> = LazyLock::new(Default::default);
static NEXT_ASK: AtomicU64 = AtomicU64::new(1);

/// Removes a permission card's waiting slot when the request ends or is stopped.
struct AskGuard(u64);
impl Drop for AskGuard {
    fn drop(&mut self) {
        if let Ok(mut pending) = PENDING.lock() {
            pending.remove(&self.0);
        }
    }
}

pub struct AppHost {
    pub app: AppHandle,
    pub request_id: u32,
    sink: crate::chat::StreamingTextSink,
}

impl AppHost {
    pub fn new(app: AppHandle, request_id: u32) -> Self {
        let sink = crate::chat::StreamingTextSink::new(app.clone(), request_id);
        Self { app, request_id, sink }
    }
}

impl Drop for AppHost {
    fn drop(&mut self) {
        self.sink.finish();
    }
}

impl Host for AppHost {
    fn text(&self, text: &str) -> Result<(), String> {
        self.sink.push(text)
    }
    fn flush_text(&self) {
        self.sink.finish();
    }
    fn status(&self, text: &str) {
        let _ = self.app.emit("chat-status", json!({ "id": self.request_id, "text": text }));
        // Request id 0 is the background CLI pre-warm at launch (lib.rs), not a user request:
        // never show "Starting SuperGrok CLI session…" as an active Sidekix in the island.
        if !text.trim().is_empty() && self.request_id != 0 {
            let bid = crate::buddies::chat_for_request(self.request_id);
            let lower = text.to_lowercase();
            let phase = if lower.contains("think") || lower.contains("start") {
                "thinking"
            } else {
                "working"
            };
            crate::island::buddy_set_active(&self.app, &bid, phase, text);
        }
    }
    fn progress(&self, progress: Value) {
        let mut payload = progress;
        payload["id"] = json!(self.request_id);
        let _ = self.app.emit("chat-progress", payload);
    }
    fn step(&self, label: &str) {
        self.sink.flush_coalesced();
        if !label.trim().is_empty() && self.request_id != 0 {
            let bid = crate::buddies::chat_for_request(self.request_id);
            let friendly = friendly_island_tool_label(label);
            crate::island::buddy_set_active(&self.app, &bid, "tool", &friendly);
        }
        if let Ok(dir) = self.app.path().app_config_dir() {
            if !load_permissions(&dir).show_steps {
                return;
            }
        }
        let tool_count = crate::instant_actions::record_tool_step_best_effort(label);
        let _ = self.app.emit("chat-step", json!({ "id": self.request_id, "label": label, "count": tool_count }));
    }
    fn activity(&self, entry: Activity) {
        if let Ok(dir) = self.app.path().app_config_dir() {
            crate::perms::record_activity(&dir, entry);
        }
    }
    fn sources(&self, sources: Value) {
        let _ = self.app.emit("chat-sources", json!({ "id": self.request_id, "sources": sources }));
    }
    fn output(&self, doc: OutputDoc) {
        let _ = self.app.emit("tool-output", json!({ "id": self.request_id, "doc": doc }));
    }
    fn preview(&self, payload: Value) {
        let _ = self.app.emit("tool-preview", json!({ "id": self.request_id, "preview": payload }));
    }
    fn ask(&self, ask: Ask) -> Pending<'_> {
        self.sink.finish();
        Box::pin(async move {
            let key = NEXT_ASK.fetch_add(1, Ordering::Relaxed);
            let (tx, rx) = tokio::sync::oneshot::channel();
            if let Ok(mut pending) = PENDING.lock() {
                pending.insert(key, tx);
            }
            let _guard = AskGuard(key);
            crate::rshift::log(&self.app, &format!("tool: asking to {} {}", ask.action, ask.path));
            let _ = self.app.emit_to(crate::buddies::approval_target(&self.app, self.request_id), "tool-permission", json!({ "key": key, "id": self.request_id, "ask": ask }));
            let island_bid = crate::buddies::chat_for_request(self.request_id);
            crate::island::buddy_set_active(&self.app, &island_bid, "waiting_approval", &format!("Needs your OK: {}", ask.action));
            // v0.9.5.3: bring Sidekix to the front so the card is above the browser and reachable.
            crate::approval::raise_for_approval(&self.app);
            // v0.9.5.3: no answer within 30 seconds counts as Deny.
            let (decision, timed_out) = crate::approval::wait_or_deny(rx, crate::approval::APPROVAL_TIMEOUT, Decision::Deny).await;
            let _ = self.app.emit("tool-permission-done", json!({ "key": key, "timedOut": timed_out }));
            crate::island::buddy_set_active(&self.app, &island_bid, "working", "Continuing…");
            let audit_decision = if timed_out {
                "timeout"
            } else {
                match decision {
                    Decision::Allow => "allow",
                    Decision::Always => "always",
                    Decision::Deny => "deny",
                }
            };
            let audit_summary = format!("{} {}", ask.action, ask.path);
            crate::db::record_approval(None, &ask.action, audit_decision, &audit_summary);
            crate::rshift::log(&self.app, &format!("tool: answer {decision:?}{}", if timed_out { " (no answer in 30s)" } else { "" }));
            decision
        })
    }
    fn config_dir(&self) -> PathBuf {
        self.app.path().app_config_dir().unwrap_or_else(|_| std::env::temp_dir())
    }
    fn workspace(&self) -> PathBuf {
        workspace_dir(&self.app)
    }
    fn request_id(&self) -> u32 {
        self.request_id
    }
    fn log(&self, text: &str) {
        crate::rshift::log(&self.app, text);
    }
    fn lower_for_control(&self, frame: (i32, i32, i32, i32)) -> Box<dyn Send> {
        #[cfg(target_os = "macos")]
        {
            return Box::new(crate::approval::lower_overlapping_for_control(&self.app, frame));
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = frame;
            Box::new(())
        }
    }
}

/// The Allow / Deny card was answered.
#[tauri::command]
pub fn answer_permission(key: u64, decision: String) -> bool {
    let decision = match decision.as_str() {
        "allow" => Decision::Allow,
        "always" => Decision::Always,
        _ => Decision::Deny,
    };
    let sender = PENDING.lock().ok().and_then(|mut pending| pending.remove(&key));
    sender.is_some_and(|tx| tx.send(decision).is_ok())
}

// ---- Phase A6: Multi-choice question cards ----

static NEXT_QUESTION: AtomicU64 = AtomicU64::new(1);
static PENDING_QUESTIONS: LazyLock<Mutex<HashMap<u64, tokio::sync::oneshot::Sender<Value>>>> =
    LazyLock::new(Default::default);

struct QuestionGuard(u64);
impl Drop for QuestionGuard {
    fn drop(&mut self) {
        if let Ok(mut map) = PENDING_QUESTIONS.lock() {
            map.remove(&self.0);
        }
    }
}

/// Emit a structured multi-choice question card to the chat UI and wait for the user's answer.
/// Never auto-answers; returns a skipped/timed-out payload if the user skips or 120 s elapse.
pub async fn ask_user_questions(app: &AppHandle, request_id: u32, payload: Value) -> Value {
    let key = NEXT_QUESTION.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = tokio::sync::oneshot::channel();
    if let Ok(mut map) = PENDING_QUESTIONS.lock() {
        map.insert(key, tx);
    }
    let _guard = QuestionGuard(key);
    let target = crate::buddies::approval_target(app, request_id);
    let _ = app.emit_to(
        target,
        "tool-question",
        json!({ "key": key, "id": request_id, "prompt": payload }),
    );
    let island_bid = crate::buddies::chat_for_request(request_id);
    crate::island::buddy_set_active(app, &island_bid, "question", "Has a question");
    crate::approval::raise_for_approval(app);
    let answer = match tokio::time::timeout(std::time::Duration::from_secs(120), rx).await {
        Ok(Ok(val)) => val,
        _ => json!({ "skipped": true, "timedOut": true, "answers": [] }),
    };
    let _ = app.emit("tool-question-done", json!({ "key": key }));
    crate::island::buddy_set_active(app, &island_bid, "working", "Continuing…");
    answer
}

/// Phase A6: user submitted or skipped a multi-choice question card.
#[tauri::command]
pub fn answer_question(key: u64, answers: Value) -> bool {
    let sender = PENDING_QUESTIONS
        .lock()
        .ok()
        .and_then(|mut map| map.remove(&key));
    sender.is_some_and(|tx| tx.send(answers).is_ok())
}

/// Sidekix's workspace folder, for the page.
#[tauri::command]
pub fn workspace_path(app: AppHandle) -> String {
    files::plain(&std::fs::canonicalize(workspace_dir(&app)).unwrap_or_else(|_| workspace_dir(&app)))
}

// ---------------------------------------------------------------- tests

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::Mutex;

    /// A host for tests: answers permission cards from a list (then Deny), records the rest.
    pub struct TestHost {
        pub base: PathBuf,
        pub answers: Mutex<Vec<Decision>>,
        pub asks: Mutex<Vec<Ask>>,
        pub outputs: Mutex<Vec<OutputDoc>>,
        pub steps: Mutex<Vec<String>>,
        pub text: Mutex<String>,
        pub activity: Mutex<Vec<Activity>>,
    }

    impl TestHost {
        pub fn new(name: &str) -> Self {
            let base = std::env::temp_dir().join(format!("orb-tools-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&base);
            std::fs::create_dir_all(base.join("ws")).unwrap();
            std::fs::create_dir_all(base.join("cfg")).unwrap();
            std::fs::create_dir_all(base.join("outside")).unwrap();
            TestHost {
                base,
                answers: Mutex::new(Vec::new()),
                asks: Mutex::new(Vec::new()),
                outputs: Mutex::new(Vec::new()),
                steps: Mutex::new(Vec::new()),
                text: Mutex::new(String::new()),
                activity: Mutex::new(Vec::new()),
            }
        }
    }

    #[test]
    fn activity_timings_serialize_as_duration_ms_and_old_logs_still_load() {
        let entry = Activity { at: 1, action: "look".into(), tool: "window_look".into(), path: "Virtual Piano".into(), result: "allowed".into(), duration_ms: Some(1834) };
        let text = serde_json::to_string(&entry).unwrap();
        assert!(text.contains("\"duration_ms\":1834"), "{text}");
        let back: Activity = serde_json::from_str(&text).unwrap();
        assert_eq!(back.duration_ms, Some(1834));
        // A log line from before 0.9.6 has no timing.
        let old: Activity = serde_json::from_str(r#"{"at":5,"action":"read","tool":"read_file","path":"a.txt","result":"allowed"}"#).unwrap();
        assert_eq!(old.duration_ms, None);
        assert!(!serde_json::to_string(&old).unwrap().contains("duration_ms"));
    }

    impl Host for TestHost {
        fn text(&self, text: &str) -> Result<(), String> {
            self.text.lock().unwrap().push_str(text);
            Ok(())
        }
        fn status(&self, _text: &str) {}
        fn step(&self, label: &str) {
            self.steps.lock().unwrap().push(label.to_string());
        }
        fn sources(&self, _sources: Value) {}
        fn output(&self, doc: OutputDoc) {
            self.outputs.lock().unwrap().push(doc);
        }
        fn ask(&self, ask: Ask) -> Pending<'_> {
            self.asks.lock().unwrap().push(ask);
            let mut answers = self.answers.lock().unwrap();
            let answer = if answers.is_empty() { Decision::Deny } else { answers.remove(0) };
            Box::pin(async move { answer })
        }
        fn config_dir(&self) -> PathBuf {
            self.base.join("cfg")
        }
        fn workspace(&self) -> PathBuf {
            self.base.join("ws")
        }
        fn activity(&self, entry: Activity) {
            self.activity.lock().unwrap().push(entry);
        }
        fn log(&self, text: &str) {
            eprintln!("[log] {text}");
        }
    }

    pub fn block<F: Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(future)
    }

    #[test]
    fn workspace_reads_and_writes_are_free_and_make_output_cards() {
        let host = TestHost::new("free");
        let ctx = ToolCtx::new(&host, &[]);
        let out = block(run(&ctx, "write_file", r#"{"path":"notes/a.txt","content":"hello\nworld\n"}"#));
        assert!(out.starts_with("Wrote 12 bytes"), "{out}");
        let read = block(run(&ctx, "read_file", r#"{"path":"notes/a.txt"}"#));
        assert!(read.contains("lines 1-2 of 2") && read.contains("hello\nworld"), "{read}");
        assert_eq!(host.outputs.lock().unwrap().len(), 1);
        assert!(host.asks.lock().unwrap().is_empty());
        let list = block(run(&ctx, "list_dir", r#"{}"#));
        assert!(list.contains("[folder] notes"), "{list}");
        let found = block(run(&ctx, "search_files", r#"{"query":"WORLD"}"#));
        assert!(found.contains("a.txt:2: world"), "{found}");
    }

    #[test]
    fn overwriting_and_outside_paths_ask_and_deny_returns_denied() {
        let host = TestHost::new("deny");
        let ctx = ToolCtx::new(&host, &[]);
        block(run(&ctx, "write_file", r#"{"path":"a.txt","content":"one"}"#));
        let again = block(run(&ctx, "write_file", r#"{"path":"a.txt","content":"two"}"#));
        assert!(again.contains("already exists"), "{again}");
        let over = block(run(&ctx, "write_file", r#"{"path":"a.txt","content":"two","overwrite":true}"#));
        assert!(over.starts_with("denied:"), "{over}");
        assert_eq!(std::fs::read_to_string(host.base.join("ws").join("a.txt")).unwrap(), "one");
        let outside = host.base.join("outside").join("secret.txt");
        std::fs::write(&outside, "s").unwrap();
        let read = block(run(&ctx, "read_file", &json!({ "path": outside.display().to_string() }).to_string()));
        assert!(read.starts_with("denied:"), "{read}");
        let write = block(run(&ctx, "write_file", &json!({ "path": host.base.join("outside").join("new.txt").display().to_string(), "content": "x" }).to_string()));
        assert!(write.starts_with("denied:"), "{write}");
        assert!(!host.base.join("outside").join("new.txt").exists());
        let asks = host.asks.lock().unwrap();
        assert_eq!(asks.iter().map(|a| a.action).collect::<Vec<_>>(), vec!["overwrite", "read", "write"]);
    }

    #[test]
    fn context_files_read_free_and_always_allow_remembers_the_folder() {
        let host = TestHost::new("ctx");
        let file = host.base.join("outside").join("hi.txt");
        std::fs::write(&file, "hi").unwrap();
        let ctx = ToolCtx::new(&host, &[ContextFile { name: "hi.txt".into(), path: file.display().to_string(), size: 2, kind: "text".into() }]);
        let read = block(run(&ctx, "read_file", &json!({ "path": file.display().to_string() }).to_string()));
        assert!(read.ends_with("hi"), "{read}");
        assert!(host.asks.lock().unwrap().is_empty());
        host.answers.lock().unwrap().push(Decision::Always);
        let target = host.base.join("outside").join("copy.txt");
        let wrote = block(run(&ctx, "write_file", &json!({ "path": target.display().to_string(), "content": "hi" }).to_string()));
        assert!(wrote.starts_with("Wrote"), "{wrote}");
        let second = block(run(&ctx, "write_file", &json!({ "path": host.base.join("outside").join("copy2.txt").display().to_string(), "content": "hi" }).to_string()));
        assert!(second.starts_with("Wrote"), "{second}");
        assert_eq!(host.asks.lock().unwrap().len(), 1, "the folder is remembered");
    }

    #[test]
    fn paths_cannot_climb_out_of_the_workspace() {
        let host = TestHost::new("climb");
        let ctx = ToolCtx::new(&host, &[]);
        let sneaky = block(run(&ctx, "write_file", r#"{"path":"../outside/x.txt","content":"x"}"#));
        assert!(sneaky.starts_with("denied:"), "existing .. resolves outside and asks: {sneaky}");
        let made_up = block(run(&ctx, "write_file", r#"{"path":"nope/../../x.txt","content":"x"}"#));
        assert!(made_up.starts_with("error:") || made_up.starts_with("denied:"), "a made-up .. never lands inside the workspace: {made_up}");
        assert!(!host.base.join("outside").join("x.txt").exists());
        assert!(!host.base.join("x.txt").exists());
    }

    #[test]
    fn the_registry_lists_every_tool_once() {
        let defs = definitions();
        let mut names: Vec<&str> = defs.iter().filter_map(|d| d["name"].as_str()).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), TOOLS.len());
        assert!(names.contains(&"read_file") && names.contains(&"write_file") && names.contains(&"list_dir") && names.contains(&"search_files"));
    }

    // ---- v0.8.24: Settings > Permissions rules ----

    fn set_perms(host: &TestHost, edit: impl FnOnce(&mut crate::perms::Permissions)) {
        let dir = host.config_dir();
        let mut perms = crate::perms::load_permissions(&dir);
        edit(&mut perms);
        crate::perms::save_permissions(&dir, &perms).unwrap();
    }

    #[test]
    fn read_outside_rule_allow_and_never() {
        let host = TestHost::new("rules-read");
        let file = host.base.join("outside").join("notes.txt");
        std::fs::write(&file, "hello").unwrap();
        let arg = json!({ "path": file.display().to_string() }).to_string();
        set_perms(&host, |p| p.read_outside = crate::perms::ReadRule::Allow);
        let ctx = ToolCtx::new(&host, &[]);
        let out = block(run(&ctx, "read_file", &arg));
        assert!(out.ends_with("hello"), "{out}");
        set_perms(&host, |p| p.read_outside = crate::perms::ReadRule::Never);
        let ctx = ToolCtx::new(&host, &[]);
        let out = block(run(&ctx, "read_file", &arg));
        assert!(out.starts_with("denied:") && out.contains("Permissions"), "{out}");
        assert!(host.asks.lock().unwrap().is_empty(), "no card for Allow or Never");
        let words: Vec<String> = host.activity.lock().unwrap().iter().map(|a| format!("{}:{}", a.action, a.result)).collect();
        assert_eq!(words, vec!["read:allowed", "read:denied"]);
    }

    #[test]
    fn write_outside_rule_never_denies_without_a_card() {
        let host = TestHost::new("rules-write");
        set_perms(&host, |p| p.write_outside = crate::perms::WriteRule::Never);
        let ctx = ToolCtx::new(&host, &[]);
        let target = host.base.join("outside").join("new.txt");
        let out = block(run(&ctx, "write_file", &json!({ "path": target.display().to_string(), "content": "x" }).to_string()));
        assert!(out.starts_with("denied:"), "{out}");
        assert!(!target.exists());
        assert!(host.asks.lock().unwrap().is_empty());
        let inside = block(run(&ctx, "write_file", r#"{"path":"ok.txt","content":"x"}"#));
        assert!(inside.starts_with("Wrote"), "the workspace is still free: {inside}");
    }

    #[test]
    fn replace_rule_workspace_only() {
        let host = TestHost::new("rules-replace");
        let out = host.base.join("outside");
        std::fs::write(host.base.join("ws").join("a.txt"), "one").unwrap();
        std::fs::write(out.join("b.txt"), "one").unwrap();
        set_perms(&host, |p| {
            p.replace = crate::perms::ReplaceRule::WorkspaceOnly;
            p.allowed_folders.push(out.display().to_string());
        });
        let ctx = ToolCtx::new(&host, &[]);
        let inside = block(run(&ctx, "write_file", r#"{"path":"a.txt","content":"two","overwrite":true}"#));
        assert!(inside.starts_with("Wrote"), "workspace replace is free: {inside}");
        let allowed = block(run(&ctx, "write_file", &json!({ "path": out.join("b.txt").display().to_string(), "content": "two", "overwrite": true }).to_string()));
        assert!(allowed.starts_with("Wrote"), "always-allowed folder replace is free: {allowed}");
        assert!(host.asks.lock().unwrap().is_empty());

        let host2 = TestHost::new("rules-replace2");
        std::fs::write(host2.base.join("outside").join("c.txt"), "one").unwrap();
        set_perms(&host2, |p| p.replace = crate::perms::ReplaceRule::WorkspaceOnly);
        let ctx2 = ToolCtx::new(&host2, &[]);
        let denied = block(run(&ctx2, "write_file", &json!({ "path": host2.base.join("outside").join("c.txt").display().to_string(), "content": "two", "overwrite": true }).to_string()));
        assert!(denied.starts_with("denied:"), "{denied}");
        assert_eq!(std::fs::read_to_string(host2.base.join("outside").join("c.txt")).unwrap(), "one");
        assert!(host2.asks.lock().unwrap().is_empty());
    }

    #[test]
    fn old_always_allow_list_moves_into_permissions_and_switched_off_tools_are_hidden() {
        let host = TestHost::new("migrate");
        let dir = host.config_dir();
        let old = host.base.join("outside");
        std::fs::write(dir.join(ALLOWED), json!([old.display().to_string()]).to_string()).unwrap();
        std::fs::write(old.join("m.txt"), "m").unwrap();
        set_perms(&host, |p| p.disabled_tools.push("search_files".into()));
        let ctx = ToolCtx::new(&host, &[]);
        let read = block(run(&ctx, "read_file", &json!({ "path": old.join("m.txt").display().to_string() }).to_string()));
        assert!(read.ends_with("m"), "migrated folder is allowed: {read}");
        let names: Vec<String> = definitions_for(&ctx.perms.lock().unwrap()).iter().filter_map(|d| d["name"].as_str().map(str::to_string)).collect();
        assert!(!names.contains(&"search_files".to_string()) && names.contains(&"read_file".to_string()));
        let off = block(run(&ctx, "search_files", r#"{"query":"m"}"#));
        assert!(off.contains("turned off"), "{off}");
        assert_eq!(host.activity.lock().unwrap().last().unwrap().result, "off");
        // Removing it in Settings sticks (no second migration).
        let mut perms = crate::perms::load_permissions(&dir);
        perms.allowed_folders.clear();
        crate::perms::save_permissions(&dir, &perms).unwrap();
        assert!(crate::perms::load_permissions(&dir).allowed_folders.is_empty());
    }
}


/// Friendly Dynamic Island label for MCP web tool names (e.g. "sidekix_web__web_look").
/// Only the island text changes; chat steps and tool-usage counts keep the original label.
pub fn friendly_island_tool_label(label: &str) -> String {
    let trimmed = label.trim();
    let mut name = trimmed;
    for prefix in ["mcp__sidekix_web__", "sidekix_web__", "mcp__", "web__"] {
        if let Some(rest) = name.strip_prefix(prefix) {
            name = rest;
        }
    }
    if let Some(rest) = name.strip_prefix("sidekix_web__") {
        name = rest;
    }
    match name {
        "web_look" => "Looking at page".into(),
        "web_eval" => "Reading board".into(),
        "web_click" => "Clicking page".into(),
        "web_drag" => "Moving piece".into(),
        "web_key_hold" => "Holding key".into(),
        "web_type" => "Typing".into(),
        _ => trimmed.to_string(),
    }
}

#[cfg(test)]
mod island_tool_label_tests {
    #[test]
    fn strips_mcp_prefixes_and_maps_web_tools() {
        use super::friendly_island_tool_label as f;
        assert_eq!(f("sidekix_web__web_look"), "Looking at page");
        assert_eq!(f("mcp__sidekix_web__web_eval"), "Reading board");
        assert_eq!(f("web_click"), "Clicking page");
        assert_eq!(f("web__web_drag"), "Moving piece");
        assert_eq!(f("sidekix_web__web_key_hold"), "Holding key");
        assert_eq!(f("sidekix_web__web_type"), "Typing");
        assert_eq!(f("read_file"), "read_file");
    }
}
