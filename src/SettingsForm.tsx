import { prettyShortcutText } from "./abilities";
import { useCallback, useEffect, useMemo, useRef, useState, type FormEvent, type KeyboardEvent as ReactKeyboardEvent, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import OrbSwitch from "@/components/orb/OrbSwitch";
import { openUrl } from "@tauri-apps/plugin-opener";
import { listen } from "@tauri-apps/api/event";
import { CHARACTERS, DEFAULT_CHARACTER, characterById } from "./characters/registry";
import {
  FLUFFY_EMOTIONS,
  FLUFFY_GESTURES,
  FLUFFY_PREVIEW,
  FLUFFY_PREVIEW_MS,
  fluffyPlay,
  fluffyPreview,
} from "./characters/FluffyFigure";
import { CharacterPreview } from "./characters/CharacterPreview";
import { DesktopCrew } from "./DesktopCrew";
import { DEFAULT_VISI_FIGURE, isVisiFigure, VISI_FEELINGS, VISI_FIGURES, setVisiFigure, visiPlay } from "./characters/VisiFigure";
import {
  DEFAULT_GROKBOT_MOD,
  GROKBOT_COLOR_PRESETS,
  GROKBOT_MODS,
  GROKBOT_MOD_META,
  HIDDEN_GROKBOT_IDS,
  hexToHsl,
  hslToHex,
  isGrokBotMod,
  isLightColor,
  isModdableGrokBot,
  normalizeGrokBotColor,
  renderGrokBot3DSnapshot,
  setGrokBotColor,
  setGrokBotMod,
  type GrokBotMod,
} from "./characters/GrokBot3DFigure";
import { catPlay, setCatShowRig, setCatSounds, type CatAction } from "./components/orb/CatCompanion";
import { playCatMeow } from "./lib/catSynth";
import {
  clearHistory,
  cliAuthStatus,
  cliRestartWarmSession,
  listCliProviders,
  type CliFlavor,
  cliStartLogin,
  effectiveProviderMode,
  errorText,
  getSettings,
  quitApp,
  saveSettings,
  type CliAuthStatus,
  type Settings,
} from "./api";
import { ActionsEditor } from "./ActionsEditor";
import { LocalModelSettings, MeldSetting } from "./LocalModelSettings";
import { PermissionsTab } from "./PermissionsTab";
import { InstantActionsSettings } from "./components/InstantActionsSettings";
import { ConnectorsTab } from "./ConnectorsTab";
import type { Ability } from "./abilities";
import { CollapsibleSection, SettingsGroup, SettingsIcon } from "./components/settings/SettingsPrimitives";
import {
  NAV_GROUPS,
  NAV_ITEMS,
  normalizePageId,
  searchSettings,
  type SettingsPageId,
  type SettingsSectionId as ImportedSettingsSectionId,
} from "./components/settings/settingsIndex";
import { useFlamePrefs, type FlameStyle } from "./components/effects/flamePrefs";
import "./styles/settings.css";

const CONSOLE_URL = "https://console.x.ai/";

type SectionId = ImportedSettingsSectionId;

const MODELS: { id: string; label: string }[] = [
  { id: "grok-4.7", label: "grok-4.7 (default)" },
  { id: "grok-4.6", label: "grok-4.6" },
  { id: "grok-4.5", label: "grok-4.5" },
  { id: "grok-4.3", label: "grok-4.3" },
];

/** xAI text-to-speech voices (docs.x.ai, Nov 2026). eve is the default. */
const VOICES: { id: string; label: string }[] = [
  { id: "eve", label: "Eve (default): energetic, upbeat" },
  { id: "ara", label: "Ara: warm, friendly" },
  { id: "rex", label: "Rex: confident, clear" },
  { id: "sal", label: "Sal: smooth, balanced" },
  { id: "leo", label: "Leo: authoritative, strong" },
  { id: "altair", label: "Altair: elegant, refined" },
  { id: "atlas", label: "Atlas: confident, commanding" },
  { id: "aurora", label: "Aurora: serene, steady" },
  { id: "carina", label: "Carina: soft, soothing" },
  { id: "castor", label: "Castor: charismatic, easygoing" },
  { id: "celeste", label: "Celeste: compassionate, reassuring" },
  { id: "cosmo", label: "Cosmo: bright, curious" },
  { id: "helios", label: "Helios: upbeat, versatile" },
  { id: "helix", label: "Helix: bold, dynamic" },
  { id: "iris", label: "Iris: friendly, charming" },
  { id: "kepler", label: "Kepler: inventive, charismatic" },
  { id: "liora", label: "Liora: calm, grounded" },
  { id: "lumen", label: "Lumen: warm, articulate" },
  { id: "luna", label: "Luna: gentle, patient" },
  { id: "lux", label: "Lux: grounded, calm" },
  { id: "naksh", label: "Naksh: warm, thoughtful" },
  { id: "orion", label: "Orion: rich, cinematic" },
  { id: "perseus", label: "Perseus: strong, confident" },
  { id: "rigel", label: "Rigel: precise, professional" },
  { id: "sirius", label: "Sirius: quick-witted, playful" },
  { id: "ursa", label: "Ursa: friendly, warm" },
  { id: "zagan", label: "Zagan: powerful, dramatic" },
  { id: "zenith", label: "Zenith: sharp, focused" },
];

export type SettingsSectionId = SectionId;

interface SettingsFormProps {
  onSaved: (settings: Settings) => void;
  onCleared: () => void;
  /** v0.8.6: open on this section (from the command palette). */
  initialSection?: SectionId;
  /** The action registry, for the Actions & Shortcuts rows. */
  abilities: Ability[];
}

/** A Settings boolean, drawn with Sidekix's own switch, with an optional one-line hint. */
const titleCase = (word: string) => word[0].toUpperCase() + word.slice(1);

/** v0.8.28: steps the companion through all ten feelings and the fur ball, one after another. */
function FluffyPreviewControl() {
  const [at, setAt] = useState<number | null>(null);
  const total = FLUFFY_PREVIEW.length;
  useEffect(() => {
    if (at === null) return;
    const kind = FLUFFY_PREVIEW[at];
    if (!fluffyPreview(kind)) {
      setAt(null);
      return;
    }
    const timer = window.setTimeout(() => setAt(at + 1 < total ? at + 1 : null), FLUFFY_PREVIEW_MS[kind]);
    return () => window.clearTimeout(timer);
  }, [at, total]);
  const name = at === null ? null : FLUFFY_PREVIEW[at] === "ball" ? "Fur ball" : titleCase(FLUFFY_PREVIEW[at]);
  return (
    <div className="fluffy-preview">
      <button type="button" onClick={() => setAt(at === null ? 0 : null)} aria-pressed={at !== null}>
        {at === null ? "Preview all feelings" : "Stop"}
      </button>
      <button type="button" disabled={at === null} onClick={() => setAt(at === null ? 0 : (at + 1) % total)}>
        Next
      </button>
      <span className="fluffy-preview-now" aria-live="polite">
        {name ? `${name} (${(at ?? 0) + 1} of ${total})` : `${total - 1} feelings and the fur ball`}
      </span>
    </div>
  );
}

function SettingSwitch({
  id,
  checked,
  onChange,
  hint,
  children,
}: {
  id: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
  hint?: ReactNode;
  children: ReactNode;
}) {
  return (
    <div className="set-row set-toggle">
      <div className="set-text">
        <label htmlFor={id} className="set-label">
          {children}
        </label>
        {hint && <p className="set-hint">{hint}</p>}
      </div>
      <OrbSwitch
        id={id}
        checked={checked}
        onChange={onChange}
        width={44}
        height={24}
        radius={12}
        trackColor="rgba(244, 241, 234, 0.16)"
        trackOnColor="#3ee0c8"
        thumbColor="#f4f1ea"
        thumbOnColor="#10231f"
      />
    </div>
  );
}

/** A labelled field: bold label, one-line muted hint, then the control. */
function Field({
  id,
  label,
  hint,
  aside,
  children,
}: {
  id: string;
  label: ReactNode;
  hint?: ReactNode;
  aside?: ReactNode;
  children: ReactNode;
}) {
  return (
    <div className="set-row">
      <div className="set-text">
        <label htmlFor={id} className="set-label">
          {label}
        </label>
        {hint && (
          <p className="set-hint" id={`${id}-hint`}>
            {hint}
          </p>
        )}
      </div>
      <div className="set-control">{children}</div>
      {aside}
    </div>
  );
}

/** A dropdown that always keeps the saved value, even if it is not in the list. */
function Choice({
  id,
  value,
  options,
  onChange,
}: {
  id: string;
  value: string;
  options: { id: string; label: string }[];
  onChange: (value: string) => void;
}) {
  const known = options.some((option) => option.id === value.toLowerCase());
  return (
    <select
      id={id}
      className="set-select"
      aria-describedby={`${id}-hint`}
      value={known ? value.toLowerCase() : value}
      onChange={(event) => onChange(event.target.value)}
    >
      {!known && value && <option value={value}>{value} (current)</option>}
      {options.map((option) => (
        <option key={option.id} value={option.id}>
          {option.label}
        </option>
      ))}
    </select>
  );
}

const CLI_FLAVORS: { id: CliFlavor; name: string; short: string; title: string }[] = [
  { id: "grok", name: "Grok", short: "Grok", title: "Grok Build CLI (SuperGrok)" },
  { id: "claude", name: "Claude Code", short: "Claude", title: "Claude Code" },
  { id: "codex", name: "Codex", short: "Codex", title: "OpenAI Codex CLI" },
  { id: "gemini", name: "Gemini", short: "Gemini", title: "Gemini CLI" },
  { id: "custom", name: "Custom ACP", short: "Custom ACP", title: "Custom ACP agent" },
];

const BACKUP_PROVIDERS = [
  { value: "api_key", label: "xAI API" },
  { value: "grok", label: "SuperGrok CLI" },
  { value: "claude", label: "Claude CLI" },
  { value: "codex", label: "Codex CLI" },
  { value: "gemini", label: "Gemini CLI" },
  { value: "local", label: "Local" },
];

function BackupModelsEditor({
  settings,
  patch,
}: {
  settings: Settings;
  patch: (part: Partial<Settings>) => void;
}) {
  const slots = settings.backupModels ?? [];
  const [newProvider, setNewProvider] = useState("api_key");
  const [newModel, setNewModel] = useState("grok-4.7");

  const updateSlots = (next: { provider: string; model: string }[]) => {
    patch({ backupModels: next.slice(0, 8) });
  };

  const addSlot = () => {
    if (slots.length >= 8) return;
    updateSlots([...slots, { provider: newProvider, model: newModel.trim() }]);
  };

  const moveSlot = (index: number, delta: -1 | 1) => {
    const target = index + delta;
    if (target < 0 || target >= slots.length) return;
    const copy = [...slots];
    const [item] = copy.splice(index, 1);
    copy.splice(target, 0, item);
    updateSlots(copy);
  };

  const removeSlot = (index: number) => {
    updateSlots(slots.filter((_, i) => i !== index));
  };

  return (
    <div className="backup-chain-card">
      <div className="backup-chain-head">
        <span className="set-label">Backup model chain ({slots.length}/8)</span>
        <p className="set-hint">Ordered failover slots tried automatically on rate limits, quota exhaustion, or crashes.</p>
      </div>
      {slots.length > 0 && (
        <ol className="backup-chain-list">
          {slots.map((slot, idx) => (
            <li key={`${slot.provider}-${slot.model}-${idx}`} className="backup-chain-row">
              <span className="backup-chain-idx">{idx + 1}.</span>
              <span className="backup-chain-desc">
                {BACKUP_PROVIDERS.find((p) => p.value === slot.provider)?.label ?? slot.provider}
                {slot.model ? ` · ${slot.model}` : ""}
              </span>
              <div className="backup-chain-btns">
                <button type="button" disabled={idx === 0} onClick={() => moveSlot(idx, -1)} title="Move up">↑</button>
                <button type="button" disabled={idx === slots.length - 1} onClick={() => moveSlot(idx, 1)} title="Move down">↓</button>
                <button type="button" onClick={() => removeSlot(idx)} title="Remove">×</button>
              </div>
            </li>
          ))}
        </ol>
      )}
      <div className="backup-chain-add">
        <select
          aria-label="Backup provider"
          className="set-select"
          value={newProvider}
          onChange={(e) => setNewProvider(e.target.value)}
        >
          {BACKUP_PROVIDERS.map((p) => (
            <option key={p.value} value={p.value}>{p.label}</option>
          ))}
        </select>
        <input
          type="text"
          aria-label="Backup model (optional)"
          placeholder="Model (optional)"
          value={newModel}
          onChange={(e) => setNewModel(e.target.value)}
        />
        <button type="button" disabled={slots.length >= 8} onClick={addSlot}>
          Add
        </button>
      </div>
      <SettingSwitch
        id="backup-auto-return"
        checked={settings.backupAutoReturnPrimary !== false}
        onChange={(checked) => patch({ backupAutoReturnPrimary: checked })}
        hint="Automatically probe your primary model again once its cooldown expires."
      >
        Auto-return to primary
      </SettingSwitch>
    </div>
  );
}

export function SettingsForm({ onSaved, onCleared, initialSection, abilities }: SettingsFormProps) {
  const [settings, setSettings] = useState<Settings | null>(null);
  const [flamePrefs, setFlamePrefs] = useFlamePrefs();
  const [savedSnapshot, setSavedSnapshot] = useState<Settings | null>(null);
  const [section, setSection] = useState<SettingsPageId>(normalizePageId(initialSection ?? "companion"));
  const [searchQuery, setSearchQuery] = useState("");
  const [searchIdx, setSearchIdx] = useState(0);
  const [openDisclosures, setOpenDisclosures] = useState<Set<string>>(() => new Set());
  const [missingPermsCount, setMissingPermsCount] = useState(0);
  const searchInputRef = useRef<HTMLInputElement | null>(null);
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const pendingJumpRef = useRef<string | null>(initialSection === "about" ? "about-me" : null);

  const jumpToSetting = useCallback((page: SettingsPageId, targetId: string, disclosureId?: string) => {
    setSection(page);
    if (disclosureId) {
      setOpenDisclosures((prev) => {
        if (prev.has(disclosureId)) return prev;
        const next = new Set(prev);
        next.add(disclosureId);
        return next;
      });
    }
    pendingJumpRef.current = targetId;
  }, []);

  useEffect(() => {
    if (!initialSection) return;
    if (initialSection === "about") {
      jumpToSetting("companion", "about-me");
    } else {
      setSection(normalizePageId(initialSection));
    }
  }, [initialSection, jumpToSetting]);

  useEffect(() => {
    const targetId = pendingJumpRef.current;
    if (!targetId) return;
    const timer = window.setTimeout(() => {
      const container = scrollRef.current;
      if (!container) return;
      const sel = '[data-setting-id="' + targetId + '"], #' + CSS.escape(targetId);
      const el = container.querySelector<HTMLElement>(sel);
      if (el) {
        el.scrollIntoView({ behavior: "smooth", block: "center" });
        el.classList.remove("sx-flash-highlight");
        void el.offsetWidth;
        el.classList.add("sx-flash-highlight");
        window.setTimeout(() => el.classList.remove("sx-flash-highlight"), 1500);
      }
      pendingJumpRef.current = null;
    }, 60);
    return () => window.clearTimeout(timer);
  }, [section, openDisclosures]);

  useEffect(() => {
    let alive = true;
    invoke<{ screenRecording?: string; accessibility?: string; microphone?: string; appManagement?: string }>("macos_permission_status")
      .then((st) => {
        if (!alive || !st) return;
        const vals = [st.screenRecording, st.accessibility, st.microphone, st.appManagement].filter(Boolean);
        setMissingPermsCount(vals.filter((v) => v !== "granted").length);
      })
      .catch(() => undefined);
    return () => { alive = false; };
  }, [section]);

  const searchHits = useMemo(() => searchSettings(searchQuery), [searchQuery]);
  useEffect(() => { setSearchIdx(0); }, [searchQuery]);
  const [showKey, setShowKey] = useState(false);
  const [cliStatus, setCliStatus] = useState<CliAuthStatus | null>(null);
  const [cliBusy, setCliBusy] = useState<"status" | "login" | "restart" | null>(null);
  const [cliMessage, setCliMessage] = useState<string | null>(null);

  const [cliProviders, setCliProviders] = useState<CliAuthStatus[]>([]);

  const refreshCliStatus = (flavor: CliFlavor = "grok") => {
    setCliBusy("status");
    void listCliProviders()
      .then((all) => {
        setCliProviders(all);
        setCliStatus(all.find((p) => p.provider === flavor) ?? null);
      })
      .catch(() => undefined);
    void cliAuthStatus(undefined, flavor)
      .then((st) => {
        setCliStatus(st);
      })
      .catch((err: unknown) => {
        setCliMessage(errorText(err));
      })
      .finally(() => setCliBusy(null));
  };

  const selectedProviderMode = settings ? effectiveProviderMode(settings) : "api_key";
  const subscriptionCliEnabled = settings?.subscriptionCliEnabled === true;
  const rawCliFlavor = (settings?.cliProvider ?? "grok").toLowerCase();
  const selectedCliFlavor: CliFlavor = (CLI_FLAVORS.some((f) => f.id === rawCliFlavor) ? rawCliFlavor : "grok") as CliFlavor;
  const selectedFlavorMeta = CLI_FLAVORS.find((f) => f.id === selectedCliFlavor) ?? CLI_FLAVORS[0];
  const selectedFlavorPath =
    settings?.cliProviderPaths?.[selectedCliFlavor] ??
    (selectedCliFlavor === "grok" || selectedCliFlavor === "custom" ? settings?.cliBinaryPath ?? "" : "");
  useEffect(() => {
    if (section === "account" && (subscriptionCliEnabled || selectedProviderMode === "subscription_cli")) {
      refreshCliStatus(selectedCliFlavor);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [section, subscriptionCliEnabled, selectedProviderMode, selectedCliFlavor]);
  const [status, setStatus] = useState("");
  const [error, setError] = useState("");
  const [brainNote, setBrainNote] = useState("");
  const [customColorOpen, setCustomColorOpen] = useState(false);
  const [hexDraft, setHexDraft] = useState("");
  const colorSaveTimer = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (colorSaveTimer.current !== null) window.clearTimeout(colorSaveTimer.current);
    };
  }, []);

  useEffect(() => {
    let alive = true;
    getSettings()
      .then((loaded) => {
        if (alive) { setSettings(loaded); setSavedSnapshot(loaded); }
      })
      .catch((err: unknown) => {
        if (alive) setError(errorText(err));
      });
    // Voice responses can be flipped from another window (or the chat's mute button);
    // follow it so a later Save here doesn't put the old value back.
    const unlisten = listen<Settings>("settings-changed", (event) => {
      if (alive) setSettings((current) => (current ? { ...current, muted: event.payload.muted } : current));
    });
    return () => {
      alive = false;
      void unlisten.then((stop) => stop()).catch(() => undefined);
    };
  }, []);

  /** Voice responses applies and saves immediately (merged onto the saved settings, so unsaved edits stay unsaved). */
  function setVoiceResponses(on: boolean) {
    const muted = !on;
    patch({ muted });
    void getSettings()
      .then((saved) => saveSettings({ ...saved, muted }))
      .then((saved) => { setSavedSnapshot((prev) => (prev ? { ...prev, muted: saved.muted } : saved)); onSaved(saved); })
      .catch((err: unknown) => setError(errorText(err)));
  }

  function patch(partial: Partial<Settings>) {
    setSettings((current) => (current ? { ...current, ...partial } : current));
  }

  async function onSave(event: FormEvent) {
    event.preventDefault();
    if (!settings) return;
    setError("");
    setStatus("");
    try {
      const saved = await saveSettings(settings);
      setSettings(saved);
      setSavedSnapshot(saved);
      onSaved(saved);
      setStatus("Saved.");
    } catch (err) {
      setError(errorText(err));
    }
  }

  const current = NAV_ITEMS.find((item) => item.id === section) ?? NAV_ITEMS[0];
  const isDirty = Boolean(settings && savedSnapshot && JSON.stringify(settings) !== JSON.stringify(savedSnapshot));

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      const inEditable = target && (target.tagName === "INPUT" || target.tagName === "TEXTAREA" || target.tagName === "SELECT" || target.isContentEditable);
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "f") {
        e.preventDefault();
        searchInputRef.current?.focus();
        searchInputRef.current?.select();
      } else if (!inEditable && e.key === "/" && !e.metaKey && !e.ctrlKey && !e.altKey) {
        e.preventDefault();
        searchInputRef.current?.focus();
      } else if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "s" && isDirty && !current.autoSaves) {
        e.preventDefault();
        if (settings) {
          void saveSettings(settings).then((saved) => { setSettings(saved); setSavedSnapshot(saved); onSaved(saved); setStatus("Saved."); setError(""); }).catch((err: unknown) => setError(errorText(err)));
        }
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [isDirty, current.autoSaves, settings, onSaved]);

  if (!settings) {
    return <p className="hint">{error || "Loading settings…"}</p>;
  }

  const onSearchKeyDown = (e: ReactKeyboardEvent<HTMLInputElement>) => {
    if (e.key === "Escape") { setSearchQuery(""); searchInputRef.current?.blur(); return; }
    if (searchHits.length === 0) return;
    if (e.key === "ArrowDown") { e.preventDefault(); setSearchIdx((i) => (i + 1) % searchHits.length); }
    else if (e.key === "ArrowUp") { e.preventDefault(); setSearchIdx((i) => (i - 1 + searchHits.length) % searchHits.length); }
    else if (e.key === "Enter") { e.preventDefault(); const hit = searchHits[searchIdx] ?? searchHits[0]; if (hit) { jumpToSetting(hit.page, hit.id, hit.disclosureId); setSearchQuery(""); } }
  };

  const selectedCharacter = characterById(settings.skin || DEFAULT_CHARACTER);
  const visiLook = isVisiFigure(settings.visiFigure) ? settings.visiFigure : DEFAULT_VISI_FIGURE;
  const grokbotMod: GrokBotMod = isGrokBotMod(settings.grokbotMod) ? settings.grokbotMod : DEFAULT_GROKBOT_MOD;
  const grokbotColor = normalizeGrokBotColor(settings.grokbotColor);
  const [curHue, curSat, curLight] = hexToHsl(grokbotColor);
  const applyGrokBotColor = (hex: string, immediate = false) => {
    const clean = normalizeGrokBotColor(hex);
    setHexDraft(clean);
    setGrokBotColor(clean);
    patch({ grokbotColor: clean });
    if (colorSaveTimer.current !== null) window.clearTimeout(colorSaveTimer.current);
    const persist = () => {
      colorSaveTimer.current = null;
      void saveSettings({ ...settings, grokbotColor: clean }).then(onSaved).catch(() => undefined);
    };
    if (immediate) persist();
    else colorSaveTimer.current = window.setTimeout(persist, 260);
  };
  const pickerCharacters = CHARACTERS.filter((c) => !HIDDEN_GROKBOT_IDS.has(c.id));
  return (
    <form className="settings sx-shell" onSubmit={onSave}>
      <aside className="sx-sidebar" aria-label="Settings navigation">
        <div className="sx-search-wrap">
          <span className="sx-search-icon"><SettingsIcon name="search" size={14} /></span>
          <input ref={searchInputRef} type="text" className="sx-search-input" placeholder="Search settings…" aria-label="Search settings" value={searchQuery} onChange={(e) => setSearchQuery(e.target.value)} onKeyDown={onSearchKeyDown} />
          {searchQuery ? (
            <button type="button" className="sx-search-clear orb-plain" aria-label="Clear search" onClick={() => { setSearchQuery(""); searchInputRef.current?.focus(); }}><SettingsIcon name="close" size={12} /></button>
          ) : (<kbd className="sx-search-kbd">⌘F</kbd>)}
        </div>
        {searchQuery.trim() ? (
          <div className="sx-search-results" role="listbox" aria-label="Matching settings">
            {searchHits.length === 0 ? (
              <div className="sx-search-empty"><span>No settings matching “{searchQuery.trim()}”.</span><button type="button" onClick={() => setSearchQuery("")}>Clear search</button></div>
            ) : searchHits.map((hit, idx) => {
              const pageMeta = NAV_ITEMS.find((n) => n.id === hit.page);
              return (
                <button key={hit.id} type="button" role="option" aria-selected={idx === searchIdx} className={"sx-search-hit orb-plain" + (idx === searchIdx ? " is-selected" : "")} onMouseEnter={() => setSearchIdx(idx)} onClick={() => { jumpToSetting(hit.page, hit.id, hit.disclosureId); setSearchQuery(""); }}>
                  <span className="sx-search-hit-top"><span className="sx-search-hit-title">{hit.title}</span><span className="sx-search-hit-page">{pageMeta?.shortTitle ?? hit.page}</span></span>
                  <span className="sx-search-hit-desc">{hit.description}</span>
                </button>
              );
            })}
          </div>
        ) : (
          <nav className="sx-nav-scroll" aria-label="Settings sections">
            {NAV_GROUPS.map((group) => (
              <div key={group} className="sx-nav-group">
                <div className="sx-nav-group-label">{group}</div>
                {NAV_ITEMS.filter((item) => item.group === group).map((item) => {
                  const badge = item.id === "permissions" && missingPermsCount > 0 ? missingPermsCount : null;
                  return (
                    <button key={item.id} type="button" className={"sx-nav-item orb-plain" + (section === item.id ? " is-active" : "")} aria-current={section === item.id ? "page" : undefined} onClick={() => setSection(item.id)}>
                      <span className="sx-nav-item-icon"><SettingsIcon name={item.icon} size={15} /></span>
                      <span className="sx-nav-item-label">{item.title}</span>
                      {badge !== null && <span className="sx-nav-badge" title={badge + " macOS permission(s) need attention"}>{badge}</span>}
                    </button>
                  );
                })}
              </div>
            ))}
          </nav>
        )}
      </aside>
      <div className="sx-main">
        <header className="sx-header">
          <div className="sx-header-text"><h2>{current.title}</h2><p>{current.hint}</p></div>
          {current.autoSaves ? (<span className="sx-autosave-pill"><SettingsIcon name="check" size={12} />Auto-saved</span>) : !isDirty ? (<span className="sx-autosave-pill is-muted">All saved</span>) : null}
        </header>
        <div className="sx-scroll" ref={scrollRef}>
          <div className="sx-column">
          {section === "account" && (
            <div className="set-card">
              <fieldset className="provider-mode-fieldset" data-setting-id="provider-mode">
                <legend className="set-label">Provider mode</legend>
                <p className="set-hint">Choose how Sidekix connects to Grok. Direct API key stays the default.</p>
                <div className="provider-mode-grid" role="radiogroup" aria-label="Provider mode">
                  <label className={`provider-mode-card${selectedProviderMode === "api_key" ? " is-active" : ""}`}>
                    <input
                      type="radio"
                      name="providerMode"
                      value="api_key"
                      checked={selectedProviderMode === "api_key"}
                      onChange={() => patch({ providerMode: "api_key", localEnabled: false })}
                    />
                    <span className="provider-mode-title">API Key</span>
                    <span className="provider-mode-sub">Fastest (~1s), pay-per-token via console.x.ai</span>
                  </label>
                  <label
                    className={`provider-mode-card${selectedProviderMode === "subscription_cli" ? " is-active" : ""}${!subscriptionCliEnabled ? " is-gated" : ""}`}
                  >
                    <input
                      type="radio"
                      name="providerMode"
                      value="subscription_cli"
                      checked={selectedProviderMode === "subscription_cli"}
                      onChange={() =>
                        patch({
                          subscriptionCliEnabled: true,
                          providerMode: "subscription_cli",
                          localEnabled: false,
                        })
                      }
                    />
                    <span className="provider-mode-title">Subscription Login (Beta)</span>
                    <span className="provider-mode-sub">Uses your existing SuperGrok plan via Grok Build CLI</span>
                  </label>
                  <label className={`provider-mode-card${selectedProviderMode === "local" ? " is-active" : ""}`}>
                    <input
                      type="radio"
                      name="providerMode"
                      value="local"
                      checked={selectedProviderMode === "local"}
                      onChange={() => patch({ providerMode: "local", localEnabled: true })}
                    />
                    <span className="provider-mode-title">Local Model</span>
                    <span className="provider-mode-sub">LM Studio, Ollama, or any OpenAI-compatible server</span>
                  </label>
                </div>
              </fieldset>

              <SettingSwitch
                id="subscription-cli-enabled"
                checked={subscriptionCliEnabled}
                onChange={(checked) =>
                  patch({
                    subscriptionCliEnabled: checked,
                    providerMode: !checked && settings.providerMode === "subscription_cli" ? "api_key" : settings.providerMode,
                  })
                }
                hint="Phase 1 feature flag. Turn on to allow routing chat through a warm Grok Build CLI session using your SuperGrok login."
              >
                Enable Subscription Login (Beta)
              </SettingSwitch>

              {selectedProviderMode === "subscription_cli" && subscriptionCliEnabled && (
                <div className="cli-status-box">
                  <div className="cli-provider-picker" role="radiogroup" aria-label="Subscription provider">
                    <span className="set-label">Subscription provider</span>
                    <div className="cli-provider-grid">
                      {CLI_FLAVORS.map((flavor) => {
                        const st = cliProviders.find((p) => p.provider === flavor.id);
                        const active = selectedCliFlavor === flavor.id;
                        const badge = !st
                          ? "…"
                          : !st.binaryFound
                            ? "Not installed"
                            : flavor.id === "custom"
                              ? st.warmSessionActive
                                ? "Warm"
                                : "Found"
                              : st.signedIn
                                ? st.warmSessionActive
                                  ? "Signed in · Warm"
                                  : "Signed in"
                                : "Sign in needed";
                        const tone = !st || !st.binaryFound ? " is-missing" : st.signedIn ? " is-ok" : " is-warn";
                        return (
                          <button
                            key={flavor.id}
                            type="button"
                            role="radio"
                            aria-checked={active}
                            className={`cli-provider-chip${active ? " is-active" : ""}`}
                            onClick={() => {
                              patch({ cliProvider: flavor.id });
                              setCliMessage(null);
                            }}
                          >
                            <span className="cli-provider-name">{flavor.name}</span>
                            <span className={`cli-provider-badge${tone}`}>{badge}</span>
                          </button>
                        );
                      })}
                    </div>
                  </div>
                  <div className="cli-status-head">
                    <span className="set-label">{selectedFlavorMeta.title}</span>
                    <span className={`cli-dot${cliStatus?.binaryFound && cliStatus?.signedIn ? " is-ok" : ""}`}>
                      {cliStatus
                        ? cliStatus.binaryFound
                          ? selectedCliFlavor === "custom"
                            ? cliStatus.warmSessionActive
                              ? `Found · Warm (PID ${cliStatus.warmPid ?? "?"})`
                              : "Found · Ready"
                            : cliStatus.signedIn
                              ? cliStatus.warmSessionActive
                                ? `Signed in · Warm (PID ${cliStatus.warmPid ?? "?"})`
                                : "Signed in · Ready"
                              : "Installed · Sign in needed"
                          : "CLI not found"
                        : "Checking…"}
                    </span>
                  </div>
                  <p className="set-hint">
                    {cliStatus?.note ?? "Checking local CLI installation and sign-in status…"}
                    {cliStatus?.accountEmail ? ` (${cliStatus.accountEmail})` : ""}
                  </p>
                  {cliStatus?.binaryPath && (
                    <p className="set-hint cli-path-line">Binary: {cliStatus.binaryPath}</p>
                  )}
                  <div className="set-inline-actions">
                    {selectedCliFlavor !== "custom" && (
                      <button
                        type="button"
                        disabled={cliBusy !== null}
                        onClick={() => {
                          const flavor = selectedCliFlavor;
                          setCliBusy("login");
                          setCliMessage(null);
                          void cliStartLogin(selectedFlavorPath, flavor)
                            .then((res) => {
                              setCliMessage(res.message);
                              if (res.url) {
                                void openUrl(res.url).catch(() => undefined);
                              }
                              window.setTimeout(() => refreshCliStatus(flavor), 2000);
                            })
                            .catch((err: unknown) => setCliMessage(errorText(err)))
                            .finally(() => setCliBusy(null));
                        }}
                      >
                        {cliBusy === "login" ? "Starting…" : `Sign in with ${selectedFlavorMeta.short}`}
                      </button>
                    )}
                    <button
                      type="button"
                      disabled={cliBusy !== null}
                      onClick={() => refreshCliStatus(selectedCliFlavor)}
                    >
                      {cliBusy === "status" ? "Checking…" : "Refresh status"}
                    </button>
                    <button
                      type="button"
                      disabled={cliBusy !== null}
                      onClick={() => {
                        const flavor = selectedCliFlavor;
                        setCliBusy("restart");
                        setCliMessage(null);
                        void cliRestartWarmSession(flavor)
                          .then(() => {
                            setCliMessage(`Warm ${selectedFlavorMeta.short} session restarted.`);
                            refreshCliStatus(flavor);
                          })
                          .catch((err: unknown) => setCliMessage(errorText(err)))
                          .finally(() => setCliBusy(null));
                      }}
                    >
                      Restart warm session
                    </button>
                  </div>
                  {cliMessage && <p className="set-hint">{cliMessage}</p>}
                  {selectedCliFlavor === "grok" && (
                    <div className="cli-provider-picker" role="radiogroup" aria-label="SuperGrok CLI speed">
                      <span className="set-label">SuperGrok CLI speed</span>
                      <div className="cli-speed-grid">
                        {(
                          [
                            { id: "low", name: "Fast", sub: "Low reasoning" },
                            { id: "medium", name: "Balanced", sub: "Medium reasoning" },
                            { id: "high", name: "Deeper", sub: "High reasoning" },
                          ] as const
                        ).map((opt) => {
                          const current = settings.cliReasoningEffort ?? "low";
                          const active = current === opt.id || (opt.id === "high" && current === "xhigh");
                          return (
                            <button
                              key={opt.id}
                              type="button"
                              role="radio"
                              aria-checked={active}
                              className={"cli-provider-chip" + (active ? " is-active" : "")}
                              onClick={() => patch({ cliReasoningEffort: opt.id })}
                            >
                              <span className="cli-provider-name">{opt.name}</span>
                              <span className="cli-provider-badge">{opt.sub}</span>
                            </button>
                          );
                        })}
                      </div>
                      <p className="set-hint">
                        Fast is the default and answers quickest. Balanced and Deeper think longer for harder tasks.
                        Changing this starts a fresh warm session.
                      </p>
                    </div>
                  )}
                  <SettingSwitch
                    id="cli-fallback-api"
                    checked={settings.cliFallbackToApi !== false}
                    onChange={(checked) => patch({ cliFallbackToApi: checked })}
                    hint="If the subscription CLI session exits or hits its usage limit before a reply starts, automatically complete the turn using your saved xAI API key."
                  >
                    Auto-fallback to API key
                  </SettingSwitch>
                  <CollapsibleSection id="cli-advanced" title="CLI binary & custom arguments" description="Override executable path or pass custom ACP flags." forceOpen={openDisclosures.has("cli-advanced")}><div data-setting-id="cli-advanced">
                  <Field
                    id="cli-binary-path"
                    label={`${selectedFlavorMeta.short} binary path (optional)`}
                    hint={
                      selectedCliFlavor === "custom"
                        ? "Full path to an agent binary that speaks the Agent Client Protocol (ACP) JSON-RPC over stdio."
                        : `Leave blank to auto-detect ${selectedCliFlavor} on PATH and common install folders.`
                    }
                  >
                    <input
                      id="cli-binary-path"
                      type="text"
                      spellCheck={false}
                      autoCapitalize="off"
                      autoCorrect="off"
                      placeholder={`Auto-detect ${selectedCliFlavor}`}
                      value={selectedFlavorPath}
                      onChange={(event) => {
                        const value = event.target.value;
                        if (selectedCliFlavor === "grok") {
                          patch({ cliBinaryPath: value, cliProviderPaths: { ...(settings.cliProviderPaths ?? {}), grok: value } });
                        } else {
                          patch({ cliProviderPaths: { ...(settings.cliProviderPaths ?? {}), [selectedCliFlavor]: value } });
                        }
                      }}
                    />
                  </Field>
                  {selectedCliFlavor === "custom" && (
                    <Field
                      id="cli-custom-args"
                      label="Custom ACP arguments"
                      hint="Arguments passed to the custom ACP binary, e.g. --acp. Quote values that contain spaces."
                    >
                      <input
                        id="cli-custom-args"
                        type="text"
                        spellCheck={false}
                        autoCapitalize="off"
                        autoCorrect="off"
                        placeholder="--acp"
                        value={settings.cliCustomArgs ?? ""}
                        onChange={(event) => patch({ cliCustomArgs: event.target.value })}
                      />
                    </Field>
                  )}
                  </div></CollapsibleSection>
                  <p className="set-hint">Voice (STT/TTS) still uses your xAI API key for now.</p>
                </div>
              )}

              {selectedProviderMode === "local" ? (
                <div data-setting-id="local-model"><LocalModelSettings settings={settings} patch={patch} /></div>
              ) : (
                <>
                  <Field
                    id="api-key"
                    label={selectedProviderMode === "subscription_cli" ? "xAI API key (for fallback & voice)" : "xAI API key"}
                    hint={
                      selectedProviderMode === "subscription_cli"
                        ? "Used automatically if Grok CLI falls back, and for speech-to-text / spoken replies."
                        : "Stored only on your computer. Used for chat, speech-to-text and text-to-speech."
                    }
                  >
                    <div className="key-row">
                      <input
                        id="api-key"
                        type={showKey ? "text" : "password"}
                        autoComplete="off"
                        autoCapitalize="off"
                        autoCorrect="off"
                        spellCheck={false}
                        aria-describedby="api-key-hint"
                        value={settings.apiKey}
                        onChange={(event) => patch({ apiKey: event.target.value })}
                      />
                      <button type="button" aria-pressed={showKey} onClick={() => setShowKey((value) => !value)}>
                        {showKey ? "Hide" : "Show"}
                      </button>
                    </div>
                  </Field>
                  <Field id="model" label="Model" hint="The Grok model for API chat & fallback. grok-4.7 is the default.">
                    <Choice id="model" value={settings.model} options={MODELS} onChange={(model) => patch({ model })} />
                  </Field>
                  <BackupModelsEditor settings={settings} patch={patch} />
                  <div className="set-inline-actions">
                    <button
                      type="button"
                      onClick={() => {
                        void openUrl(CONSOLE_URL).catch((err: unknown) => setError(errorText(err)));
                      }}
                    >
                      Open console.x.ai
                    </button>
                  </div>
                </>
              )}
            </div>
          )}

          {section === "voice" && (
            <div className="set-card">
              <SettingSwitch
                id="voice-responses"
                checked={!settings.muted}
                onChange={(checked) => setVoiceResponses(checked)}
                hint="Read assistant replies aloud. Turn off for silent replies; push-to-talk and voice input keep working. Applies right away to Sidekix and every spawned sidekick."
              >
                Voice responses
              </SettingSwitch>
              <Field id="voice" label="Voice" hint="The xAI voice Sidekix speaks with.">
                <Choice id="voice" value={settings.voiceId} options={VOICES} onChange={(voiceId) => patch({ voiceId })} />
              </Field>
              <SettingSwitch
                id="ptt-right-shift"
                checked={settings.pttRightShift !== false}
                onChange={(checked) => patch({ pttRightShift: checked })}
                hint={prettyShortcutText("Hold Right Shift anywhere, even while Sidekix is in the background, and release to send. Left Shift and a quick tap (a capital letter) never start it. Ctrl+Shift+V still works.")}
              >
                Push-to-Talk (Hold Right Shift)
              </SettingSwitch>
              <SettingSwitch
                id="talk-mode"
                checked={settings.talkMode === "toggle"}
                onChange={(checked) => patch({ talkMode: checked ? "toggle" : "hold" })}
                hint="Otherwise, hold Right Shift while you talk."
              >
                Tap Right Shift to start and stop
              </SettingSwitch>
            </div>
          )}

          {section === "companion" && (
            <>
              <SettingsGroup id="character-picker" title="Character" description="Choose who sits on your desktop and in the Dynamic Island.">
              <fieldset className="character-picker">
                <legend className="set-label">Character</legend>
                <p className="set-hint">Who sits on your desktop.</p>
                <div className="companion-hero" aria-hidden="true">
                  <CharacterPreview character={selectedCharacter} size={104} visiFigure={visiLook} grokbotMod={grokbotMod} grokbotColor={grokbotColor} />
                  <div className="companion-hero-name">{selectedCharacter.name}</div>
                </div>
                <div role="radiogroup" aria-label="Character" className="companion-tiles">
                  {pickerCharacters.map((character) => (
                    <label key={character.id} className="companion-tile" title={character.name}>
                      <input
                        type="radio"
                        name="character"
                        value={character.id}
                        aria-label={character.name}
                        checked={selectedCharacter.id === character.id}
                        onChange={() => patch({ skin: character.id })}
                      />
                      <CharacterPreview character={character} size={52} visiFigure={visiLook} grokbotMod={grokbotMod} grokbotColor={grokbotColor} />
                    </label>
                  ))}
                </div>
              </fieldset>
              </SettingsGroup>
              <CollapsibleSection id="character-customize" title={"Customize " + selectedCharacter.name} description="Colors, 3D mods, sounds, moods, and live previews." forceOpen={openDisclosures.has("character-customize")}><div data-setting-id="character-customize">
              {isModdableGrokBot(selectedCharacter.id) && (
                <fieldset className="character-picker">
                  <legend className="set-label">Color</legend>
                  <p className="set-hint">Applies to Default Grok Bot and every 3D mod. Eyes adjust contrast automatically.</p>
                  <div role="radiogroup" aria-label="Grok Bot color" className="grokbot-color-row">
                    {GROKBOT_COLOR_PRESETS.map((preset) => {
                      const active = grokbotColor === preset.hex.toLowerCase();
                      return (
                        <label
                          key={preset.hex}
                          className={active ? "grokbot-color-swatch is-active" : "grokbot-color-swatch"}
                          title={preset.name}
                          style={{ backgroundColor: preset.hex }}
                        >
                          <input
                            type="radio"
                            name="grokbot-color"
                            value={preset.hex}
                            aria-label={preset.name}
                            checked={active}
                            onChange={() => applyGrokBotColor(preset.hex, true)}
                          />
                        </label>
                      );
                    })}
                    <button
                      type="button"
                      className={customColorOpen ? "grokbot-color-custom is-open" : "grokbot-color-custom"}
                      title="Custom color"
                      aria-label="Custom color"
                      aria-expanded={customColorOpen}
                      onClick={() => {
                        setHexDraft(grokbotColor);
                        setCustomColorOpen((v) => !v);
                      }}
                    >
                      <span aria-hidden="true">{customColorOpen ? "×" : "+"}</span>
                    </button>
                  </div>
                  {customColorOpen && (
                    <div className="grokbot-custom-picker">
                      <label className="grokbot-slider-row">
                        <span>Hue</span>
                        <input
                          type="range"
                          className="grokbot-hue-slider"
                          min={0}
                          max={359}
                          value={curHue}
                          onChange={(e) => applyGrokBotColor(hslToHex(Number(e.target.value), Math.max(curSat, 78), Math.min(82, Math.max(24, curLight))))}
                        />
                      </label>
                      <label className="grokbot-slider-row">
                        <span>Tone</span>
                        <input
                          type="range"
                          min={10}
                          max={96}
                          value={curLight}
                          onChange={(e) => applyGrokBotColor(hslToHex(curHue, curSat < 8 ? 0 : Math.max(curSat, 72), Number(e.target.value)))}
                        />
                      </label>
                      <label className="grokbot-hex-row">
                        <span>Hex</span>
                        <input
                          type="text"
                          value={hexDraft}
                          maxLength={7}
                          spellCheck={false}
                          onChange={(e) => {
                            const v = e.target.value;
                            setHexDraft(v);
                            if (/^#[0-9a-fA-F]{6}$/.test(v.trim())) {
                              applyGrokBotColor(v.trim(), false);
                            }
                          }}
                        />
                      </label>
                    </div>
                  )}
                </fieldset>
              )}
              {isModdableGrokBot(selectedCharacter.id) && (
                <fieldset className="character-picker">
                  <legend className="set-label">3D Mod</legend>
                  <p className="set-hint">Customise Grok Bot with a 3D Studio style. Adapts live to your chosen color.</p>
                  <div role="radiogroup" aria-label="Grok Bot 3D mod" className="grokbot-mod-grid">
                    {GROKBOT_MODS.map((mod) => {
                      const light = isLightColor(grokbotColor);
                      const thumb = mod === "default" ? null : renderGrokBot3DSnapshot(mod, grokbotColor, 72);
                      return (
                        <label key={mod} className="grokbot-mod-option" title={GROKBOT_MOD_META[mod].hint}>
                          <input
                            type="radio"
                            name="grokbot-mod"
                            value={mod}
                            checked={grokbotMod === mod}
                            onChange={() => {
                              setGrokBotMod(mod);
                              patch({ grokbotMod: mod });
                              void saveSettings({ ...settings, grokbotMod: mod }).then(onSaved).catch(() => undefined);
                            }}
                          />
                          <span className="grokbot-mod-swatch" aria-hidden="true">
                            {thumb ? (
                              <img src={thumb} alt="" draggable={false} />
                            ) : (
                              <span
                                className={light ? "grokbot-mod-default-orb is-white" : "grokbot-mod-default-orb"}
                                style={{ backgroundColor: grokbotColor }}
                              />
                            )}
                          </span>
                          <span className="character-name">{GROKBOT_MOD_META[mod].label}</span>
                        </label>
                      );
                    })}
                  </div>
                </fieldset>
              )}
              {characterById(settings.skin || DEFAULT_CHARACTER).type === "cat" && (
                <fieldset className="character-picker">
                  <legend className="set-label">Cat companion</legend>
                  <p className="set-hint">
                    Interactive procedural rig: left/right click to swat paws, middle or double-click to pounce, gentle shake or pet to purr, hard shake to tumble, leave idle to curl up asleep.
                  </p>
                  <SettingSwitch
                    id="set-cat-sounds"
                    hint="Play gentle synthesized meow, chirp, and purr audio on interactions."
                    checked={settings.catSounds !== false}
                    onChange={(checked) => {
                      setCatSounds(checked);
                      patch({ catSounds: checked });
                      void saveSettings({ ...settings, catSounds: checked }).then(onSaved).catch(() => undefined);
                    }}
                  >
                    Cat sounds (meow / purr)
                  </SettingSwitch>
                  <SettingSwitch
                    id="set-cat-rig"
                    hint="Overlay the live procedural joints and connecting skeleton lines."
                    checked={settings.catShowRig === true}
                    onChange={(checked) => {
                      setCatShowRig(checked);
                      patch({ catShowRig: checked });
                      void saveSettings({ ...settings, catShowRig: checked }).then(onSaved).catch(() => undefined);
                    }}
                  >
                    Show bone rig
                  </SettingSwitch>
                  <div className="fluffy-play">
                    <button
                      type="button"
                      onClick={() => {
                        const v = (settings.skin || "").includes("tabby") ? "tabby" : "obsidian";
                        playCatMeow(v);
                        catPlay("meow");
                      }}
                    >
                      Test meow
                    </button>
                    {(["purr", "swat", "pounce", "stretch", "dizzy", "sleep"] as CatAction[]).map((act) => (
                      <button key={act} type="button" onClick={() => catPlay(act)}>
                        {act[0].toUpperCase() + act.slice(1)}
                      </button>
                    ))}
                  </div>
                </fieldset>
              )}
              {characterById(settings.skin || DEFAULT_CHARACTER).type === "fluffy" && (
                <fieldset className="character-picker">
                  <legend className="set-label">Moods and gestures</legend>
                  <p className="set-hint">
                    Play one on your companion. Hover over it to make it wave and look at your cursor, click to poke it, double-click to hop.
                  </p>
                  <div className="fluffy-play">
                    {FLUFFY_EMOTIONS.map((kind) => (
                      <button key={kind} type="button" onClick={() => fluffyPlay(kind)}>
                        {kind[0].toUpperCase() + kind.slice(1)}
                      </button>
                    ))}
                    <button type="button" onClick={() => fluffyPreview("ball")}>
                      Fur ball
                    </button>
                    {FLUFFY_GESTURES.map((kind) => (
                      <button key={kind} type="button" onClick={() => fluffyPlay(kind)}>
                        {kind[0].toUpperCase() + kind.slice(1)}
                      </button>
                    ))}
                  </div>
                </fieldset>
              )}
              {characterById(settings.skin || DEFAULT_CHARACTER).type === "fluffy" && (
                <fieldset className="character-picker">
                  <legend className="set-label">Preview feelings</legend>
                  <p className="set-hint">Plays each feeling on your companion in turn, then the fur ball it curls into while Sidekix thinks.</p>
                  <FluffyPreviewControl />
                </fieldset>
              )}
              {characterById(settings.skin || DEFAULT_CHARACTER).type === "visi" && (
                <fieldset className="character-picker">
                  <legend className="set-label">Look</legend>
                  <p className="set-hint">Visi comes in seven figures. Its colours follow its feelings.</p>
                  <div role="radiogroup" aria-label="Visi look" className="character-options">
                    {VISI_FIGURES.map((figure) => (
                      <label key={figure} className="character-option">
                        <input
                          type="radio"
                          name="visi-figure"
                          value={figure}
                          checked={(settings.visiFigure || DEFAULT_VISI_FIGURE) === figure}
                          onChange={() => {
                            setVisiFigure(figure);
                            patch({ visiFigure: figure });
                            void saveSettings({ ...settings, visiFigure: figure }).then(onSaved).catch(() => undefined);
                          }}
                        />
                        <span className="character-name">{figure[0].toUpperCase() + figure.slice(1)}</span>
                      </label>
                    ))}
                  </div>
                </fieldset>
              )}
              {characterById(settings.skin || DEFAULT_CHARACTER).type === "visi" && (
                <fieldset className="character-picker">
                  <legend className="set-label">Feelings</legend>
                  <p className="set-hint">Play one on Visi. It watches your cursor; click it to startle it, double-click to delight it.</p>
                  <div className="fluffy-play">
                    {VISI_FEELINGS.map((feeling) => (
                      <button key={feeling} type="button" onClick={() => visiPlay(feeling)}>
                        {feeling[0].toUpperCase() + feeling.slice(1)}
                      </button>
                    ))}
                  </div>
                </fieldset>
              )}
              </div></CollapsibleSection>
              <SettingsGroup id="desktop-crew" title="Desktop & Notch" description="Crew, window melding, Dynamic Island strip, size, motion, and ambient glass.">
              <DesktopCrew selected={selectedCharacter.id} />
              <div data-setting-id="meld-setting"><MeldSetting settings={settings} patch={patch} /></div>
              <div data-setting-id="flame-aura">
                <SettingSwitch
                  id="flame-aura"
                  checked={flamePrefs.enabled}
                  onChange={(checked) => setFlamePrefs({ enabled: checked })}
                  hint="Volumetric WebGL plasma fire around Grok Bot that reacts to motion and voice. Saves automatically."
                >
                  Volumetric Flame Aura (Grok Bot)
                </SettingSwitch>
                {flamePrefs.enabled && (
                  <Field id="flame-style" label="Flame palette" hint="Recon matches electric-blue corona into magenta and gold.">
                    <select
                      id="flame-style"
                      className="set-select"
                      value={flamePrefs.style}
                      onChange={(e) => setFlamePrefs({ style: e.target.value as FlameStyle })}
                    >
                      <option value="recon">Recon (Blue · Pink · Gold)</option>
                      <option value="solar">Solar (Crimson · Orange · Gold)</option>
                      <option value="plasma">Plasma (Cyan · Violet)</option>
                    </select>
                  </Field>
                )}
              </div>
              <SettingSwitch
                id="dynamic-island-enabled"
                checked={settings.dynamicIslandEnabled !== false}
                onChange={(checked) => {
                  patch({ dynamicIslandEnabled: checked });
                  void saveSettings({ ...settings, dynamicIslandEnabled: checked }).then(onSaved).catch(() => undefined);
                }}
                hint="Hugs the MacBook notch with live attention alerts, FTS5 search, trackpad haptics, and drag-to-chat."
              >
                Dynamic Island notch strip (macOS)
              </SettingSwitch>
              <Field
                id="dynamic-island-idle"
                label="Dynamic Island when idle"
                hint="Hug the notch with calm companion eyes, or tuck away until Sidekix is working or needs you."
              >
                <select
                  id="dynamic-island-idle"
                  className="set-select"
                  value={settings.dynamicIslandIdleMode === "hidden" ? "hidden" : "notch"}
                  disabled={settings.dynamicIslandEnabled === false}
                  onChange={(event) => {
                    const mode = event.target.value === "hidden" ? "hidden" : "notch";
                    patch({ dynamicIslandIdleMode: mode });
                    void saveSettings({ ...settings, dynamicIslandIdleMode: mode }).then(onSaved).catch(() => undefined);
                  }}
                >
                  <option value="notch">Hug notch when idle</option>
                  <option value="hidden">Hide when idle</option>
                </select>
              </Field>
              <Field
                id="companion-scale"
                label={
                  <>
                    Companion size <span className="companion-size-value">{settings.companionScale ?? 100}%</span>
                  </>
                }
                hint="50% to 200%. Changes live."
              >
                <input
                  id="companion-scale"
                  type="range"
                  min={50}
                  max={200}
                  step={10}
                  value={settings.companionScale ?? 100}
                  onChange={(event) => {
                    const value = Number(event.target.value);
                    patch({ companionScale: value });
                    void saveSettings({ ...settings, companionScale: value }).then(onSaved).catch(() => undefined);
                  }}
                />
              </Field>
              <SettingSwitch
                id="companion-motion"
                checked={settings.companionMotion !== false}
                onChange={(checked) => patch({ companionMotion: checked })}
                hint="Off gives a calm companion that stays put."
              >
                Companion motion: toss the orb around and let it fall back onto the taskbar
              </SettingSwitch>
              <SettingSwitch id="show-eyes" checked={settings.showEyes === true} onChange={(checked) => patch({ showEyes: checked })}>
                Show eyes on the orb
              </SettingSwitch>
              <SettingSwitch
                id="glass-background"
                checked={settings.glassBackground !== false}
                onChange={(checked) => patch({ glassBackground: checked })}
                hint="Slowly drifting light orbs under dark glass behind the chat. Off brings back the Grain glow background."
              >
                Ambient glass background
              </SettingSwitch>
              <Field id="glass-shape" label="Ambient look" hint="Drift is the dark navy default; Halo is a brighter centred glow, dimmed more for readability.">
                <select
                  id="glass-shape"
                  className="set-select"
                  value={settings.glassShape === "egg" ? "egg" : "drops"}
                  disabled={settings.glassBackground === false}
                  onChange={(event) => patch({ glassShape: event.target.value === "egg" ? "egg" : "drops" })}
                >
                  <option value="drops">Drift</option>
                  <option value="egg">Halo</option>
                </select>
              </Field>
              </SettingsGroup>
              <SettingsGroup id="about-me" title="About you" description="Personal context sent with every message so Grok knows your setup.">
                <Field id="about" label="About me" hint="Clear it anytime if you don't want it sent.">
                  <textarea
                    id="about"
                    rows={4}
                    placeholder="Optional. Example: I use Python on macOS, prefer short answers."
                    value={settings.aboutMe}
                    onChange={(event) => patch({ aboutMe: event.target.value })}
                  />
                </Field>
              </SettingsGroup>
            </>
          )}

          {section === "shortcuts" && (
            <ActionsEditor abilities={abilities} settings={settings} onChange={(saved) => { setSettings(saved); onSaved(saved); }} />
          )}

          {section === "instant" && <InstantActionsSettings openDisclosures={openDisclosures} />}

          {section === "permissions" && <PermissionsTab openDisclosures={openDisclosures} />}

          {section === "connectors" && <div data-setting-id="connectors-mcp"><ConnectorsTab /></div>}

          {section === "advanced" && (
            <>
              <SettingsGroup title="Behavior" description="Startup, fullscreen visibility, and screen-capture helpers.">
              <SettingSwitch
                id="autohide"
                checked={settings.autohideFullscreen}
                onChange={(checked) => patch({ autohideFullscreen: checked })}
              >
                Fade out when a fullscreen app is in front
              </SettingSwitch>
              <SettingSwitch id="login-start" checked={settings.launchAtLogin} onChange={(checked) => patch({ launchAtLogin: checked })}>
                Start Sidekix when you sign in
              </SettingSwitch>
              <SettingSwitch
                id="allow-analysis"
                checked={settings.allowWindowAnalysis !== false}
                onChange={(checked) => patch({ allowWindowAnalysis: checked })}
                hint="Sidekix captures a window only when you ask, and sends the picture to xAI with your question. It is never saved."
              >
                Allow window analysis
              </SettingSwitch>
              <SettingSwitch id="circle-snip" checked={settings.circleSnip !== false} onChange={(checked) => patch({ circleSnip: checked })}>
                {prettyShortcutText("Circle to snip (Ctrl+Shift + draw)")}
              </SettingSwitch>
              <SettingSwitch
                id="offer-help"
                checked={settings.offerHelp !== false}
                onChange={(checked) => patch({ offerHelp: checked })}
                hint="Sidekix only asks; nothing is captured unless you say yes."
              >
                Offer help when something goes wrong
              </SettingSwitch>
              </SettingsGroup>
              <CollapsibleSection id="brain-api" title="Local Brain API" description="Let other local apps on this Mac talk to Grok through Sidekix." badge={settings.brainApi ? ("Port " + (settings.brainPort ?? 7741)) : "Off"} forceOpen={openDisclosures.has("brain-api") || settings.brainApi === true}><div data-setting-id="brain-api">
              <SettingSwitch
                id="brain-api"
                checked={settings.brainApi === true}
                onChange={(checked) => patch({ brainApi: checked })}
                hint="Other apps on this PC can talk to Grok through Sidekix. Off by default."
              >
                Let other apps use Sidekix's brain (local only)
              </SettingSwitch>
              {settings.brainApi === true && (
                <div className="brain-row">
                  <label htmlFor="brain-port">Port</label>
                  <input
                    id="brain-port"
                    inputMode="numeric"
                    value={String(settings.brainPort ?? 7741)}
                    onChange={(event) => {
                      const port = Number.parseInt(event.target.value.replace(/\D/g, ""), 10);
                      patch({ brainPort: Number.isFinite(port) ? Math.min(port, 65535) : 7741 });
                    }}
                  />
                  <button
                    type="button"
                    disabled={!settings.brainToken}
                    onClick={() => {
                      void navigator.clipboard
                        .writeText(settings.brainToken)
                        .then(() => setBrainNote("Token copied. Paste it as the API key in the other app."))
                        .catch(() => setBrainNote("Couldn't copy the token."));
                    }}
                  >
                    Copy token
                  </button>
                  <p className="brain-note">
                    {brainNote ||
                      (settings.brainToken
                        ? `Other apps use http://127.0.0.1:${settings.brainPort ?? 7741}/v1 with this token.`
                        : "Save to create a token.")}
                  </p>
                </div>
              )}
              </div></CollapsibleSection>
              <SettingsGroup id="danger-zone" title="Danger zone" description="Irreversible or app-level session actions." danger>
                <div className="set-inline-actions">
                  <button type="button" onClick={() => { void clearHistory().then(() => { onCleared(); setStatus("History cleared."); }).catch((err: unknown) => setError(errorText(err))); }}>Clear history</button>
                  <button type="button" className="danger" onClick={() => void quitApp()}>Quit Sidekix</button>
                </div>
              </SettingsGroup>
            </>
          )}
          </div>
        </div>
        {!current.autoSaves && (isDirty || status || error) && (
          <div className={"sx-savebar" + (isDirty ? " is-dirty" : "")}>
            <span className={"sx-savebar-msg" + (error ? " is-error" : isDirty ? " is-dirty" : " is-ok")} role={error ? "alert" : undefined} aria-live="polite">{error || (isDirty ? "You have unsaved changes." : status)}</span>
            {isDirty && (
              <div className="sx-savebar-actions">
                <button type="button" className="sx-btn-ghost" onClick={() => { if (savedSnapshot) setSettings(savedSnapshot); setError(""); setStatus(""); }}>Reset</button>
                <button type="submit" className="sx-btn-primary">Save changes</button>
              </div>
            )}
          </div>
        )}
      </div>
    </form>
  );
}
