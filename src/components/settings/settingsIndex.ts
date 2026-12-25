import type { SettingsIconName } from "./SettingsPrimitives";

export type SettingsPageId =
  | "companion"
  | "voice"
  | "account"
  | "instant"
  | "shortcuts"
  | "permissions"
  | "connectors"
  | "advanced";

export type SettingsSectionId = SettingsPageId | "about";

export interface SettingsNavItem {
  id: SettingsPageId;
  title: string;
  shortTitle: string;
  hint: string;
  icon: SettingsIconName;
  group: "Companion" | "Intelligence & Actions" | "Connections & Privacy" | "System";
  autoSaves?: boolean;
}

export const NAV_ITEMS: SettingsNavItem[] = [
  {
    id: "companion",
    title: "Companion",
    shortTitle: "Companion",
    hint: "Character, appearance, Dynamic Island notch strip, and personal context.",
    icon: "companion",
    group: "Companion",
  },
  {
    id: "voice",
    title: "Voice",
    shortTitle: "Voice",
    hint: "Spoken replies, voice selection, and push-to-talk shortcuts.",
    icon: "voice",
    group: "Companion",
  },
  {
    id: "account",
    title: "AI & Models",
    shortTitle: "AI",
    hint: "Provider mode (API, Subscription CLI, or Local), model selection, and fallback.",
    icon: "ai",
    group: "Intelligence & Actions",
  },
  {
    id: "instant",
    title: "Instant Actions",
    shortTitle: "Instant",
    hint: "Zero-token local shortcuts, app recipes, and execution tiers.",
    icon: "instant",
    group: "Intelligence & Actions",
    autoSaves: true,
  },
  {
    id: "shortcuts",
    title: "Shortcuts",
    shortTitle: "Shortcuts",
    hint: "Global keyboard shortcuts and quick action buttons.",
    icon: "shortcuts",
    group: "Intelligence & Actions",
    autoSaves: true,
  },
  {
    id: "permissions",
    title: "Permissions",
    shortTitle: "Permissions",
    hint: "macOS system privacy panes, workspace boundaries, and tool rules.",
    icon: "permissions",
    group: "Connections & Privacy",
    autoSaves: true,
  },
  {
    id: "connectors",
    title: "Connectors",
    shortTitle: "Connectors",
    hint: "MCP servers that extend Sidekix with external tools.",
    icon: "connectors",
    group: "Connections & Privacy",
    autoSaves: true,
  },
  {
    id: "advanced",
    title: "System",
    shortTitle: "System",
    hint: "Startup behavior, screen helpers, local Brain API, and reset actions.",
    icon: "system",
    group: "System",
  },
];

export const NAV_GROUPS: SettingsNavItem["group"][] = [
  "Companion",
  "Intelligence & Actions",
  "Connections & Privacy",
  "System",
];

export function normalizePageId(id?: SettingsSectionId): SettingsPageId {
  if (!id || id === "about") return "companion";
  return id;
}

export interface SettingSearchEntry {
  id: string;
  page: SettingsPageId;
  disclosureId?: string;
  title: string;
  description: string;
  keywords: string;
}

