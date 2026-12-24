//! The API key and model name live in a JSON file on this PC.
//!
//! Nothing in the repo contains a key. The file is created the first time
//! the user clicks Save in Settings.
//!
//! Windows: `%APPDATA%\com.sidekix.app\settings.json`
//! Linux (only if you run it here while developing): `~/.config/com.sidekix.app/settings.json`

use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::Path;
use tauri::{AppHandle, Manager};

/// Model id used when Settings has never been saved.
///
/// Verified against xAI's docs on 2026-12-05. Their model page and the
/// chat-completions examples call the current flagship `grok-4.7`:
/// <https://docs.grok.com/developers/models>
pub const DEFAULT_BRAIN_PORT: u16 = 7741;
pub const DEFAULT_MODEL: &str = "grok-4.7";

/// Provider modes for chat routing. "api_key" stays the untouched default.
pub const PROVIDER_API_KEY: &str = "api_key";
pub const PROVIDER_SUBSCRIPTION_CLI: &str = "subscription_cli";
pub const PROVIDER_LOCAL: &str = "local";
pub const DEFAULT_CLI_PROVIDER: &str = "grok";
pub const DEFAULT_CLI_IDLE_TIMEOUT_SECS: u64 = 900;
pub const DEFAULT_CLI_REASONING_EFFORT: &str = "low";

/// OpenAI-compatible endpoint. The base URL is fixed so the API key
/// can only be sent to xAI, not to whatever host a text field might hold.
pub const CHAT_URL: &str = "https://api.x.ai/v1/chat/completions";
pub const STT_URL: &str = "https://api.x.ai/v1/stt";
pub const TTS_URL: &str = "https://api.x.ai/v1/tts";
/// Default transcription model from xAI's speech-to-text docs (checked 2026-12-05).
pub const STT_MODEL: &str = "grok-voice-transcribe-2.0";
/// Default voice from xAI's text-to-speech docs.
pub const DEFAULT_VOICE: &str = "eve";

pub const DEFAULT_TOGGLE: &str = "Ctrl+Alt+O";
pub const DEFAULT_TALK: &str = "Ctrl+Shift+V";
pub const DEFAULT_SNIP: &str = "Ctrl+Alt+S";
pub const DEFAULT_ANALYZE: &str = "Ctrl+Alt+A";
/// v0.8.8: copy the highlighted text and ask what to do with it.
pub const DEFAULT_SELECTION: &str = "Ctrl+Alt+E";
/// Bumped when the shortcut storage changes; older files are moved over once.
/// 1: v0.8.8 moved the defaults. 2: v0.8.20 keeps every shortcut in `ability_hotkeys` (one list).
pub const HOTKEYS_VERSION: u32 = 2;
/// v0.8.6: opens the chat panel straight into the command palette.
pub const DEFAULT_PALETTE: &str = "Ctrl+Shift+K";

/// Chat and settings panel size (logical px), v0.8.3.
pub const DEFAULT_PANEL_WIDTH: u32 = 520;
pub const DEFAULT_PANEL_HEIGHT: u32 = 680;
pub const MIN_PANEL_WIDTH: u32 = 420;
pub const MIN_PANEL_HEIGHT: u32 = 520;
pub const MAX_PANEL_WIDTH: u32 = 2400;
pub const MAX_PANEL_HEIGHT: u32 = 1600;

fn default_panel_width() -> u32 {
    DEFAULT_PANEL_WIDTH
}

fn default_panel_height() -> u32 {
    DEFAULT_PANEL_HEIGHT
}

/// The default companion (Grok Bot; Art was the default until it was removed).
pub const DEFAULT_SKIN: &str = "grok-bot";
/// v0.9.6: the Visi companion's looks (visi-react's figures) and the one it starts with.
pub const VISI_FIGURES: &[&str] = &["keeper", "visitor", "sprout", "sentinel", "lantern", "flame", "warden"];
pub const DEFAULT_VISI_FIGURE: &str = "visitor";
/// Grok Bot 3D Studio mods for White & Black Grok Bot.
pub const GROKBOT_MODS: &[&str] = &["default", "neon", "glass", "hologram", "disco", "toon", "particles", "planet", "ghost"];
pub const DEFAULT_GROKBOT_MOD: &str = "default";
pub const DEFAULT_GROKBOT_COLOR: &str = "#141519";
/// Companions that no longer ship; a saved choice of one of these falls back to `DEFAULT_SKIN`.
const REMOVED_SKINS: &[&str] = &[
    "question-block", "mikan", "usagi", "kuma", "neko", "maru", "sankaku", "hoshi", "shikaku", "kokoro",
    // The Winkfold Tabby and Starry companions, swapped for Crown and Kitty.
    "wink-tabby", "wink-starry",
    // Art, Ditto, Droid, Tilt and Giddy, removed at Alex's request (Dec 21, 2026).
    "art", "ditto", "droid", "wink-tilt", "wink-giddy",
];

fn default_glass_shape() -> String {
    "drops".into()
}

/// A settings file from before v0.8.8 has no version: 0, so it gets moved over once.
fn zero_version() -> u32 {
    0
}

