// v0.8.20: the one list of everything Sidekix can do.
//
// The list itself is src/actions.json (id, label, icon, category, default shortcut, quick button,
// dropdown, voice phrases). Rust embeds the same file (src-tauri/src/actions.rs), so the two sides
// can't disagree. This file adds the page half: the icons, and what each action does (App.tsx
// supplies those handlers). Hotkeys, quick buttons, the dropdown after a snip or window capture,
// voice commands and the command palette all run an action by id through here.

import type { HugeiconsIcon } from "@hugeicons/react";
import {
  AccountSetting01Icon,
  AiViewIcon,
  ArrowTurnBackwardIcon,
  Attachment01Icon,
  BubbleChatIcon,
  CommandIcon,
  ComputerIcon,
  CpuIcon,
  CursorPointer01Icon,
  Delete02Icon,
  Download04Icon,
  FolderRemoveIcon,
  FullScreenIcon,
  GridViewIcon,
  InformationCircleIcon,
  KeyboardIcon,
  Layers01Icon,
  Mic01Icon,
  MusicNote01Icon,
  NextIcon,
  Note01Icon,
  PencilEdit02Icon,
  PlayCircleIcon,
  PreviousIcon,
  ScissorsIcon,
  Settings01Icon,
  SparklesIcon,
  TranslateIcon,
  UserIcon,
  ViewIcon,
  VoiceIcon,
  VolumeOffIcon,
} from "@hugeicons/core-free-icons";
import { toast } from "@/components/liquid-glass/glass-toast";
import { getSettings, orbLog, saveSettings, type Settings } from "./api";
import registry from "./actions.json";

export type AbilityIcon = Parameters<typeof HugeiconsIcon>[0]["icon"];

/** One entry of src/actions.json. */
export interface ActionDef {
  id: string;
  label: string;
  icon: string;
  category: string;
  /** Default global shortcut. */
  hotkey?: string;
  /** Present: can be a quick button in the chat panel. The value is whether it starts on. */
  quick?: boolean;
  /** Present: can be a choice in the Explain / Summarize / Translate dropdown. The value is whether it starts on. */
  menu?: boolean;
  /** The shortcut brings the chat panel up first. */
  panel?: boolean;
  /** Rust runs this one itself. */
  native?: string;
  /** Dropdown choice id a highlighted-text shortcut applies straight away. */
  pick?: string;
  /** A setting or gesture row: shows what to do, instead of a rebindable key. */
  gesture?: string;
  /** The Settings boolean a gesture row flips. */
  setting?: string;
  settingDefault?: boolean;
  /** The quick button closes the chat panel first (a snip needs the screen clear). */
  closePanel?: boolean;
  /** false: left out of the Actions & Shortcuts list (still in the command palette). */
  listed?: boolean;
  note?: string;
  short?: string;
  keywords?: string;
  /** Voice and typed phrases (regular expressions on the plain lower-case text). */
  phrases?: string[];
}

export const ACTIONS: ActionDef[] = registry as unknown as ActionDef[];
export const ACTION_BY_ID = new Map<string, ActionDef>(ACTIONS.map((action) => [action.id, action]));

const ICONS: Record<string, AbilityIcon> = {
  AccountSetting01Icon,
  AiViewIcon,
  ArrowTurnBackwardIcon,
  Attachment01Icon,
  BubbleChatIcon,
  CommandIcon,
  ComputerIcon,
  CpuIcon,
  CursorPointer01Icon,
  Delete02Icon,
  Download04Icon,
  FolderRemoveIcon,
  FullScreenIcon,
  GridViewIcon,
  InformationCircleIcon,
  KeyboardIcon,
  Layers01Icon,
  Mic01Icon,
  MusicNote01Icon,
  NextIcon,
  Note01Icon,
  PencilEdit02Icon,
  PlayCircleIcon,
  PreviousIcon,
  ScissorsIcon,
  Settings01Icon,
  SparklesIcon,
  TranslateIcon,
  UserIcon,
  ViewIcon,
  VoiceIcon,
  VolumeOffIcon,
};