export const SETTINGS_INDEX: SettingSearchEntry[] = [
  // Companion
  { id: "character-picker", page: "companion", title: "Character", description: "Choose your desktop companion character", keywords: "skin avatar orb grok cat tama visi fluffy tension wink" },
  { id: "character-customize", page: "companion", disclosureId: "character-customize", title: "Character customization & previews", description: "Grok Bot color, 3D mod, cat sounds, Visi look, and Fluffy feelings", keywords: "color hex hsl 3d mod rig meow feelings gestures preview" },
  { id: "desktop-crew", page: "companion", title: "Desktop crew", description: "Manage spawned desktop sidekicks", keywords: "buddies crew spawn dismiss" },
  { id: "meld-setting", page: "companion", title: "Meld onto windows", description: "Attach companions onto application windows", keywords: "latch attach window meld" },
  { id: "flame-aura", page: "companion", title: "Volumetric Flame Aura", description: "Halo 3 Recon-style WebGL plasma fire around Grok Bot", keywords: "flame fire aura recon webgl glow solar plasma" },
  { id: "dynamic-island-enabled", page: "companion", title: "Dynamic Island notch strip", description: "MacBook notch live alerts, FTS5 search, and drag-to-chat", keywords: "notch island strip macos haptics" },
  { id: "dynamic-island-idle", page: "companion", title: "Dynamic Island when idle", description: "Hug notch or hide when idle", keywords: "notch idle hide" },
  { id: "companion-scale", page: "companion", title: "Companion size", description: "Scale companion from 50% to 200%", keywords: "size scale zoom big small" },
  { id: "companion-motion", page: "companion", title: "Companion motion", description: "Toss the orb around and let it settle", keywords: "physics toss motion calm" },
  { id: "show-eyes", page: "companion", title: "Show eyes on the orb", description: "Toggle expressive eyes on the companion orb", keywords: "eyes face orb" },
  { id: "glass-background", page: "companion", title: "Ambient glass background", description: "Drifting light orbs or grain glow behind chat", keywords: "glass glow theme drift halo background" },
  { id: "about-me", page: "companion", title: "About me", description: "Personal context sent with every message", keywords: "profile bio context prompt about" },

  // Voice
  { id: "voice-responses", page: "voice", title: "Voice responses", description: "Read assistant replies aloud", keywords: "mute tts speak audio sound" },
  { id: "voice", page: "voice", title: "Voice", description: "Select xAI text-to-speech voice", keywords: "eve ara rex sal leo voice speaker" },
  { id: "ptt-right-shift", page: "voice", title: "Push-to-Talk (Hold Right Shift)", description: "Hold Right Shift anywhere to talk", keywords: "ptt microphone shift dictation" },
  { id: "talk-mode", page: "voice", title: "Tap Right Shift to toggle", description: "Tap to start and stop talking instead of holding", keywords: "toggle hold right shift talk" },

  // AI & Models
  { id: "provider-mode", page: "account", title: "Provider mode", description: "Direct xAI API key, Subscription CLI, or Local model", keywords: "account api key subscription cli local lm studio ollama" },
  { id: "cli-provider", page: "account", title: "Subscription CLI provider", description: "Select CLI flavor, login status, speed, and restart session", keywords: "grok claude codex gemini acp login warm session" },
  { id: "cli-advanced", page: "account", disclosureId: "cli-advanced", title: "CLI binary path & custom arguments", description: "Override executable path or ACP flags", keywords: "binary path args flags acp" },
  { id: "local-model", page: "account", title: "Local model", description: "Configure LM Studio, Ollama, or custom OpenAI-compatible server", keywords: "local llm lmstudio ollama endpoint" },
  { id: "api-key", page: "account", title: "xAI API key", description: "API key for direct chat, fallback, and voice", keywords: "xai console key secret fallback" },
  { id: "model", page: "account", title: "Default Grok model", description: "Choose grok-4.7 or another API model", keywords: "grok-4.7 grok-4.6 model llm" },

  // Instant Actions
  { id: "instant-actions-list", page: "instant", title: "Your Instant Actions", description: "Search, filter, toggle, test, or create zero-token shortcuts", keywords: "instant macro cdp stockfish storm recipe" },
  { id: "instant-chrome-profile", page: "instant", disclosureId: "instant-chrome-profile", title: "Chrome profile for Instant Actions", description: "Choose default or custom browser profile", keywords: "chrome browser profile" },
  { id: "instant-discovery", page: "instant", disclosureId: "instant-discovery", title: "App Discovery & Recipe Packs", description: "Scan installed apps and install one-click recipe packs", keywords: "discover apps packs recipes install" },

  // Shortcuts
  { id: "actions-shortcuts", page: "shortcuts", title: "Actions & Shortcuts", description: "Bind global hotkeys and toggle quick buttons", keywords: "hotkey keybind shortcut command palette" },

  // Permissions
  { id: "perm-macos", page: "permissions", title: "macOS System Permissions", description: "Screen Recording, Accessibility, Microphone, App Management", keywords: "macos privacy screen accessibility mic app management grant" },
  { id: "perm-workspace", page: "permissions", title: "Workspace & file rules", description: "Set workspace folder and read/write/replace rules", keywords: "workspace folder read write replace files" },
  { id: "perm-tools", page: "permissions", disclosureId: "perm-tools", title: "Tool permissions", description: "Allow, ask, or disable individual Sidekix tools", keywords: "tools shell browser act" },
  { id: "perm-overrides", page: "permissions", disclosureId: "perm-overrides", title: "Task & learned allows", description: "Inspect active task overrides and remembered site permissions", keywords: "learned allows overrides sites" },

  // Connectors
  { id: "connectors-mcp", page: "connectors", title: "MCP Connectors", description: "Add, test, import, or configure MCP servers", keywords: "mcp server stdio http oauth connectors" },

  // System
  { id: "autohide", page: "advanced", title: "Fade out in fullscreen", description: "Hide companion when a fullscreen app is active", keywords: "fullscreen hide fade" },
  { id: "login-start", page: "advanced", title: "Start Sidekix at login", description: "Launch automatically when you sign in", keywords: "startup autostart login boot" },
  { id: "allow-analysis", page: "advanced", title: "Allow window analysis", description: "Permit capturing a window when you ask", keywords: "screenshot vision window capture" },
  { id: "circle-snip", page: "advanced", title: "Circle to snip", description: "Draw a circle on screen to capture and ask", keywords: "snip draw capture screenshot" },
  { id: "offer-help", page: "advanced", title: "Offer help automatically", description: "Let Sidekix offer help when something goes wrong", keywords: "proactive help errors" },
  { id: "brain-api", page: "advanced", disclosureId: "brain-api", title: "Local Brain API", description: "Expose local HTTP endpoint and token for other apps", keywords: "brain api port token 7741 localhost" },
  { id: "danger-zone", page: "advanced", title: "Clear history & Quit Sidekix", description: "Clear chat history or quit the application", keywords: "clear delete reset history quit exit danger" },
];

export function searchSettings(query: string): SettingSearchEntry[] {
  const q = query.trim().toLowerCase();
  if (!q) return [];
  const terms = q.split(/\s+/).filter(Boolean);
  return SETTINGS_INDEX.filter((item) => {
    const hay = `${item.title} ${item.description} ${item.keywords} ${item.page}`.toLowerCase();
    return terms.every((t) => hay.includes(t));
  });
}