/// New installs start with a blank note. A saved settings file keeps whatever
/// was already written, including the user's PC description from an older version.

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    /// Sent as `Authorization: Bearer …`. Empty until the user pastes one.
    pub api_key: String,
    /// xAI model id, for example `grok-4.7`.
    pub model: String,
    /// When true, Sidekix fades out while another app covers a whole screen.
    /// The check itself only runs on Windows.
    pub autohide_fullscreen: bool,
    /// Show or hide the orb.
    pub hotkey_toggle: String,
    /// Hold to talk.
    pub hotkey_talk: String,
    /// Capture a region of the screen.
    pub hotkey_snip: String,
    /// Capture the window in front and ask Grok about it.
    pub hotkey_analyze: String,
    /// Open the panel straight into the command palette (v0.8.6).
    pub hotkey_palette: String,
    /// Copy the highlighted text and ask Explain / Summarize / Translate (v0.8.8).
    pub hotkey_selection: String,
    /// Which set of default shortcuts this file has been moved to.
    #[serde(default = "zero_version")]
    pub hotkeys_version: u32,
    /// Extra global shortcuts for other abilities: ability id -> chord (v0.8.6).
    /// The Shortcuts editor and the command palette share the ability ids in src/abilities.ts.
    ///
    /// v0.8.20: this is the one place every shortcut lives, the six built-in ones included. A missing
    /// id means "the default from src/actions.json"; an empty chord means "no shortcut".
    #[serde(default)]
    pub ability_hotkeys: std::collections::BTreeMap<String, String>,
    /// v0.8.20: action id -> shown (true) or hidden (false) in the quick buttons or the dropdown.
    /// A missing id uses the default from src/actions.json.
    #[serde(default)]
    pub action_show: std::collections::BTreeMap<String, bool>,
    /// "Analyze this window" is allowed. The picture is sent to xAI with the question.
    pub allow_window_analysis: bool,
    /// Hold Ctrl+Shift and draw around something to ask about it.
    #[serde(default = "yes")]
    pub circle_snip: bool,
    /// Offer help (never act) when an app shows an error dialog.
    #[serde(default = "yes")]
    pub offer_help: bool,
    /// Serve an OpenAI-compatible API on 127.0.0.1 so other local apps (a desktop pet, say)
    /// can talk to Grok through Sidekix. Off by default.
    pub brain_api: bool,
    /// Port for that local API.
    pub brain_port: u16,
    /// Bearer token other apps must send. Generated by Sidekix; never shown in logs.
    pub brain_token: String,
    /// Which built-in companion is on screen: "orb" (default) or "monk".
    pub skin: String,
    /// Companion size in percent, 50..=200 in steps of 10 (Settings > Companion size).
    pub companion_scale: u32,
    /// v0.9.6: which of Visi's seven figures the Visi companion shows (Settings > Companion > Look).
    pub visi_figure: String,
    /// Grok Bot 3D Studio mod for Grok Bot (Settings > Companion > 3D Mod).
    pub grokbot_mod: String,
    /// Unified Grok Bot base hex color (#RRGGBB, Settings > Companion > Color).
    pub grokbot_color: String,
    // v0.8.34: the "Say 'Grok'" wake word is gone. An old settings.json that still has
    // "wakeWord" loads fine: serde ignores keys the struct no longer has.
    /// When true, replies stay text. Nothing is spoken.
    pub muted: bool,
    /// Extra system context. Sent with every chat request.
    pub about_me: String,
    /// xAI text-to-speech voice id. `eve` is the documented default.
    pub voice_id: String,
    /// What to call the person, used in the system prompt.
    pub user_name: String,
    /// "hold" waits 250ms then records until release. "toggle" starts and stops on each tap.
    pub talk_mode: String,
    /// When true, Grok is asked for a sourced brief.
    pub research_mode: bool,
    /// Start Sidekix when Windows signs in. The wizard turns this on.
    pub launch_at_login: bool,
    /// The first-run wizard has been finished, or this install already had a key.
    pub wizard_done: bool,
    /// Gravity, tossing and bouncing. Off gives a calm orb that stays put.
    pub companion_motion: bool,
    /// Two small eyes drawn over the orb. Off by default.
    pub show_eyes: bool,
    /// Where the orb last came to rest on the taskbar (physical x of the window).
    pub orb_rest_x: Option<i32>,
    /// Size of the chat and settings panel in logical pixels (v0.8.3). Drag a panel corner to change it.
    #[serde(default = "default_panel_width")]
    pub panel_width: u32,
    #[serde(default = "default_panel_height")]
    pub panel_height: u32,
    /// v0.8.11: ambient background in the chat panel (Sidekix's own dark-glass orbs since v0.8.33). On by default;
    /// off brings back the Grain glow background.
    #[serde(default = "yes")]
    pub glass_background: bool,
    /// v0.8.11: ambient background look, "drops" (Drift, default) or "egg" (Halo).
    #[serde(default = "default_glass_shape")]
    pub glass_shape: String,
    /// v0.8.13: hold Right Shift to talk (the keyboard hook). Off leaves only the push-to-talk chord.
    #[serde(default = "yes")]
    pub ptt_right_shift: bool,
    /// v0.9.5: chat goes to a local OpenAI-compatible server (LM Studio, Ollama, ...) instead of xAI.
    #[serde(default)]
    pub local_enabled: bool,
    /// Its base URL, e.g. http://localhost:1234/v1 or http://192.168.1.20:1234/v1.
    #[serde(default = "default_local_base")]
    pub local_base_url: String,
    /// Optional bearer key some local servers ask for. Kept in settings.json.
    #[serde(default)]
    pub local_api_key: String,
    /// The model id picked from the server's /models list.
    #[serde(default)]
    pub local_model: String,
    /// The local model's context length in tokens, when /models reported it (0: unknown).
    #[serde(default)]
    pub local_context_tokens: u32,
    /// Phase 1 subscription-auth: which provider answers chat ("api_key" default | "subscription_cli" | "local").
    #[serde(default = "default_provider_mode")]
    pub provider_mode: String,
    /// Phase 1 feature flag gating the subscription CLI path (default false).
    #[serde(default)]
    pub subscription_cli_enabled: bool,
    /// Which subscription CLI driver to run ("grok" in Phase 1).
    #[serde(default = "default_cli_provider")]
    pub cli_provider: String,
    /// Optional explicit path to the `grok` CLI binary. Empty = auto-detect on PATH & standard install dirs.
    #[serde(default)]
    pub cli_binary_path: String,
    /// Automatically fall back to the saved xAI API key if the CLI crashes or the subscription pool is exhausted.
    #[serde(default = "yes")]
    pub cli_fallback_to_api: bool,
    /// Seconds to keep a warm CLI subprocess alive between turns before reaping it.
    #[serde(default = "default_cli_idle_timeout_secs")]
    pub cli_idle_timeout_secs: u64,
    /// Phase 2: optional per-provider binary path overrides keyed by flavor.
    #[serde(default)]
    pub cli_provider_paths: std::collections::HashMap<String, String>,
    /// Phase 2: extra arguments for a custom ACP binary (whitespace separated, quotes honoured).
    #[serde(default)]
    pub cli_custom_args: String,
    /// Phase 2: per Desktop Crew companion provider overrides keyed by buddy id. Missing = inherit global.
    #[serde(default)]
    pub companion_provider_overrides: std::collections::HashMap<String, String>,
    /// SuperGrok CLI speed: reasoning effort for the warm Grok CLI session
    /// ("low" default = Fast, "medium", "high", "xhigh"). Applied over ACP after session/new,
    /// because the grok agent --reasoning-effort flag has no effect on the stdio agent.
    #[serde(default = "default_cli_reasoning_effort")]
    pub cli_reasoning_effort: String,
    /// v0.9.5: window melding and stacking (Linux: only on X11). On by default.
    #[serde(default = "yes")]
    pub window_meld: bool,
    /// Phase A4: ordered backup model chain (up to 8 { provider, model } slots) used on failover.
    #[serde(default)]
    pub backup_models: Vec<BackupModelSlot>,
    /// Phase A4: automatically probe the primary model again once its cooldown expires.
    #[serde(default = "yes")]
    pub backup_auto_return_primary: bool,
    /// Native macOS Dynamic Island / notch companion strip.
    #[serde(default = "default_dynamic_island_enabled")]
    pub dynamic_island_enabled: bool,
    /// Dynamic Island idle behavior: "notch" (hug notch with calm mini-eyes) or "hidden".
    #[serde(default = "default_dynamic_island_idle_mode")]
    pub dynamic_island_idle_mode: String,
    /// Synthesized meow/purr audio for Cat Sidekix companions (default true).
    #[serde(default = "yes")]
    pub cat_sounds: bool,
    /// Show procedural bone-rig debug overlay on Cat Sidekix companions (default false).
    #[serde(default)]
    pub cat_show_rig: bool,
    /// Chrome profile directory for Instant Actions ("Default", "Profile 1", ...). Empty = auto.
    #[serde(default)]
    pub chrome_profile_dir: String,
}

pub const MAX_BACKUP_MODEL_SLOTS: usize = 8;

/// One ordered failover slot in the Phase A4 backup model chain.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BackupModelSlot {
    /// "api_key" | "grok" | "claude" | "codex" | "gemini" | "local" | "custom"
    pub provider: String,
    /// Optional model id (used by api_key / local slots; empty = default model).
    #[serde(default)]
    pub model: String,
}

fn default_local_base() -> String {
    "http://localhost:1234/v1".into()
}

fn default_provider_mode() -> String {
    PROVIDER_API_KEY.into()
}