export function iconFor(name: string): AbilityIcon {
  return ICONS[name] ?? SparklesIcon;
}

/** Names the registry uses that the icon table must know (checked by scripts/check-actions.mjs). */
export const ICON_NAMES = Object.keys(ICONS);

/** What an action does. `arg` is what a spoken phrase captured (an app name), `said` the words themselves.
 *  Returning false means "not mine": a spoken phrase then goes on to Grok. */
export type ActionRunner = (arg?: string, said?: string) => void | boolean | Promise<void | boolean>;

export interface Ability extends Omit<ActionDef, "icon"> {
  icon: AbilityIcon;
  iconName: string;
  /** The category, under its old name. */
  group: string;
  /** Default global chord ("" for none). */
  defaultChord: string;
  run: ActionRunner;
}

/** Flip the Settings boolean a gesture row stands for (circle to ask, Right Shift talk, ...). */
function flipSetting(def: ActionDef): ActionRunner {
  return async () => {
    const key = def.setting ?? "";
    const latest = await getSettings();
    const stored = (latest as unknown as Record<string, unknown>)[key];
    const now = typeof stored === "boolean" ? stored : def.settingDefault === true;
    const saved = await saveSettings({ ...latest, [key]: !now } as Settings);
    const on = (saved as unknown as Record<string, unknown>)[key] === true;
    orbLog(`action ${def.id}: ${key} -> ${on}`);
    toast(`${def.label}: ${on ? "on" : "off"}`, { id: "ability-toggle" });
  };
}

/** The list with a handler for each action. `labels` overrides a label (Mute / Unmute). */
export function buildAbilities(runners: Record<string, ActionRunner>, labels: Record<string, string> = {}): Ability[] {
  return ACTIONS.map((def) => {
    const run: ActionRunner =
      runners[def.id] ??
      (def.setting
        ? flipSetting(def)
        : () => {
            orbLog(`action ${def.id}: no handler`);
            return false;
          });
    return {
      ...def,
      icon: iconFor(def.icon),
      iconName: def.icon,
      label: labels[def.id] ?? def.label,
      group: def.category,
      defaultChord: def.hotkey ?? "",
      run,
    };
  });
}

/** The global chord for an action id: what the user set, else the default, "" for none. */
export function chordOf(id: string, settings: Settings | null): string {
  const saved = settings?.abilityHotkeys?.[id];
  if (saved !== undefined) return saved;
  return ACTION_BY_ID.get(id)?.hotkey ?? "";
}

/** The global chord bound to an ability, or "" when none. */
export function chordFor(ability: { id: string; defaultChord?: string }, settings: Settings | null): string {
  const saved = settings?.abilityHotkeys?.[ability.id];
  return saved !== undefined ? saved : (ability.defaultChord ?? "");
}

/** A copy of settings with this ability's global chord changed. Back on the default removes the entry;
 *  "" on an action that has a default is kept, meaning "no shortcut". */
export function withChord(ability: { id: string; defaultChord?: string }, settings: Settings, chord: string): Settings {
  const map = { ...(settings.abilityHotkeys ?? {}) };
  if (normalizeChord(chord) === normalizeChord(ability.defaultChord ?? "")) delete map[ability.id];
  else map[ability.id] = chord;
  return { ...settings, abilityHotkeys: map };
}

/** Quick buttons and dropdown choices have one on/off switch each. */
export function hasShowSwitch(def: { quick?: boolean; menu?: boolean }): boolean {
  return def.quick !== undefined || def.menu !== undefined;
}

export function isShown(def: { id: string; quick?: boolean; menu?: boolean }, settings: Pick<Settings, "actionShow"> | null): boolean {
  const saved = settings?.actionShow?.[def.id];
  return saved !== undefined ? saved : (def.quick ?? def.menu ?? false);
}

/** A copy of settings with this action's quick-button / dropdown switch changed. */
export function withShown(def: { id: string; quick?: boolean; menu?: boolean }, settings: Settings, on: boolean): Settings {
  const map = { ...(settings.actionShow ?? {}) };
  if (on === (def.quick ?? def.menu ?? false)) delete map[def.id];
  else map[def.id] = on;
  return { ...settings, actionShow: map };
}

