//! v0.8.24: Settings > Permissions. Where the workspace is, the always-allowed folders, the
//! rules for reading, writing and replacing outside them, which tools Grok is offered, and the
//! recent activity log. Stored in `permissions.json` (settings) and `tool_activity.json` (log)
//! in Sidekix's settings folder. The v0.8.23 `allowed_folders.json` list is moved into
//! `permissions.json` the first time it is read.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

use crate::files;
use crate::tools::{too_broad, Activity, ALLOWED};

const FILE: &str = "permissions.json";
const LOG: &str = "tool_activity.json";
const LOG_CAP: usize = 50;

static APP: OnceLock<AppHandle> = OnceLock::new();

/// Remember the app so dialog handling can read permissions.json without an AppHandle.
pub fn init(app: AppHandle) {
    let _ = APP.set(app);
}

/// v0.9.7: Settings > Permissions > "Auto-allow browser site permissions". False until set,
/// and false whenever the setting can't be read.
pub fn auto_allow_site_permissions() -> bool {
    APP.get()
        .and_then(|app| app.path().app_config_dir().ok())
        .is_some_and(|dir| load_permissions(&dir).auto_allow_site_permissions)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ReadRule {
    #[default]
    Ask,
    Allow,
    Never,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WriteRule {
    #[default]
    Ask,
    Never,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ReplaceRule {
    #[default]
    Ask,
    WorkspaceOnly,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Permissions {
    /// Chosen workspace folder; None = `Documents\Sidekix`.
    pub workspace: Option<String>,
    pub allowed_folders: Vec<String>,
    pub read_outside: ReadRule,
    pub write_outside: WriteRule,
    pub replace: ReplaceRule,
    pub show_steps: bool,
    /// Tools switched off.
    pub disabled_tools: Vec<String>,
    /// The v0.8.23 allowed_folders.json was moved in.
    pub migrated: bool,
    /// v0.9.7: press Allow on browser site-permission popups during window_act. Off by default.
    pub auto_allow_site_permissions: bool,
}

impl Default for Permissions {
    fn default() -> Self {
        Permissions {
            workspace: None,
            allowed_folders: Vec::new(),
            read_outside: ReadRule::Ask,
            write_outside: WriteRule::Ask,
            replace: ReplaceRule::Ask,
            show_steps: true,
            disabled_tools: Vec::new(),
            migrated: false,
            auto_allow_site_permissions: false,
        }
    }
}

impl Permissions {
    pub fn tool_off(&self, name: &str) -> bool {
        self.disabled_tools.iter().any(|tool| tool == name)
    }

    /// Always-allowed folders as canonical paths.
    pub fn allowed(&self) -> Vec<PathBuf> {
        self.allowed_folders.iter().map(|f| canon(Path::new(f))).collect()
    }
}

pub fn canon(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

pub fn load_permissions(dir: &Path) -> Permissions {
    let mut perms: Permissions = std::fs::read_to_string(dir.join(FILE))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    if !perms.migrated {
        let old: Vec<String> = std::fs::read_to_string(dir.join(ALLOWED))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        for folder in old {
            if !perms.allowed_folders.iter().any(|have| canon(Path::new(have)) == canon(Path::new(&folder))) {
                perms.allowed_folders.push(folder);
            }
        }
        perms.migrated = true;
        let _ = save_permissions(dir, &perms);
    }
    perms
}

pub fn save_permissions(dir: &Path, perms: &Permissions) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|err| format!("Could not save permissions: {err}"))?;
    let text = serde_json::to_string_pretty(perms).map_err(|err| err.to_string())?;
    std::fs::write(dir.join(FILE), text).map_err(|err| format!("Could not save permissions: {err}"))
}

/// Add a folder to the always-allowed list (from a card's "Always allow this folder").
pub fn add_allowed(dir: &Path, folder: &Path) {
    let mut perms = load_permissions(dir);
    let real = canon(folder);
    if !perms.allowed().iter().any(|have| *have == real) {
        perms.allowed_folders.push(real.display().to_string());
    }
    let _ = save_permissions(dir, &perms);
}

// ---------------------------------------------------------------- activity log

pub fn load_activity(dir: &Path) -> Vec<Activity> {
    std::fs::read_to_string(dir.join(LOG))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

static LOG_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub fn record_activity(dir: &Path, entry: Activity) {
    let _guard = LOG_LOCK.lock();
    let mut log = load_activity(dir);
    log.push(entry);
    if log.len() > LOG_CAP {
        let extra = log.len() - LOG_CAP;
        log.drain(0..extra);
    }
    let _ = std::fs::create_dir_all(dir);
    let _ = std::fs::write(dir.join(LOG), serde_json::to_string(&log).unwrap_or_default());
}

// ---------------------------------------------------------------- commands

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolInfo {
    pub name: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub enabled: bool,
}

const TOOL_LABELS: &[(&str, &str, &str)] = &[
    ("read_file", "Read files", "Read text, code, Word and PDF files."),
    ("write_file", "Write files", "Create text files, or replace one after asking."),
    ("list_dir", "List folders", "See what's in a folder."),
    ("search_files", "Search files", "Find files by name or by text inside them."),
    ("open_app", "Open apps", "Launch an installed program."),
    ("open_url", "Open web pages", "Open a page in the browser."),
    ("window_look", "Look at windows", "See a window on your screen to find what to click or type."),
    ("window_act", "Use windows", "Click, type, press keys and scroll inside a window you have open, after you allow it."),
    ("web_look", "Look at Web-linked pages", "Capture fast screenshots of this sidekick's Web-linked Chrome window over CDP."),
    ("web_click", "Click in Web-linked pages", "Send parallel CDP clicks inside this sidekick's Web-linked Chrome window without moving your mouse."),
    ("web_drag", "Drag in Web-linked pages", "Send parallel CDP mouse drags inside this sidekick's Web-linked Chrome window."),
    ("web_key_hold", "Hold keys in Web-linked pages", "Hold one or more keys simultaneously inside this sidekick's Web-linked Chrome window."),
    ("web_type", "Type in Web-linked pages", "Type text directly into this sidekick's Web-linked Chrome window over CDP."),
    ("web_eval", "Inspect Web-linked page JS", "Run short JavaScript expressions in this sidekick's Web-linked Chrome window."),
];

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionsView {
    pub workspace: String,
    pub default_workspace: String,
    pub custom_workspace: bool,
    pub allowed_folders: Vec<String>,
    pub read_outside: ReadRule,
    pub write_outside: WriteRule,
    pub replace: ReplaceRule,
    pub show_steps: bool,
    pub auto_allow_site_permissions: bool,
    pub tools: Vec<ToolInfo>,
    pub activity: Vec<Activity>,
}

fn config_dir(app: &AppHandle) -> Result<PathBuf, String> {
    app.path().app_config_dir().map_err(|err| format!("Could not find Sidekix's settings folder: {err}"))
}

fn view(app: &AppHandle) -> Result<PermissionsView, String> {
    let dir = config_dir(app)?;
    let perms = load_permissions(&dir);
    let workspace = crate::tools::workspace_dir(app);
    Ok(PermissionsView {
        workspace: files::plain(&canon(&workspace)),
        default_workspace: files::plain(&crate::tools::default_workspace_dir(app)),
        custom_workspace: perms.workspace.as_deref().is_some_and(|w| !w.trim().is_empty()),
        allowed_folders: perms.allowed_folders.iter().map(|f| files::plain(Path::new(f))).collect(),
        read_outside: perms.read_outside,
        write_outside: perms.write_outside,
        replace: perms.replace,
        show_steps: perms.show_steps,
        auto_allow_site_permissions: perms.auto_allow_site_permissions,
        tools: TOOL_LABELS
            .iter()
            .map(|(name, label, description)| ToolInfo { name, label, description, enabled: !perms.tool_off(name) })
            .collect(),
        activity: {
            let mut log = load_activity(&dir);
            log.reverse();
            log
        },
    })
}

/// A folder from the picker: must exist and not be a whole drive.
fn check_folder(raw: &str) -> Result<PathBuf, String> {
    let path = PathBuf::from(raw.trim());
    if !path.is_dir() {
        return Err("That folder doesn't exist.".into());
    }
    let real = canon(&path);
    if too_broad(&real) {
        return Err("A whole drive is too broad. Pick a folder inside it.".into());
    }
    Ok(real)
}

#[tauri::command]
pub fn permissions_get(app: AppHandle) -> Result<PermissionsView, String> {
    view(&app)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RulesPatch {
    pub read_outside: Option<ReadRule>,
    pub write_outside: Option<WriteRule>,
    pub replace: Option<ReplaceRule>,
    pub show_steps: Option<bool>,
    pub auto_allow_site_permissions: Option<bool>,
}

#[tauri::command]
pub fn permissions_set_rules(app: AppHandle, patch: RulesPatch) -> Result<PermissionsView, String> {
    let dir = config_dir(&app)?;
    let mut perms = load_permissions(&dir);
    if let Some(rule) = patch.read_outside {
        perms.read_outside = rule;
    }
    if let Some(rule) = patch.write_outside {
        perms.write_outside = rule;
    }
    if let Some(rule) = patch.replace {
        perms.replace = rule;
    }
    if let Some(show) = patch.show_steps {
        perms.show_steps = show;
    }
    if let Some(auto) = patch.auto_allow_site_permissions {
        perms.auto_allow_site_permissions = auto;
    }
    save_permissions(&dir, &perms)?;
    view(&app)
}

#[tauri::command]
pub fn permissions_set_tool(app: AppHandle, name: String, enabled: bool) -> Result<PermissionsView, String> {
    if !TOOL_LABELS.iter().any(|(tool, _, _)| *tool == name) {
        return Err(format!("No tool named {name}."));
    }
    let dir = config_dir(&app)?;
    let mut perms = load_permissions(&dir);
    perms.disabled_tools.retain(|tool| *tool != name);
    if !enabled {
        perms.disabled_tools.push(name);
    }
    save_permissions(&dir, &perms)?;
    view(&app)
}

/// `folder` None: back to `Documents\Sidekix`.
#[tauri::command]
pub fn permissions_set_workspace(app: AppHandle, folder: Option<String>) -> Result<PermissionsView, String> {
    let dir = config_dir(&app)?;
    let mut perms = load_permissions(&dir);
    perms.workspace = match folder {
        Some(raw) if !raw.trim().is_empty() => Some(check_folder(&raw)?.display().to_string()),
        _ => None,
    };
    save_permissions(&dir, &perms)?;
    let _ = std::fs::create_dir_all(crate::tools::workspace_dir(&app));
    view(&app)
}

#[tauri::command]
pub fn permissions_add_folder(app: AppHandle, folder: String) -> Result<PermissionsView, String> {
    let real = check_folder(&folder)?;
    add_allowed(&config_dir(&app)?, &real);
    view(&app)
}

#[tauri::command]
pub fn permissions_remove_folder(app: AppHandle, folder: String) -> Result<PermissionsView, String> {
    let dir = config_dir(&app)?;
    let mut perms = load_permissions(&dir);
    let wanted = canon(Path::new(&folder));
    perms.allowed_folders.retain(|have| canon(Path::new(have)) != wanted && files::plain(Path::new(have)) != folder);
    save_permissions(&dir, &perms)?;
    view(&app)
}

#[tauri::command]
pub fn permissions_clear_activity(app: AppHandle) -> Result<PermissionsView, String> {
    let dir = config_dir(&app)?;
    let _guard = LOG_LOCK.lock();
    let _ = std::fs::remove_file(dir.join(LOG));
    drop(_guard);
    view(&app)
}

/// Open the workspace in Explorer.
#[tauri::command]
pub fn permissions_open_workspace(app: AppHandle) -> Result<(), String> {
    let dir = crate::tools::workspace_dir(&app);
    let _ = std::fs::create_dir_all(&dir);
    #[cfg(target_os = "macos")]
    {
        return std::process::Command::new("open")
            .arg(files::plain(&dir))
            .spawn()
            .map(|_| ())
            .map_err(|err| format!("Could not open the folder in Finder: {err}"));
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        return std::process::Command::new("xdg-open")
            .arg(files::plain(&dir))
            .spawn()
            .map(|_| ())
            .map_err(|err| format!("Could not open the folder: {err}"));
    }
    #[cfg(windows)]
    std::process::Command::new("explorer.exe")
        .arg(files::plain(&dir))
        .spawn()
        .map(|_| ())
        .map_err(|err| format!("Could not open Explorer: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sidekix-perms-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn auto_allow_site_permissions_defaults_to_off() {
        assert!(!Permissions::default().auto_allow_site_permissions);
        // An existing permissions.json from before this setting existed reads as off.
        let old: Permissions = serde_json::from_str(r#"{"showSteps": true, "migrated": true}"#).unwrap();
        assert!(!old.auto_allow_site_permissions);
        let dir = temp_dir("default");
        std::fs::write(dir.join(FILE), r#"{"migrated": true}"#).unwrap();
        assert!(!load_permissions(&dir).auto_allow_site_permissions);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn auto_allow_site_permissions_round_trips_through_permissions_json() {
        let dir = temp_dir("roundtrip");
        let mut perms = Permissions { migrated: true, ..Default::default() };
        perms.auto_allow_site_permissions = true;
        save_permissions(&dir, &perms).unwrap();
        let text = std::fs::read_to_string(dir.join(FILE)).unwrap();
        assert!(text.contains(r#""autoAllowSitePermissions": true"#), "{text}");
        assert!(load_permissions(&dir).auto_allow_site_permissions);
        perms.auto_allow_site_permissions = false;
        save_permissions(&dir, &perms).unwrap();
        assert!(!load_permissions(&dir).auto_allow_site_permissions);
        let patch: RulesPatch = serde_json::from_str(r#"{"autoAllowSitePermissions": true}"#).unwrap();
        assert_eq!(patch.auto_allow_site_permissions, Some(true));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