fn default_cli_provider() -> String {
    DEFAULT_CLI_PROVIDER.into()
}

fn default_cli_reasoning_effort() -> String {
    DEFAULT_CLI_REASONING_EFFORT.into()
}

fn default_cli_idle_timeout_secs() -> u64 {
    DEFAULT_CLI_IDLE_TIMEOUT_SECS
}

fn default_dynamic_island_enabled() -> bool {
    cfg!(target_os = "macos")
}

fn default_dynamic_island_idle_mode() -> String {
    "notch".into()
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            api_key: String::new(),
            model: DEFAULT_MODEL.to_string(),
            autohide_fullscreen: true,
            hotkey_toggle: DEFAULT_TOGGLE.to_string(),
            hotkey_talk: DEFAULT_TALK.to_string(),
            hotkey_snip: DEFAULT_SNIP.to_string(),
            hotkey_analyze: DEFAULT_ANALYZE.to_string(),
            hotkey_palette: DEFAULT_PALETTE.to_string(),
            hotkey_selection: DEFAULT_SELECTION.to_string(),
            hotkeys_version: HOTKEYS_VERSION,
            ability_hotkeys: std::collections::BTreeMap::new(),
            action_show: std::collections::BTreeMap::new(),
            allow_window_analysis: true,
            circle_snip: true,
            offer_help: true,
            brain_api: false,
            brain_port: DEFAULT_BRAIN_PORT,
            brain_token: String::new(),
            skin: DEFAULT_SKIN.into(),
            companion_scale: 100,
            visi_figure: DEFAULT_VISI_FIGURE.into(),
            grokbot_mod: DEFAULT_GROKBOT_MOD.into(),
            grokbot_color: DEFAULT_GROKBOT_COLOR.into(),
            muted: false,
            about_me: String::new(),
            voice_id: DEFAULT_VOICE.to_string(),
            user_name: String::new(),
            talk_mode: "hold".into(),
            research_mode: false,
            launch_at_login: false,
            wizard_done: false,
            companion_motion: true,
            show_eyes: false,
            orb_rest_x: None,
            panel_width: DEFAULT_PANEL_WIDTH,
            panel_height: DEFAULT_PANEL_HEIGHT,
            glass_background: true,
            glass_shape: "drops".into(),
            ptt_right_shift: true,
            local_enabled: false,
            local_base_url: default_local_base(),
            local_api_key: String::new(),
            local_model: String::new(),
            local_context_tokens: 0,
            provider_mode: default_provider_mode(),
            subscription_cli_enabled: false,
            cli_provider: default_cli_provider(),
            cli_binary_path: String::new(),
            cli_fallback_to_api: true,
            cli_idle_timeout_secs: DEFAULT_CLI_IDLE_TIMEOUT_SECS,
            cli_provider_paths: std::collections::HashMap::new(),
            cli_custom_args: String::new(),
            companion_provider_overrides: std::collections::HashMap::new(),
            cli_reasoning_effort: default_cli_reasoning_effort(),
            window_meld: true,
            backup_models: Vec::new(),
            backup_auto_return_primary: true,
            dynamic_island_enabled: default_dynamic_island_enabled(),
            dynamic_island_idle_mode: default_dynamic_island_idle_mode(),
            cat_sounds: true,
            cat_show_rig: false,
            chrome_profile_dir: String::new(),
        }
    }
}

impl Settings {
    /// The active chat provider mode after applying the Phase 1 feature flag and backward compatibility.
    pub fn effective_provider_mode(&self) -> &'static str {
        let mode = self.provider_mode.trim();
        if mode.eq_ignore_ascii_case(PROVIDER_LOCAL)
            || (self.local_enabled && !mode.eq_ignore_ascii_case(PROVIDER_SUBSCRIPTION_CLI))
        {
            PROVIDER_LOCAL
        } else if self.subscription_cli_enabled && mode.eq_ignore_ascii_case(PROVIDER_SUBSCRIPTION_CLI) {
            PROVIDER_SUBSCRIPTION_CLI
        } else {
            PROVIDER_API_KEY
        }
    }

    /// Chat is answered by the subscription CLI (Grok Build over ACP).
    pub fn subscription_cli_active(&self) -> bool {
        self.effective_provider_mode() == PROVIDER_SUBSCRIPTION_CLI
    }

    /// Phase 2: resolve which transport answers a chat message.
    /// `companion_override`: None / "" / "inherit" = follow the global provider mode;
    /// "api_key", "local", "subscription_cli", or a flavor ("grok" | "claude" | "codex" | "gemini" | "custom").
    /// Returns (route, flavor) where route is one of PROVIDER_API_KEY / PROVIDER_LOCAL / PROVIDER_SUBSCRIPTION_CLI.
    pub fn resolve_chat_route(&self, companion_override: Option<&str>) -> (&'static str, String) {
        let global_flavor = {
            let f = self.cli_provider.trim().to_ascii_lowercase();
            if f.is_empty() { DEFAULT_CLI_PROVIDER.to_string() } else { f }
        };
        let ov = companion_override.map(|v| v.trim().to_ascii_lowercase()).unwrap_or_default();
        match ov.as_str() {
            "" | "inherit" | "global" | "default" => (self.effective_provider_mode(), global_flavor),
            PROVIDER_API_KEY => (PROVIDER_API_KEY, global_flavor),
            PROVIDER_LOCAL => (PROVIDER_LOCAL, global_flavor),
            PROVIDER_SUBSCRIPTION_CLI => {
                if self.subscription_cli_enabled {
                    (PROVIDER_SUBSCRIPTION_CLI, global_flavor)
                } else {
                    (PROVIDER_API_KEY, global_flavor)
                }
            }
            "grok" | "claude" | "codex" | "gemini" | "custom" => {
                if self.subscription_cli_enabled {
                    (PROVIDER_SUBSCRIPTION_CLI, ov)
                } else {
                    (PROVIDER_API_KEY, ov)
                }
            }
            _ => (self.effective_provider_mode(), global_flavor),
        }
    }

    /// Chat is answered by the local model.
    pub fn local_active(&self) -> bool {
        self.effective_provider_mode() == PROVIDER_LOCAL
            && !self.local_model.trim().is_empty()
            && !self.local_base_url.trim().is_empty()
    }
}

impl Settings {
    /// The global chord for an action: what the user set, else the registry default, "" for none.
    pub fn chord_for(&self, id: &str) -> String {
        if let Some(chord) = self.ability_hotkeys.get(id) {
            return chord.clone();
        }
        crate::actions::get(id).and_then(|def| def.hotkey.clone()).unwrap_or_default()
    }