const MOD_ORDER = ["ctrl", "alt", "shift", "win"];

/** Compare chords regardless of case, spacing, order, and "KeyK" vs "K". */
export function normalizeChord(chord: string): string {
  const parts = chord
    .split("+")
    .map((part) => part.trim().toLowerCase().replace(/[\s_-]/g, ""))
    .filter(Boolean);
  const mods = new Set<string>();
  let key = "";
  for (const part of parts) {
    if (part === "ctrl" || part === "control" || part === "cmdorctrl" || part === "commandorcontrol") mods.add("ctrl");
    else if (part === "alt" || part === "option") mods.add("alt");
    else if (part === "shift") mods.add("shift");
    else if (part === "win" || part === "super" || part === "meta" || part === "cmd" || part === "command") mods.add("win");
    else key = part.replace(/^key/, "").replace(/^digit/, "");
  }
  return [...MOD_ORDER.filter((m) => mods.has(m)), key].join("+");
}

/** Browser `code` values the global-shortcut plugin has a name for. Everything else cannot be registered. */
const NAMED_KEYS = new Set([
  "Space", "Enter", "Tab", "Backspace", "Delete", "Insert", "Home", "End", "PageUp", "PageDown",
  "ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight", "Escape", "CapsLock", "NumLock", "ScrollLock", "PrintScreen", "Pause",
  "Minus", "Equal", "BracketLeft", "BracketRight", "Backslash", "Semicolon", "Quote", "Comma", "Period", "Slash", "Backquote",
  "NumpadAdd", "NumpadSubtract", "NumpadMultiply", "NumpadDivide", "NumpadDecimal", "NumpadEnter", "NumpadEqual",
  "AudioVolumeUp", "AudioVolumeDown", "AudioVolumeMute", "VolumeUp", "VolumeDown", "VolumeMute",
  "MediaPlay", "MediaPause", "MediaPlayPause", "MediaStop", "MediaTrackNext", "MediaTrackPrevious",
]);

/** The shortcut plugin's name for a browser key code ("KeyK" -> "K"), or null when it has none. */
export function keyNameFromCode(code: string): string | null {
  if (/^Key[A-Z]$/.test(code)) return code.slice(3);
  if (/^Digit[0-9]$/.test(code)) return code.slice(5);
  if (/^F([1-9]|1[0-9]|2[0-4])$/.test(code)) return code;
  if (/^Numpad[0-9]$/.test(code)) return code;
  if (code === "VolumeUp") return "AudioVolumeUp";
  if (code === "VolumeDown") return "AudioVolumeDown";
  if (code === "VolumeMute") return "AudioVolumeMute";
  return NAMED_KEYS.has(code) ? code : null;
}

/** Modifier keys that can be bound on their own (left and right are different keys). */
const BARE_BY_CODE: Record<string, string> = {
  ControlLeft: "Left Ctrl",
  ControlRight: "Right Ctrl",
  AltLeft: "Left Alt",
  AltRight: "Right Alt",
  ShiftLeft: "Left Shift",
  ShiftRight: "Right Shift",
  MetaLeft: "Left Win",
  MetaRight: "Right Win",
};

export function isModifierCode(code: string): boolean {
  return code in BARE_BY_CODE;
}

/** "Right Ctrl" for ControlRight etc.; null for any other key. */
export function bareNameFromCode(code: string): string | null {
  return BARE_BY_CODE[code] ?? null;
}

/**
 * Turn a key press in the recorder into a chord like "Ctrl+Shift+K" or a lone "F9".
 * Null for a modifier key on its own or a key the shortcut plugin has no name for.
 * Any key is accepted, with or without modifiers.
 */
export function chordFromEvent(event: KeyboardEvent): string | null {
  const key = keyNameFromCode(event.code);
  if (!key) return null;
  const mods: string[] = [];
  if (event.ctrlKey) mods.push("Ctrl");
  if (event.altKey) mods.push("Alt");
  if (event.shiftKey) mods.push("Shift");
  if (event.metaKey) mods.push("Win");
  return [...mods, key].join("+");
}