    /// Trim whitespace. An empty model falls back to [`DEFAULT_MODEL`].
    pub fn normalized(mut self) -> Self {
        self.api_key = self.api_key.trim().to_string();
        self.local_base_url = self.local_base_url.trim().trim_end_matches('/').to_string();
        self.local_api_key = self.local_api_key.trim().to_string();
        self.local_model = self.local_model.trim().to_string();
        let raw_mode = self.provider_mode.trim().to_ascii_lowercase();
        self.provider_mode = match raw_mode.as_str() {
            PROVIDER_LOCAL => {
                self.local_enabled = true;
                PROVIDER_LOCAL.into()
            }
            PROVIDER_SUBSCRIPTION_CLI => {
                self.local_enabled = false;
                PROVIDER_SUBSCRIPTION_CLI.into()
            }
            _ => {
                if self.local_enabled {
                    PROVIDER_LOCAL.into()
                } else {
                    PROVIDER_API_KEY.into()
                }
            }
        };
        let cli_provider = self.cli_provider.trim().to_ascii_lowercase();
        self.cli_provider = if cli_provider.is_empty() {
            DEFAULT_CLI_PROVIDER.into()
        } else {
            cli_provider
        };
        self.cli_binary_path = self.cli_binary_path.trim().to_string();
        self.cli_custom_args = self.cli_custom_args.trim().to_string();
        self.cli_provider_paths = self
            .cli_provider_paths
            .into_iter()
            .filter_map(|(k, v)| {
                let flavor = k.trim().to_ascii_lowercase();
                let v = v.trim().to_string();
                if v.is_empty() || !matches!(flavor.as_str(), "grok" | "claude" | "codex" | "gemini" | "custom") {
                    None
                } else {
                    Some((flavor, v))
                }
            })
            .collect();
        self.companion_provider_overrides = self
            .companion_provider_overrides
            .into_iter()
            .filter_map(|(k, v)| {
                let v = v.trim().to_ascii_lowercase();
                if k.trim().is_empty() || v.is_empty() || v == "inherit" || v == "global" {
                    None
                } else {
                    Some((k.trim().to_string(), v))
                }
            })
            .collect();
        self.cli_idle_timeout_secs = self.cli_idle_timeout_secs.clamp(30, 86_400);
        let effort = self.cli_reasoning_effort.trim().to_ascii_lowercase();
        self.cli_reasoning_effort = match effort.as_str() {
            "medium" | "high" | "xhigh" => effort,
            "deeper" | "deep" => "high".into(),
            _ => "low".into(),
        };
        let model = self.model.trim();
        self.model = if model.is_empty() {
            DEFAULT_MODEL.to_string()
        } else {
            model.to_string()
        };
        self.hotkey_toggle = Self::clean_hotkey(&self.hotkey_toggle, DEFAULT_TOGGLE);
        self.hotkey_talk = Self::clean_hotkey(&self.hotkey_talk, DEFAULT_TALK);
        self.hotkey_snip = Self::clean_hotkey(&self.hotkey_snip, DEFAULT_SNIP);
        self.hotkey_analyze = Self::clean_hotkey(&self.hotkey_analyze, DEFAULT_ANALYZE);
        self.hotkey_palette = Self::clean_hotkey(&self.hotkey_palette, DEFAULT_PALETTE);
        self.hotkey_selection = Self::clean_hotkey(&self.hotkey_selection, DEFAULT_SELECTION);
        // v0.8.8: research is chosen from the words of each request, never a switch.
        self.research_mode = false;
        let id_ok = |id: &str| {
            !id.is_empty() && id.len() <= 48 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
        };
        self.ability_hotkeys.retain(|id, chord| {
            *chord = chord.trim().to_string();
            // v0.8.15: any chord is kept, bare modifiers ("Right Ctrl") included; Windows has the last word.
            // v0.8.20: an empty chord is kept too: it means "no shortcut", even for an action with a default.
            *chord = canonical_chord(chord);
            id_ok(id) && chord.len() <= 64 && !chord.contains('\n')
        });
        self.action_show.retain(|id, _| id_ok(id));
        // The six old fields mirror the list, so an older Sidekix that reads this file still sees them.
        self.hotkey_toggle = self.chord_for("toggle");
        self.hotkey_talk = self.chord_for("talk");
        self.hotkey_snip = self.chord_for("snip");
        self.hotkey_analyze = self.chord_for("analyze");
        self.hotkey_palette = self.chord_for("palette");
        self.hotkey_selection = self.chord_for("selection");
        if self.brain_port < 1024 {
            self.brain_port = DEFAULT_BRAIN_PORT;
        }
        self.brain_token = self.brain_token.trim().to_string();
        let skin = self.skin.trim().to_ascii_lowercase();
        // Removed companions fall back to the default (Grok Bot): the ? Block (v0.8.10) and the nine
        // earlier fluffy friends (v0.8.33).
        let skin = if REMOVED_SKINS.contains(&skin.as_str()) { String::new() } else { skin };
        // The winged flagship companion was saved as "kibo" before it was named Art (since removed).
        let skin = if skin == "kibo" { DEFAULT_SKIN.to_string() } else { skin };
        self.skin = if skin.is_empty() || !skin.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            DEFAULT_SKIN.into()
        } else {
            skin
        };
        self.companion_scale = ((self.companion_scale.clamp(50, 200) + 5) / 10 * 10).clamp(50, 200);
        let figure = self.visi_figure.trim().to_ascii_lowercase();
        self.visi_figure = if VISI_FIGURES.contains(&figure.as_str()) { figure } else { DEFAULT_VISI_FIGURE.into() };
        let gmod = self.grokbot_mod.trim().to_ascii_lowercase();
        self.grokbot_mod = if GROKBOT_MODS.contains(&gmod.as_str()) { gmod } else { DEFAULT_GROKBOT_MOD.into() };
        let gcol = self.grokbot_color.trim().to_ascii_lowercase();
        let valid_hex = gcol.len() == 7 && gcol.starts_with('#') && gcol[1..].chars().all(|c| c.is_ascii_hexdigit());
        self.grokbot_color = if valid_hex { gcol } else { DEFAULT_GROKBOT_COLOR.into() };
        // Seamlessly migrate legacy coloured Grok Bot skins to unified grok-bot + matching colour.
        let legacy_color = match self.skin.as_str() {
            "grok-white" => Some("#f5f7fa"),
            "grok-blue" => Some("#2563eb"),
            "grok-green" => Some("#10b981"),
            "grok-orange" => Some("#f97316"),
            "grok-pink" => Some("#ec4899"),
            "grok-purple" => Some("#7c3aed"),
            _ => None,
        };
        if let Some(col) = legacy_color {
            self.skin = "grok-bot".into();
            if self.grokbot_color == DEFAULT_GROKBOT_COLOR {
                self.grokbot_color = col.into();
            }
        }
        self.about_me = self.about_me.trim().chars().take(2000).collect();
        self.user_name = self.user_name.trim().chars().take(80).collect();
        self.talk_mode = if self.talk_mode.trim() == "toggle" {
            "toggle".into()
        } else {
            "hold".into()
        };
        self.panel_width = self.panel_width.clamp(MIN_PANEL_WIDTH, MAX_PANEL_WIDTH);
        self.panel_height = self.panel_height.clamp(MIN_PANEL_HEIGHT, MAX_PANEL_HEIGHT);
        self.glass_shape = if self.glass_shape.trim().eq_ignore_ascii_case("egg") {
            "egg".into()
        } else {
            "drops".into()
        };
        let voice = self.voice_id.trim();
        self.voice_id = if voice.is_empty() {
            DEFAULT_VOICE.to_string()
        } else {
            voice.chars().take(40).collect()
        };
        self
    }

    /// v0.8.15: a shortcut is kept as saved (trimmed, "Win" written as "Super", which is what the
    /// shortcut parser knows). An empty one means "no shortcut". Only an absurd value falls back.
    /// Before 0.8.15 this silently replaced bare modifiers and anything over 48 characters with the
    /// default on every save and every load, so a rebinding appeared to do nothing.
    fn clean_hotkey(value: &str, fallback: &str) -> String {
        let value = value.trim();
        if value.len() > 64 || value.contains('\n') {
            fallback.to_string()
        } else {
            canonical_chord(value)
        }
    }

pub fn model_error(&self) -> Option<String> {
        let model = self.model.trim();
        if model.is_empty()
            || model.len() > 64
            || !model
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.' || c == '_')
        {
            Some(format!(
                "Model ids look like {DEFAULT_MODEL}. Check xAI's docs and try again."
            ))
        } else {
            None
        }
    }
}

pub fn path(app: &AppHandle) -> Result<std::path::PathBuf, String> {
    let dir = app
        .path()
        .app_config_dir()
        .map_err(|err| format!("Could not find the settings folder: {err}"))?;
    Ok(dir.join("settings.json"))
}

/// v0.8.27: the xAI API key lives in Windows Credential Manager, not in settings.json.
const KEY_SERVICE: &str = "Sidekix";
/// Credential Manager service used before the app was renamed to Sidekix.
const LEGACY_KEY_SERVICE: &str = "Kibo";
const KEY_USER: &str = "xai-api-key";

/// Where the API key is kept. Windows: Credential Manager. Tests use a memory store.
pub trait KeyStore {
    fn get(&self) -> Option<String>;
    fn set(&self, key: &str) -> bool;
    fn clear(&self);
}

pub struct CredentialManager;

impl CredentialManager {
    fn entry() -> Option<keyring::Entry> {
        keyring::Entry::new(KEY_SERVICE, KEY_USER).ok()
    }
}

impl KeyStore for CredentialManager {
    fn get(&self) -> Option<String> {
        if let Some(key) = Self::entry()?.get_password().ok().filter(|key| !key.is_empty()) {
            return Some(key);
        }
        // Carry over the key saved by an earlier install under the old name.
        let old = keyring::Entry::new(LEGACY_KEY_SERVICE, KEY_USER).ok()?.get_password().ok().filter(|key| !key.is_empty())?;
        let _ = Self::set(self, &old);
        Some(old)
    }
    /// Saved only if it reads back the same.
    fn set(&self, key: &str) -> bool {
        let Some(entry) = Self::entry() else { return false };
        entry.set_password(key).is_ok() && entry.get_password().ok().as_deref() == Some(key)
    }
    fn clear(&self) {
        if let Some(entry) = Self::entry() {
            let _ = entry.delete_credential();
        }
    }
}

/// Settings from disk with the API key attached. A key still in settings.json (older versions)
/// is moved to the key store first; once that worked it is blanked in the file and the
/// `settings.json.bak-*` copies, which held it in plain text, are deleted.
pub fn load_with(path: &Path, store: &dyn KeyStore) -> Result<Settings, String> {
    let mut settings = load_from(path)?;
    let on_disk = settings.api_key.trim().to_string();
    if !on_disk.is_empty() {
        if store.set(&on_disk) {
            let mut clean = settings.clone();
            clean.api_key.clear();
            if save_to(path, &clean).is_ok() {
                remove_backups(path);
            }
        }
        // If the store refused, the key stays in the file and keeps working.
    } else if let Some(key) = store.get() {
        settings.api_key = key;
    }
    Ok(settings)
}

/// Save settings with the key in the key store and an empty key in the file. If the store
/// refuses, the key goes to the file instead so it is never lost.
pub fn save_with(path: &Path, settings: &Settings, store: &dyn KeyStore) -> Result<(), String> {
    let mut disk = settings.clone();
    let key = settings.api_key.trim();
    if key.is_empty() {
        store.clear();
    } else if store.set(key) {
        disk.api_key.clear();
    }
    save_to(path, &disk)
}

/// Delete `settings.json.bak-*` next to the settings file. Returns how many went.
pub fn remove_backups(path: &Path) -> usize {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name().and_then(|n| n.to_str())) else { return 0 };
    let prefix = format!("{name}.bak");
    let Ok(entries) = fs::read_dir(dir) else { return 0 };
    entries
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with(&prefix))
        .filter(|entry| fs::remove_file(entry.path()).is_ok())
        .count()
}

/// For the ignored live tests: the settings file plus the stored key.
pub fn load_stored(path: &Path) -> Result<Settings, String> {
    load_with(path, &CredentialManager)
}

pub fn load(app: &AppHandle) -> Result<Settings, String> {
    load_with(&path(app)?, &CredentialManager)
}

pub fn save(app: &AppHandle, settings: &Settings) -> Result<(), String> {
    save_with(&path(app)?, settings, &CredentialManager)
}

pub fn load_from(path: &Path) -> Result<Settings, String> {
    if !path.exists() {
        return Ok(Settings::default());
    }
    let text = fs::read_to_string(path).map_err(|err| format!("Could not read settings: {err}"))?;
    let mut settings: Settings = serde_json::from_str(&text).map_err(|_| {
        format!(
            "Settings file is damaged ({}). Delete that file and save the key again.",
            path.display()
        )
    })?;
    // Tidy what is on disk (trim, "Win" to "Super"); only absurd values fall back to the defaults.
    settings.hotkey_toggle = Settings::clean_hotkey(&settings.hotkey_toggle, DEFAULT_TOGGLE);
    settings.hotkey_talk = Settings::clean_hotkey(&settings.hotkey_talk, DEFAULT_TALK);
    settings.hotkey_snip = Settings::clean_hotkey(&settings.hotkey_snip, DEFAULT_SNIP);
    settings.hotkey_analyze = Settings::clean_hotkey(&settings.hotkey_analyze, DEFAULT_ANALYZE);
    settings.hotkey_selection = Settings::clean_hotkey(&settings.hotkey_selection, DEFAULT_SELECTION);
    if settings.hotkeys_version < 1 {
        migrate_hotkeys(path, &mut settings);
    }
    if settings.hotkeys_version < 2 {
        migrate_to_actions(path, &mut settings);
    }
    Ok(settings)
}

/// v0.8.8 moves the shortcuts to Ctrl+Alt+S / A / E / O, once. The old file is kept next to it.
fn migrate_hotkeys(path: &Path, settings: &mut Settings) {
    let backup = path.with_file_name("settings.json.bak-v087");
    if !backup.exists() {
        let _ = fs::copy(path, &backup);
    }
    settings.hotkey_toggle = DEFAULT_TOGGLE.to_string();
    settings.hotkey_snip = DEFAULT_SNIP.to_string();
    settings.hotkey_analyze = DEFAULT_ANALYZE.to_string();
    settings.hotkey_selection = DEFAULT_SELECTION.to_string();
    settings.research_mode = false;
    // The clipboard abilities and the research switch are gone.
    for id in ["summarize", "explain", "translate", "research"] {
        settings.ability_hotkeys.remove(id);
    }
    // A chord can only belong to one ability: free any that now clash.
    let taken = [
        settings.hotkey_toggle.clone(),
        settings.hotkey_snip.clone(),
        settings.hotkey_analyze.clone(),
        settings.hotkey_selection.clone(),
    ];
    settings.ability_hotkeys.retain(|_, chord| !taken.iter().any(|t| t.eq_ignore_ascii_case(chord)));
    settings.hotkeys_version = 1;
    let _ = save_to(path, settings);
}