export function isMacOS(): boolean {
  if (typeof navigator === "undefined") return false;
  return /Mac|iPhone|iPad|iPod/i.test(navigator.platform || navigator.userAgent);
}

/** A chord for people: on macOS uses native symbols ("Ctrl+Alt+S" -> "⌃⌥S"); on Windows "Win+K". */
export function prettyChord(chord: string): string {
  const mac = isMacOS();
  const trimmed = chord.trim();
  if (!trimmed) return "";
  if (mac) {
    const bare = trimmed.toLowerCase();
    if (bare === "right shift") return "Right ⇧";
    if (bare === "left shift") return "Left ⇧";
    if (bare === "right ctrl" || bare === "right control") return "Right ⌃";
    if (bare === "left ctrl" || bare === "left control") return "Left ⌃";
    if (bare === "right alt" || bare === "right option") return "Right ⌥";
    if (bare === "left alt" || bare === "left option") return "Left ⌥";
    if (bare === "right win" || bare === "right cmd") return "Right ⌘";
    if (bare === "left win" || bare === "left cmd") return "Left ⌘";
    const mapped = trimmed
      .split("+")
      .map((part) => {
        const p = part.trim();
        const lower = p.toLowerCase();
        if (lower === "ctrl" || lower === "control") return "⌃";
        if (lower === "alt" || lower === "option") return "⌥";
        if (lower === "shift") return "⇧";
        if (lower === "super" || lower === "meta" || lower === "cmd" || lower === "command" || lower === "win" || lower === "windows") return "⌘";
        return p.replace(/^Key([A-Z])$/, "$1").replace(/^Digit([0-9])$/, "$1");
      });
    return mapped.join("");
  }
  return trimmed
    .split("+")
    .map((part) => {
      const p = part.trim();
      const lower = p.toLowerCase();
      if (lower === "super" || lower === "meta" || lower === "cmd" || lower === "command" || lower === "windows") return "Win";
      if (lower === "control") return "Ctrl";
      if (lower === "option") return "Alt";
      return p.replace(/^Key([A-Z])$/, "$1").replace(/^Digit([0-9])$/, "$1");
    })
    .join("+");
}

/** Format inline shortcut text (gestures, notes, hints) with native macOS symbols when on macOS. */
export function prettyShortcutText(text: string): string {
  if (!text || !isMacOS()) return text;
  return text
    .replace(/(?:Ctrl|Control|Alt|Option|Shift|Win|Cmd|Command|Super|Meta)(?:\+(?:Ctrl|Control|Alt|Option|Shift|Win|Cmd|Command|Super|Meta|[A-Z0-9]|F\d{1,2}))+/g, (m) => prettyChord(m))
    .replace(/Right Shift/g, "Right ⇧")
    .replace(/Left Shift/g, "Left ⇧");
}
/** Subsequence fuzzy score; higher is better, null when it doesn't match. */
export function fuzzyScore(query: string, text: string): number | null {
  const q = query.trim().toLowerCase();
  if (!q) return 0;
  const t = text.toLowerCase();
  const direct = t.indexOf(q);
  if (direct >= 0) return 1000 - direct * 2 - (t.length - q.length) * 0.1;
  let score = 0;
  let ti = 0;
  let last = -2;
  for (const ch of q) {
    if (ch === " ") continue;
    const found = t.indexOf(ch, ti);
    if (found < 0) return null;
    score += found === last + 1 ? 8 : 2;
    if (found === 0 || /[\s:/-]/.test(t[found - 1] ?? "")) score += 4;
    last = found;
    ti = found + 1;
  }
  return score;
}

export function searchAbilities(abilities: Ability[], query: string): Ability[] {
  if (!query.trim()) return abilities;
  return abilities
    .map((ability, index) => ({
      ability,
      index,
      score: fuzzyScore(query, `${ability.label} ${ability.keywords ?? ""} ${ability.group} ${ability.gesture ?? ""}`),
    }))
    .filter((item) => item.score !== null)
    .sort((a, b) => (b.score ?? 0) - (a.score ?? 0) || a.index - b.index)
    .map((item) => item.ability);
}