/// v0.8.20 moves the six built-in shortcut fields into `ability_hotkeys`, once, so nothing the user set
/// is lost. The old file is kept next to it. A field still on its default needs no entry; a cleared
/// field (empty) becomes an explicit "no shortcut".
fn migrate_to_actions(path: &Path, settings: &mut Settings) {
    let backup = path.with_file_name("settings.json.bak-v0819");
    if !backup.exists() {
        let _ = fs::copy(path, &backup);
    }
    // Names the old page registry used.
    for (old, new) in [("voice", "talk"), ("open-panel", "toggle-panel")] {
        if let Some(chord) = settings.ability_hotkeys.remove(old) {
            settings.ability_hotkeys.entry(new.to_string()).or_insert(chord);
        }
    }
    let legacy = [
        ("toggle", settings.hotkey_toggle.clone(), DEFAULT_TOGGLE),
        ("talk", settings.hotkey_talk.clone(), DEFAULT_TALK),
        ("snip", settings.hotkey_snip.clone(), DEFAULT_SNIP),
        ("analyze", settings.hotkey_analyze.clone(), DEFAULT_ANALYZE),
        ("palette", settings.hotkey_palette.clone(), DEFAULT_PALETTE),
        ("selection", settings.hotkey_selection.clone(), DEFAULT_SELECTION),
    ];
    for (id, value, default) in legacy {
        let value = canonical_chord(value.trim());
        if value != canonical_chord(default) {
            settings.ability_hotkeys.entry(id.to_string()).or_insert(value);
        }
    }
    settings.hotkeys_version = 2;
    let _ = save_to(path, settings);
}

pub fn save_to(path: &Path, settings: &Settings) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("Could not create the settings folder: {err}"))?;
    }
    let json = serde_json::to_vec_pretty(settings)
        .map_err(|err| format!("Could not write settings: {err}"))?;

    // On Unix, create the file so only this user can read it. On Windows the
    // file sits in the user's own AppData folder, which other users cannot read.
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(path)
        .map_err(|err| format!("Could not write settings: {err}"))?;
    file.write_all(&json)
        .map_err(|err| format!("Could not write settings: {err}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

#[tauri::command]
pub fn get_settings(app: AppHandle) -> Result<Settings, String> {
    load(&app)
}

pub fn store(app: &AppHandle, settings: Settings) -> Result<Settings, String> {
    let settings = settings.normalized();
    if let Some(message) = settings.model_error() {
        return Err(message);
    }
    save(&app, &settings)?;
    Ok(settings)
}

/// "Win+K" and "Windows+K" are written "Super+K": the global-shortcut parser has no "Win".
/// Bare modifiers ("Right Ctrl") and everything else pass through untouched.
pub fn canonical_chord(value: &str) -> String {
    let value = value.trim();
    if !value.contains('+') {
        return value.to_string();
    }
    value
        .split('+')
        .map(|part| {
            let part = part.trim();
            match part.to_ascii_lowercase().as_str() {
                "win" | "windows" | "meta" | "cmd" | "command" => "Super".to_string(),
                "control" => "Ctrl".to_string(),
                "option" => "Alt".to_string(),
                _ => part.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join("+")
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    struct Memory {
        key: Mutex<Option<String>>,
        works: bool,
    }
    impl Memory {
        fn new(works: bool) -> Self {
            Memory { key: Mutex::new(None), works }
        }
    }
    impl KeyStore for Memory {
        fn get(&self) -> Option<String> {
            self.key.lock().unwrap().clone()
        }
        fn set(&self, key: &str) -> bool {
            if self.works {
                *self.key.lock().unwrap() = Some(key.to_string());
            }
            self.works
        }
        fn clear(&self) {
            *self.key.lock().unwrap() = None;
        }
    }

    fn temp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("sidekix-key-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn shipping_companions_are_kept_and_removed_ones_fall_back() {
        for id in ["tama", "grok-bot", "visi", "tension", "inok-blue", "wink-beats"] {
            let settings = Settings { skin: format!(" {} ", id.to_uppercase()), ..Settings::default() }.normalized();
            assert_eq!(settings.skin, id, "{id} is a shipping companion and must not fall back");
        }
        let old = Settings { skin: "mikan".into(), ..Settings::default() }.normalized();
        assert_eq!(old.skin, DEFAULT_SKIN);
        for id in ["art", "ditto", "droid", "wink-tilt", "wink-giddy", "kibo"] {
            let removed = Settings { skin: format!(" {} ", id.to_uppercase()), ..Settings::default() }.normalized();
            assert_eq!(removed.skin, DEFAULT_SKIN, "{id} was removed and must fall back to the default");
        }
        assert_eq!(DEFAULT_SKIN, "grok-bot", "Grok Bot is the default");
        let blank = Settings { skin: String::new(), ..Settings::default() }.normalized();
        assert_eq!(blank.skin, "grok-bot");
    }

    #[test]
    fn the_visi_look_is_one_of_its_seven_figures() {
        assert_eq!(Settings::default().normalized().visi_figure, "visitor");
        for figure in VISI_FIGURES {
            let settings = Settings { visi_figure: format!(" {} ", figure.to_uppercase()), ..Settings::default() }.normalized();
            assert_eq!(settings.visi_figure, *figure);
        }
        let unknown = Settings { visi_figure: "goblin".into(), ..Settings::default() }.normalized();
        assert_eq!(unknown.visi_figure, DEFAULT_VISI_FIGURE);
        // An older settings file has no visiFigure key.
        let old: Settings = serde_json::from_str(r#"{"skin":"visi"}"#).unwrap();
        assert_eq!(old.normalized().visi_figure, "visitor");
    }

    #[test]
    fn an_old_file_with_the_wake_word_still_loads() {
        let dir = temp("wake");
        let path = dir.join("settings.json");
        save_to(&path, &Settings { hotkeys_version: 2, ..Settings::default() }).unwrap();
        let mut json: serde_json::Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        json["wakeWord"] = serde_json::Value::Bool(true);
        fs::write(&path, json.to_string()).unwrap();
        let loaded = load_from(&path).expect("loads without the wake word field");
        assert!(loaded.ptt_right_shift, "Right Shift push-to-talk stays on by default");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_key_moves_to_the_store_and_the_backups_go() {
        let dir = temp("migrate");
        let path = dir.join("settings.json");
        let old = Settings { api_key: "secret-key-value-1234".into(), user_name: "Pat".into(), hotkeys_version: 2, ..Settings::default() };
        save_to(&path, &old).unwrap();
        for name in ["settings.json.bak-v087", "settings.json.bak-v0819", "history.json.bak-v087"] {
            fs::write(dir.join(name), fs::read(&path).unwrap()).unwrap();
        }
        let store = Memory::new(true);
        let loaded = load_with(&path, &store).unwrap();
        assert_eq!(loaded.api_key, "secret-key-value-1234", "reads still work");
        assert_eq!(loaded.user_name, "Pat");
        assert_eq!(store.get().as_deref(), Some("secret-key-value-1234"));
        assert!(!fs::read_to_string(&path).unwrap().contains("secret-key-value"), "gone from the file");
        assert!(!dir.join("settings.json.bak-v087").exists() && !dir.join("settings.json.bak-v0819").exists());
        assert!(dir.join("history.json.bak-v087").exists(), "other files are left alone");
        // Next launch: the file has no key, the store supplies it.
        assert_eq!(load_with(&path, &store).unwrap().api_key, "secret-key-value-1234");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn saving_keeps_the_key_out_of_the_file_and_clearing_removes_it() {
        let dir = temp("save");
        let path = dir.join("settings.json");
        let store = Memory::new(true);
        let settings = Settings { api_key: "  new-key-abcdef123456 ".into(), hotkeys_version: 2, ..Settings::default() };
        save_with(&path, &settings, &store).unwrap();
        assert!(!fs::read_to_string(&path).unwrap().contains("new-key"));
        assert_eq!(store.get().as_deref(), Some("new-key-abcdef123456"));
        assert_eq!(load_with(&path, &store).unwrap().api_key, "new-key-abcdef123456");
        save_with(&path, &Settings { hotkeys_version: 2, ..Settings::default() }, &store).unwrap();
        assert_eq!(store.get(), None);
        assert_eq!(load_with(&path, &store).unwrap().api_key, "");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn if_the_store_refuses_the_key_stays_in_the_file() {
        let dir = temp("refuse");
        let path = dir.join("settings.json");
        let store = Memory::new(false);
        save_with(&path, &Settings { api_key: "keep-me-1234567890".into(), hotkeys_version: 2, ..Settings::default() }, &store).unwrap();
        assert!(fs::read_to_string(&path).unwrap().contains("keep-me-1234567890"));
        fs::write(dir.join("settings.json.bak-v0819"), "x").unwrap();
        assert_eq!(load_with(&path, &store).unwrap().api_key, "keep-me-1234567890");
        assert!(dir.join("settings.json.bak-v0819").exists(), "backups stay while the key is still in the file");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn any_chord_is_kept_not_reset_to_the_default() {
        let mut settings = Settings::default();
        settings.ability_hotkeys.insert("talk".into(), "Right Shift".into());
        settings.ability_hotkeys.insert("snip".into(), "F9".into());
        settings.ability_hotkeys.insert("toggle".into(), "".into());
        settings.ability_hotkeys.insert("palette".into(), "Win+K".into());
        settings.ability_hotkeys.insert("new-chat".into(), "Left Ctrl".into());
        settings.ability_hotkeys.insert("settings".into(), "MediaPlayPause".into());
        let kept = settings.normalized();
        assert_eq!(kept.chord_for("talk"), "Right Shift");
        assert_eq!(kept.chord_for("snip"), "F9");
        // Cleared stays cleared even though the action has a default.
        assert_eq!(kept.chord_for("toggle"), "");
        assert_eq!(kept.chord_for("palette"), "Super+K");
        assert_eq!(kept.chord_for("analyze"), DEFAULT_ANALYZE);
        assert_eq!(kept.chord_for("new-chat"), "Left Ctrl");
        assert_eq!(kept.chord_for("settings"), "MediaPlayPause");
        // The old fields follow the list.
        assert_eq!(kept.hotkey_talk, "Right Shift");
        assert_eq!(kept.hotkey_snip, "F9");
        assert_eq!(kept.hotkey_toggle, "");
        assert_eq!(kept.hotkey_palette, "Super+K");
        assert_eq!(kept.hotkey_analyze, DEFAULT_ANALYZE);
    }

    #[test]
    fn old_shortcut_fields_move_into_the_list_once_and_are_backed_up() {
        let dir = std::env::temp_dir().join(format!("orb-migrate-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        // A v0.8.19 file: version 1, talk moved to Right Ctrl, snip left alone, toggle cleared,
        // one extra binding under an old id.
        fs::write(
            &path,
            r#"{"apiKey":"k","hotkeysVersion":1,"hotkeyTalk":"Right Ctrl","hotkeySnip":"Ctrl+Alt+S","hotkeyToggle":"","hotkeyAnalyze":"Ctrl+Alt+A","hotkeySelection":"F8","hotkeyPalette":"Ctrl+Shift+K","abilityHotkeys":{"open-panel":"F7","new-chat":"F6"}}"#,
        )
        .unwrap();
        let loaded = load_from(&path).unwrap();
        assert_eq!(loaded.hotkeys_version, 2);
        assert_eq!(loaded.chord_for("talk"), "Right Ctrl");
        assert_eq!(loaded.chord_for("toggle"), "");
        assert_eq!(loaded.chord_for("selection"), "F8");
        assert_eq!(loaded.chord_for("snip"), DEFAULT_SNIP);
        assert_eq!(loaded.chord_for("toggle-panel"), "F7");
        assert_eq!(loaded.chord_for("new-chat"), "F6");
        assert!(!loaded.ability_hotkeys.contains_key("open-panel"));
        assert!(!loaded.ability_hotkeys.contains_key("snip"));
        assert!(dir.join("settings.json.bak-v0819").exists());
        // Loading again changes nothing.
        let again = load_from(&path).unwrap();
        assert_eq!(again.ability_hotkeys, loaded.ability_hotkeys);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn show_flags_keep_only_sane_ids() {
        let mut settings = Settings::default();
        settings.action_show.insert("pc-stats".into(), false);
        settings.action_show.insert("bad id!".into(), true);
        let kept = settings.normalized();
        assert_eq!(kept.action_show.get("pc-stats"), Some(&false));
        assert!(!kept.action_show.contains_key("bad id!"));
    }

    use super::*;

    #[test]
    fn missing_file_uses_the_current_grok_model() {
        let path =
            std::env::temp_dir().join(format!("orb-missing-{}-settings.json", std::process::id()));
        let _ = fs::remove_file(&path);
        let settings = load_from(&path).unwrap();
        assert_eq!(settings.model, DEFAULT_MODEL);
        assert!(settings.api_key.is_empty());
        assert!(settings.autohide_fullscreen);
    }

    #[test]
    fn roundtrip_keeps_the_key_on_disk() {
        let dir = std::env::temp_dir().join(format!("orb-settings-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        let settings = Settings {
            api_key: "test-key".into(),
            model: " grok-4.7 ".into(),
            autohide_fullscreen: false,
            ..Settings::default()
        }
        .normalized();
        save_to(&path, &settings).unwrap();
        let loaded = load_from(&path).unwrap();
        assert_eq!(loaded, settings);
        assert_eq!(loaded.model, "grok-4.7");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn old_settings_file_picks_up_new_defaults() {
        let path = std::env::temp_dir().join(format!("orb-old-{}-settings.json", std::process::id()));
        fs::write(
            &path,
            r#"{"apiKey":"k","model":"grok-4.7","autohideFullscreen":true}"#,
        )
        .unwrap();
        let settings = load_from(&path).unwrap();
        assert_eq!(settings.hotkey_talk, DEFAULT_TALK);
        assert!(settings.about_me.is_empty());
        assert!(!settings.wizard_done);
        assert!(!settings.muted);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn rejects_a_model_id_with_spaces() {
        let settings = Settings {
            model: "grok 4".into(),
            ..Settings::default()
        };
        assert!(settings.model_error().is_some());
    }

    #[test]
    fn subscription_cli_defaults_and_feature_flag_gating() {
        // Older settings.json without any Phase 1 fields deserializes cleanly to api_key default.
        let legacy: Settings = serde_json::from_str::<Settings>(r#"{"apiKey":"xai-test"}"#).unwrap().normalized();
        assert_eq!(legacy.provider_mode, PROVIDER_API_KEY);
        assert!(!legacy.subscription_cli_enabled);
        assert_eq!(legacy.cli_provider, DEFAULT_CLI_PROVIDER);
        assert!(legacy.cli_binary_path.is_empty());
        assert!(legacy.cli_fallback_to_api);
        assert_eq!(legacy.cli_idle_timeout_secs, DEFAULT_CLI_IDLE_TIMEOUT_SECS);
        assert_eq!(legacy.effective_provider_mode(), PROVIDER_API_KEY);
        assert!(!legacy.subscription_cli_active());

        // Legacy localEnabled: true without providerMode stays on local mode.
        let legacy_local: Settings =
            serde_json::from_str::<Settings>(r#"{"localEnabled":true,"localModel":"llama-3"}"#)
                .unwrap()
                .normalized();
        assert_eq!(legacy_local.provider_mode, PROVIDER_LOCAL);
        assert!(legacy_local.local_active());
        assert_eq!(legacy_local.effective_provider_mode(), PROVIDER_LOCAL);

        // When feature flag is false, subscription_cli is gated and falls back cleanly to api_key.
        let gated = Settings {
            provider_mode: PROVIDER_SUBSCRIPTION_CLI.into(),
            subscription_cli_enabled: false,
            ..Settings::default()
        }
        .normalized();
        assert_eq!(gated.provider_mode, PROVIDER_SUBSCRIPTION_CLI);
        assert!(!gated.subscription_cli_active());
        assert_eq!(gated.effective_provider_mode(), PROVIDER_API_KEY);

        // When feature flag is true, subscription_cli is active.
        let active = Settings {
            provider_mode: " SUBSCRIPTION_CLI ".into(),
            subscription_cli_enabled: true,
            cli_idle_timeout_secs: 5,
            ..Settings::default()
        }
        .normalized();
        assert_eq!(active.provider_mode, PROVIDER_SUBSCRIPTION_CLI);
        assert!(active.subscription_cli_active());
        assert_eq!(active.effective_provider_mode(), PROVIDER_SUBSCRIPTION_CLI);
        assert_eq!(active.cli_idle_timeout_secs, 30);
    }
    #[test]
    fn phase2_settings_backward_compatible_with_phase1_json() {
        let phase1 = r#"{
            "providerMode": "subscription_cli",
            "subscriptionCliEnabled": true,
            "cliProvider": "grok",
            "cliBinaryPath": "/Users/artwork/.local/bin/grok",
            "cliFallbackToApi": true,
            "cliIdleTimeoutSecs": 600
        }"#;
        let s: Settings = serde_json::from_str(phase1).expect("phase1 json parses");
        let s = s.normalized();
        assert_eq!(s.provider_mode, PROVIDER_SUBSCRIPTION_CLI);
        assert!(s.subscription_cli_active());
        assert_eq!(s.cli_provider, "grok");
        assert_eq!(s.cli_binary_path, "/Users/artwork/.local/bin/grok");
        assert_eq!(s.cli_idle_timeout_secs, 600);
        assert!(s.cli_provider_paths.is_empty());
        assert!(s.cli_custom_args.is_empty());
        assert!(s.companion_provider_overrides.is_empty());
        assert_eq!(s.resolve_chat_route(None), (PROVIDER_SUBSCRIPTION_CLI, "grok".to_string()));

        // Round-trips with camelCase names the UI uses.
        let json = serde_json::to_value(&s).unwrap();
        assert!(json.get("cliProviderPaths").is_some());
        assert!(json.get("cliCustomArgs").is_some());
        assert!(json.get("companionProviderOverrides").is_some());
    }

    #[test]
    fn phase2_per_companion_provider_override_resolution() {
        let base = Settings {
            provider_mode: PROVIDER_SUBSCRIPTION_CLI.into(),
            subscription_cli_enabled: true,
            cli_provider: "grok".into(),
            ..Settings::default()
        }
        .normalized();
        // Inherit global.
        assert_eq!(base.resolve_chat_route(None), (PROVIDER_SUBSCRIPTION_CLI, "grok".to_string()));
        assert_eq!(base.resolve_chat_route(Some("inherit")), (PROVIDER_SUBSCRIPTION_CLI, "grok".to_string()));
        // Companion overrides.
        assert_eq!(base.resolve_chat_route(Some("claude")), (PROVIDER_SUBSCRIPTION_CLI, "claude".to_string()));
        assert_eq!(base.resolve_chat_route(Some("Codex")), (PROVIDER_SUBSCRIPTION_CLI, "codex".to_string()));
        assert_eq!(base.resolve_chat_route(Some("custom")).0, PROVIDER_SUBSCRIPTION_CLI);
        assert_eq!(base.resolve_chat_route(Some("api_key")).0, PROVIDER_API_KEY);
        assert_eq!(base.resolve_chat_route(Some("local")).0, PROVIDER_LOCAL);
        assert_eq!(base.resolve_chat_route(Some("nonsense")), (PROVIDER_SUBSCRIPTION_CLI, "grok".to_string()));

        // Global API mode, companion picks Gemini.
        let api = Settings { provider_mode: PROVIDER_API_KEY.into(), subscription_cli_enabled: true, ..Settings::default() }.normalized();
        assert_eq!(api.resolve_chat_route(None).0, PROVIDER_API_KEY);
        assert_eq!(api.resolve_chat_route(Some("gemini")), (PROVIDER_SUBSCRIPTION_CLI, "gemini".to_string()));

        // Feature flag off gates companion CLI overrides too.
        let gated = Settings { subscription_cli_enabled: false, ..base.clone() }.normalized();
        assert_eq!(gated.resolve_chat_route(Some("claude")).0, PROVIDER_API_KEY);

        // Normalization drops blank / inherit / unknown-flavor entries.
        let mut messy = base.clone();
        messy.companion_provider_overrides.insert("buddy-1".into(), " Claude ".into());
        messy.companion_provider_overrides.insert("buddy-2".into(), "inherit".into());
        messy.companion_provider_overrides.insert("buddy-3".into(), "".into());
        messy.cli_provider_paths.insert("Claude".into(), " /opt/claude ".into());
        messy.cli_provider_paths.insert("bogus".into(), "/x".into());
        messy.cli_provider_paths.insert("codex".into(), "  ".into());
        let clean = messy.normalized();
        assert_eq!(clean.companion_provider_overrides.get("buddy-1").map(String::as_str), Some("claude"));
        assert_eq!(clean.companion_provider_overrides.len(), 1);
        assert_eq!(clean.cli_provider_paths.get("claude").map(String::as_str), Some("/opt/claude"));
        assert_eq!(clean.cli_provider_paths.len(), 1);
    }
}

fn yes() -> bool {
    true
}

#[cfg(test)]
mod phase_a4_tests {
    use super::*;

    #[test]
    fn backward_compatible_settings_deserialize_without_backup_models() {
        let legacy = r#"{"model":"grok-4.7","providerMode":"subscription_cli","subscriptionCliEnabled":true}"#;
        let parsed: Settings = serde_json::from_str(legacy).expect("legacy settings deserialize");
        assert!(parsed.backup_models.is_empty());
        assert!(parsed.backup_auto_return_primary);

        let with_backups = r#"{"backupModels":[{"provider":"claude","model":""},{"provider":"api_key","model":"grok-4.7"}],"backupAutoReturnPrimary":false}"#;
        let parsed2: Settings = serde_json::from_str(with_backups).expect("backup settings deserialize");
        assert_eq!(parsed2.backup_models.len(), 2);
        assert_eq!(parsed2.backup_models[0].provider, "claude");
        assert_eq!(parsed2.backup_models[1].model, "grok-4.7");
        assert!(!parsed2.backup_auto_return_primary);
    }
}
