import { useEffect, useMemo, useState, type FormEvent } from "react";
import { listen } from "@tauri-apps/api/event";
import OrbSwitch from "@/components/orb/OrbSwitch";
import { CollapsibleSection } from "./settings/SettingsPrimitives";
import {
  errorText,
  instantActionsDelete,
  instantActionsDeleteAppPack,
  instantActionsDiscoverApps,
  instantActionsGenerateAppPack,
  instantActionsInstallRecipe,
  instantActionsList,
  instantActionsRecipePacks,
  instantActionsSetEnabled,
  instantActionsSetTier,
  instantActionsStats,
  instantActionsTest,
  instantActionsUpsert,
  getSettings,
  saveSettings,
  type DiscoveredApp,
  type InstantAction,
  type InstantActionStats,
  type InstantPermissionTier,
  type InstantRecipe,
  type InstantRecipePack,
  type InstantTargetType,
} from "../api";

type TierFilter = "all" | InstantPermissionTier;

const TIERS: { id: InstantPermissionTier; label: string; hint: string }[] = [
  { id: "instant", label: "Instant", hint: "Runs locally in ~10-30ms with zero LLM tokens" },
  { id: "ask_first", label: "Ask first", hint: "Always asks for approval before running" },
  { id: "ai", label: "AI", hint: "Always handled by the model instead of a shortcut" },
];

const TARGET_TYPES: { id: InstantTargetType; label: string; placeholder: string }[] = [
  { id: "native_app", label: "Native app", placeholder: "Google Chrome" },
  { id: "web_app", label: "Chrome web app", placeholder: "YT Music|YouTube Music|https://music.youtube.com" },
  { id: "url", label: "URL", placeholder: "https://www.google.com/search?q={query}" },
  { id: "applescript", label: "AppleScript", placeholder: "tell application \"Safari\" to activate" },
  { id: "browser_js", label: "Chrome JS snippet", placeholder: "document.querySelector('video')?.pause()" },
  { id: "hotkey", label: "Hotkey", placeholder: "cmd+t" },
  { id: "cdp_steps", label: "CDP Macro", placeholder: '{"startUrl":"https://lichess.org/storm","steps":[{"op":"click","text":"Start","optional":true}]}' },
  { id: "cdp_handoff", label: "CDP + Sidekick", placeholder: '{"url":"https://lichess.org/#ai","missionPrompt":"Play chess via web_look and web_click","goalSummary":"Auto-Play Chess"}' },
  { id: "command", label: "Command (Ask first)", placeholder: "echo hello" },
];

function formatSavedTime(ms: number): string {
  if (!ms || ms <= 0) return "0s";
  const sec = ms / 1000;
  if (sec < 60) return sec.toFixed(1) + "s";
  const mins = sec / 60;
  if (mins < 60) return mins.toFixed(1) + "m";
  return (mins / 60).toFixed(1) + "h";
}

function targetTypeLabel(tt: string): string {
  return TARGET_TYPES.find((t) => t.id === tt)?.label ?? tt;
}

interface FormState {
  id: string | null;
  title: string;
  triggersText: string;
  targetType: InstantTargetType;
  targetValue: string;
  appName: string;
  permissionTier: InstantPermissionTier;
  enabled: boolean;
}

const EMPTY_FORM: FormState = {
  id: null,
  title: "",
  triggersText: "",
  targetType: "url",
  targetValue: "",
  appName: "",
  permissionTier: "instant",
  enabled: true,
};

function categoryBadgeLabel(category: string, appKind: string): string {
  switch (category) {
    case "game":
      return "Auto · Game";
    case "media":
      return "Auto · Media";
    case "productivity":
      return "Auto · Productivity";
    case "social":
      return "Auto · Social";
    case "dev_tool":
      return "Auto · Dev Tool";
    case "web_app":
      return "Auto · Chrome Web App";
    case "native_app":
      return "Auto · Mac App";
    default:
      return appKind === "web_app" ? "Auto · Chrome Web App" : "Auto · Mac App";
  }
}

function originBadgeLabel(origin?: string, requiresAuth?: boolean): string | null {
  if (requiresAuth || origin === "api_hint") return "API · Needs Token";
  switch (origin) {
    case "manifest":
      return "Manifest";
    case "search_form":
      return "Search";
    case "page_link":
      return "Link";
    case "playbook":
      return "Playbook";
    case "media":
      return "Media";
    case "volume":
      return "Volume";
    case "cdp_macro":
      return "CDP Macro";
    case "cdp_handoff":
      return "CDP + Sidekick";
    case "fallback":
      return "Fallback";
    default:
      return null;
  }
}

export function InstantActionsSettings({ openDisclosures }: { openDisclosures?: Set<string> } = {}) {
  const [actions, setActions] = useState<InstantAction[]>([]);
  const [stats, setStats] = useState<InstantActionStats | null>(null);
  const [apps, setApps] = useState<DiscoveredApp[]>([]);
  const [recipePacks, setRecipePacks] = useState<InstantRecipePack[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");

  const [filterTier, setFilterTier] = useState<TierFilter>("all");
  const [search, setSearch] = useState("");
  const [appSearch, setAppSearch] = useState("");
  const [showAllApps, setShowAllApps] = useState(false);

  const [formOpen, setFormOpen] = useState(false);
  const [form, setForm] = useState<FormState>(EMPTY_FORM);
  const [saving, setSaving] = useState(false);
  const [confirmDeleteId, setConfirmDeleteId] = useState<string | null>(null);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [testingId, setTestingId] = useState<string | null>(null);
  const [chromeProfile, setChromeProfile] = useState("");
  const [chromeCustom, setChromeCustom] = useState(false);
  const [customDraft, setCustomDraft] = useState("");

  async function refreshAll() {
    try {
      const [list, st, disc, packs] = await Promise.all([
        instantActionsList(),
        instantActionsStats(),
        instantActionsDiscoverApps(),
        instantActionsRecipePacks(),
      ]);
      setActions(list);
      setStats(st);
      setApps(disc);
      setRecipePacks(packs);
      setError("");
    } catch (err) {
      setError(errorText(err));
    } finally {
      setLoading(false);
    }
  }

  useEffect(() => {
    void getSettings()
      .then((st) => {
        const v = (st.chromeProfileDir ?? "").trim();
        setChromeProfile(v);
        if (v && !["Default", "Profile 1", "Profile 2", "Profile 3"].includes(v)) {
          setChromeCustom(true);
          setCustomDraft(v);
        }
      })
      .catch(() => undefined);
  }, []);

  async function saveChromeProfile(value: string) {
    const clean = value.trim();
    if (clean && !/^[A-Za-z0-9 _-]{1,64}$/.test(clean)) {
      setError("Profile folder names only use letters, numbers, spaces, - and _ (for example Profile 1).");
      return;
    }
    try {
      const st = await getSettings();
      const saved = await saveSettings({ ...st, chromeProfileDir: clean });
      setChromeProfile((saved.chromeProfileDir ?? clean).trim());
      setError("");
      flashNotice(clean ? "Chrome profile set to " + clean + "." : "Chrome profile: Auto (last active).");
    } catch (err) {
      setError(errorText(err));
    }
  }

  async function onTest(action: InstantAction) {
    setTestingId(action.id);
    try {
      const res = await instantActionsTest(action.id);
      if (res.executed) {
        flashNotice("Saved to SQLite · ⚡ " + action.title + " · " + res.elapsedMs + " ms");
      } else {
        setError("⚡ " + action.title + " couldn't run: " + (res.error ?? "unknown error"));
      }
      await refreshAll();
    } catch (err) {
      setError(errorText(err));
    } finally {
      setTestingId(null);
    }
  }

  useEffect(() => {
    void refreshAll();
    const unlisten = listen("instant-actions-changed", () => {
      void refreshAll();
    });
    return () => {
      void unlisten.then((off) => off());
    };
  }, []);

  function flashNotice(msg: string) {
    setNotice(msg);
    window.setTimeout(() => {
      setNotice((cur) => (cur === msg ? "" : cur));
    }, 2600);
  }

  const filteredActions = useMemo(() => {
    const q = search.trim().toLowerCase();
    return actions.filter((a) => {
      if (filterTier !== "all" && a.permissionTier !== filterTier) return false;
      if (!q) return true;
      return (
        a.title.toLowerCase().includes(q) ||
        (a.appName ?? "").toLowerCase().includes(q) ||
        a.targetValue.toLowerCase().includes(q) ||
        a.triggers.some((t) => t.toLowerCase().includes(q))
      );
    });
  }, [actions, filterTier, search]);

  const filteredApps = useMemo(() => {
    const q = appSearch.trim().toLowerCase();
    const list = q ? apps.filter((a) => a.name.toLowerCase().includes(q)) : apps;
    return showAllApps ? list : list.slice(0, 14);
  }, [apps, appSearch, showAllApps]);

  const existingPackAppNames = useMemo(
    () => new Set(recipePacks.map((p) => p.appName.toLowerCase())),
    [recipePacks],
  );

  function openNewForm() {
    setForm(EMPTY_FORM);
    setFormOpen(true);
    setError("");
  }

  function openEditForm(action: InstantAction) {
    setForm({
      id: action.id,
      title: action.title,
      triggersText: action.triggers.join(", "),
      targetType: action.targetType,
      targetValue: action.targetValue,
      appName: action.appName ?? "",
      permissionTier: action.permissionTier,
      enabled: action.enabled,
    });
    setFormOpen(true);
    setError("");
  }

  async function onSubmitForm(e: FormEvent) {
    e.preventDefault();
    const triggers = form.triggersText
      .split(",")
      .map((s) => s.trim())
      .filter(Boolean);
    if (!form.title.trim()) {
      setError("Give this action a name.");
      return;
    }
    if (triggers.length === 0) {
      setError("Add at least one trigger phrase.");
      return;
    }
    if (!form.targetValue.trim()) {
      setError("Enter a target app, URL, or snippet.");
      return;
    }
    setSaving(true);
    try {
      const saved = await instantActionsUpsert({
        id: form.id ?? undefined,
        title: form.title.trim(),
        triggers,
        targetType: form.targetType,
        targetValue: form.targetValue.trim(),
        appName: form.appName.trim() || undefined,
        permissionTier: form.permissionTier,
        enabled: form.enabled,
        source: form.id ? undefined : "user",
      });
      setFormOpen(false);
      setForm(EMPTY_FORM);
      setError("");
      flashNotice(
        saved.permissionTier === "ask_first" && form.permissionTier === "instant"
          ? "Saved \"" + saved.title + "\" as Ask first for safety."
          : "Saved \"" + saved.title + "\".",
      );
      await refreshAll();
    } catch (err) {
      setError(errorText(err));
    } finally {
      setSaving(false);
    }
  }

  async function onChangeTier(action: InstantAction, tier: InstantPermissionTier) {
    setBusyId(action.id);
    try {
      const updated = await instantActionsSetTier(action.id, tier);
      if (tier === "instant" && updated.permissionTier === "ask_first") {
        flashNotice("\"" + action.title + "\" stays on Ask first for safety.");
      }
      await refreshAll();
    } catch (err) {
      setError(errorText(err));
    } finally {
      setBusyId(null);
    }
  }

  async function onToggleEnabled(action: InstantAction, enabled: boolean) {
    setBusyId(action.id);
    try {
      await instantActionsSetEnabled(action.id, enabled);
      await refreshAll();
    } catch (err) {
      setError(errorText(err));
    } finally {
      setBusyId(null);
    }
  }

  async function onDelete(id: string) {
    setBusyId(id);
    try {
      await instantActionsDelete(id);
      setConfirmDeleteId(null);
      flashNotice("Action removed.");
      await refreshAll();
    } catch (err) {
      setError(errorText(err));
    } finally {
      setBusyId(null);
    }
  }

  async function onQuickAddApp(app: DiscoveredApp) {
    setBusyId("app:" + app.name);
    try {
      const lower = app.name.toLowerCase();
      await instantActionsUpsert({
        title: "Open " + app.name,
        triggers: ["open " + lower, "launch " + lower],
        targetType: app.kind === "web_app" ? "web_app" : "native_app",
        targetValue: app.name,
        appName: app.name,
        permissionTier: "instant",
        enabled: true,
        source: "user",
      });
      const pack = await instantActionsGenerateAppPack(app.name, app.path, app.kind);
      flashNotice(
        "⚡ Added Open " +
          app.name +
          " + generated " +
          app.name +
          " recipe pack (" +
          pack.recipes.length +
          " actions).",
      );
      await refreshAll();
    } catch (err) {
      setError(errorText(err));
    } finally {
      setBusyId(null);
    }
  }

  async function onGeneratePackOnly(app: DiscoveredApp) {
    setBusyId("genpack:" + app.name);
    try {
      const pack = await instantActionsGenerateAppPack(app.name, app.path, app.kind);
      flashNotice(
        "Generated " + app.name + " recipe pack (" + pack.recipes.length + " actions).",
      );
      await refreshAll();
    } catch (err) {
      setError(errorText(err));
    } finally {
      setBusyId(null);
    }
  }

  async function onRefreshPack(pack: InstantRecipePack) {
    setBusyId("refresh:" + pack.packId);
    try {
      const kind = pack.appKind === "web_app" ? "web_app" : "native_app";
      await instantActionsGenerateAppPack(pack.appName, pack.appPath ?? null, kind);
      flashNotice("Refreshed " + pack.title + " recipe pack.");
      await refreshAll();
    } catch (err) {
      setError(errorText(err));
    } finally {
      setBusyId(null);
    }
  }

  async function onDeletePack(pack: InstantRecipePack) {
    setBusyId("delpack:" + pack.packId);
    try {
      await instantActionsDeleteAppPack(pack.packId);
      flashNotice("Removed " + pack.title + " recipe pack.");
      await refreshAll();
    } catch (err) {
      setError(errorText(err));
    } finally {
      setBusyId(null);
    }
  }

  async function onInstallRecipe(recipe: InstantRecipe) {
    setBusyId(recipe.id);
    try {
      await instantActionsInstallRecipe(recipe.id);
      flashNotice("Added \"" + recipe.title + "\".");
      await refreshAll();
    } catch (err) {
      setError(errorText(err));
    } finally {
      setBusyId(null);
    }
  }

  async function onInstallPack(items: InstantRecipe[], packTitle: string) {
    const missing = items.filter((r) => !r.installed && !r.requiresAuth);
    if (missing.length === 0) return;
    setBusyId("pack:" + packTitle);
    try {
      for (const r of missing) {
        await instantActionsInstallRecipe(r.id);
      }
      flashNotice("Added " + missing.length + " " + packTitle + " shortcuts.");
      await refreshAll();
    } catch (err) {
      setError(errorText(err));
    } finally {
      setBusyId(null);
    }
  }

  if (loading) {
    return <div className="set-card">Loading Instant Actions…</div>;
  }

  const activePlaceholder =
    TARGET_TYPES.find((t) => t.id === form.targetType)?.placeholder ?? "";

  const filterTabs: { id: TierFilter; label: string }[] = [
    { id: "all", label: "All (" + actions.length + ")" },
    { id: "instant", label: "Instant (" + actions.filter((a) => a.permissionTier === "instant").length + ")" },
    { id: "ask_first", label: "Ask first (" + actions.filter((a) => a.permissionTier === "ask_first").length + ")" },
    { id: "ai", label: "AI (" + actions.filter((a) => a.permissionTier === "ai").length + ")" },
  ];

  return (
    <div className="instant-tab">
      {error && <div className="instant-banner is-error">{error}</div>}
      {notice && <div className="instant-banner is-ok">{notice}</div>}

      <section className="set-card instant-stats-bar" aria-label="Instant Actions summary">
        <div className="instant-stat">
          <span className="instant-stat-val">{stats?.activeInstant ?? 0}</span>
          <span className="instant-stat-label">Active Instant</span>
        </div>
        <div className="instant-stat">
          <span className="instant-stat-val">{stats?.totalHits ?? 0}</span>
          <span className="instant-stat-label">Total Hits</span>
        </div>
        <div className="instant-stat">
          <span className="instant-stat-val">{formatSavedTime(stats?.totalMsSaved ?? 0)}</span>
          <span className="instant-stat-label">Time Saved</span>
        </div>
        <div className="instant-stat">
          <span className="instant-stat-val">{stats?.llmCallsSkipped ?? 0}</span>
          <span className="instant-stat-label">LLM Calls Skipped</span>
        </div>
      </section>

      <section className="set-card" aria-labelledby="instant-list-heading" data-setting-id="instant-actions-list">
        <div className="instant-toolbar">
          <div>
            <h3 id="instant-list-heading" className="perm-heading">Your Instant Actions</h3>
            <p className="set-hint">
              Click any badge to switch between <strong>Instant</strong> (zero tokens, ~15ms),{" "}
              <strong>Ask first</strong> (normal approval), or <strong>AI</strong> (handled by the model).
            </p>
          </div>
          <button type="button" className="instant-primary-btn" onClick={openNewForm}>
            + New action
          </button>
        </div>

        <div className="instant-filters">
          <div className="instant-filter-pills" role="tablist" aria-label="Filter by tier">
            {filterTabs.map((pill) => (
              <button
                key={pill.id}
                type="button"
                role="tab"
                aria-selected={filterTier === pill.id}
                className={"instant-pill" + (filterTier === pill.id ? " is-active" : "")}
                onClick={() => setFilterTier(pill.id)}
              >
                {pill.label}
              </button>
            ))}
          </div>
          <input
            type="search"
            className="instant-search"
            placeholder="Filter by phrase or app…"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
          />
        </div>

        {formOpen && (
          <form className="instant-form" onSubmit={(e) => void onSubmitForm(e)}>
            <div className="instant-form-head">
              <strong>{form.id ? "Edit Instant Action" : "New Instant Action"}</strong>
              <button type="button" className="instant-ghost-btn" onClick={() => setFormOpen(false)}>
                Cancel
              </button>
            </div>
            <div className="instant-form-grid">
              <label className="instant-field">
                <span>Name</span>
                <input
                  type="text"
                  value={form.title}
                  onChange={(e) => setForm((f) => ({ ...f, title: e.target.value }))}
                  placeholder="e.g. Search YouTube Music"
                />
              </label>
              <label className="instant-field">
                <span>App label (optional)</span>
                <input
                  type="text"
                  value={form.appName}
                  onChange={(e) => setForm((f) => ({ ...f, appName: e.target.value }))}
                  placeholder="e.g. YouTube Music"
                />
              </label>
              <label className="instant-field instant-field-wide">
                <span>Trigger phrases (comma-separated — use {"{query}"} for search)</span>
                <input
                  type="text"
                  value={form.triggersText}
                  onChange={(e) => setForm((f) => ({ ...f, triggersText: e.target.value }))}
                  placeholder="open google, go to google"
                />
              </label>
              <label className="instant-field">
                <span>Target type</span>
                <select
                  value={form.targetType}
                  onChange={(e) =>
                    setForm((f) => ({
                      ...f,
                      targetType: e.target.value as InstantTargetType,
                      permissionTier:
                        e.target.value === "command" ? "ask_first" : f.permissionTier,
                    }))
                  }
                >
                  {TARGET_TYPES.map((t) => (
                    <option key={t.id} value={t.id}>
                      {t.label}
                    </option>
                  ))}
                </select>
              </label>
              <label className="instant-field">
                <span>Permission tier</span>
                <div className="instant-tier-seg">
                  {TIERS.map((t) => (
                    <button
                      key={t.id}
                      type="button"
                      className={"instant-tier-btn is-" + t.id + (form.permissionTier === t.id ? " is-selected" : "")}
                      onClick={() => setForm((f) => ({ ...f, permissionTier: t.id }))}
                      title={t.hint}
                    >
                      {t.label}
                    </button>
                  ))}
                </div>
              </label>
              <label className="instant-field instant-field-wide">
                <span>Target value</span>
                <input
                  type="text"
                  value={form.targetValue}
                  onChange={(e) => setForm((f) => ({ ...f, targetValue: e.target.value }))}
                  placeholder={activePlaceholder}
                />
              </label>
            </div>
            {form.targetType === "command" && (
              <p className="set-hint">
                Shell commands always use <strong>Ask first</strong> so nothing risky runs without your approval.
              </p>
            )}
            <div className="instant-form-actions">
              <button type="submit" className="instant-primary-btn" disabled={saving}>
                {saving ? "Saving…" : form.id ? "Save changes" : "Add action"}
              </button>
            </div>
          </form>
        )}

        {filteredActions.length === 0 ? (
          <p className="set-hint perm-empty">No matching actions yet.</p>
        ) : (
          <ul className="instant-list">
            {filteredActions.map((action) => (
              <li key={action.id} className={"instant-row" + (action.enabled ? "" : " is-disabled")}>
                <div className="instant-row-main">
                  <div className="instant-row-title-line">
                    <span className="instant-row-title">{action.title}</span>
                    {action.appName && <span className="instant-app-badge">{action.appName}</span>}
                    <span className="instant-type-badge">{targetTypeLabel(action.targetType)}</span>
                  </div>
                  <div className="instant-triggers">
                    {action.triggers.map((t) => (
                      <span key={t} className="instant-trigger-pill">
                        {t}
                      </span>
                    ))}
                  </div>
                  <div className="instant-row-meta">
                    <span>{action.hitCount} {action.hitCount === 1 ? "hit" : "hits"}</span>
                    {action.estMsSaved > 0 && (
                      <span>· Saved {formatSavedTime(action.estMsSaved)}</span>
                    )}
                  </div>
                </div>

                <div className="instant-row-controls">
                  <div className="instant-tier-seg" role="group" aria-label={"Tier for " + action.title}>
                    {TIERS.map((t) => (
                      <button
                        key={t.id}
                        type="button"
                        disabled={busyId === action.id}
                        className={"instant-tier-btn is-" + t.id + (action.permissionTier === t.id ? " is-selected" : "")}
                        onClick={() => void onChangeTier(action, t.id)}
                        title={t.hint}
                      >
                        {t.label}
                      </button>
                    ))}
                  </div>

                  <OrbSwitch
                    checked={action.enabled}
                    onChange={(checked: boolean) => void onToggleEnabled(action, checked)}
                    aria-label={"Enable " + action.title}
                  />

                  <button
                    type="button"
                    className="instant-ghost-btn instant-test-btn"
                    disabled={testingId === action.id}
                    title={"Test " + action.title + " now"}
                    aria-label={"Test " + action.title}
                    onClick={() => void onTest(action)}
                  >
                    {testingId === action.id ? "…" : "▶ Test"}
                  </button>

                  <button
                    type="button"
                    className="instant-ghost-btn"
                    onClick={() => openEditForm(action)}
                  >
                    Edit
                  </button>

                  {confirmDeleteId === action.id ? (
                    <span className="instant-confirm">
                      <button
                        type="button"
                        className="instant-danger-btn"
                        disabled={busyId === action.id}
                        onClick={() => void onDelete(action.id)}
                      >
                        Confirm
                      </button>
                      <button
                        type="button"
                        className="instant-ghost-btn"
                        onClick={() => setConfirmDeleteId(null)}
                      >
                        Cancel
                      </button>
                    </span>
                  ) : (
                    <button
                      type="button"
                      className="instant-ghost-btn"
                      onClick={() => setConfirmDeleteId(action.id)}
                    >
                      Delete
                    </button>
                  )}
                </div>
              </li>
            ))}
          </ul>
        )}
      </section>

      <CollapsibleSection
        id="instant-discovery"
        title="Recipe Packs & App Discovery"
        description="Install one-click action packs or scan installed Mac apps for custom packs."
        badge={recipePacks.length > 0 ? `${recipePacks.length} packs` : undefined}
        forceOpen={openDisclosures?.has("instant-discovery")}
      >
        <div data-setting-id="instant-discovery">
      <section className="set-card" aria-labelledby="instant-recipes-heading">
        <h3 id="instant-recipes-heading" className="perm-heading">Recipe Packs</h3>
        <p className="set-hint">
          One-click presets for your favorite web apps — play/pause, skip tracks, search, and scroll without writing code.
        </p>
        <div className="instant-packs-grid">
          {recipePacks.map((pack) => {
            const missingCount = pack.recipes.filter((r) => !r.installed && !r.requiresAuth).length;
            return (
              <div key={pack.packId} className="instant-pack-card">
                <div className="instant-pack-head">
                  <div className="instant-pack-title-wrap">
                    <strong title={pack.title}>{pack.title}</strong>
                    {!pack.isBuiltin && (
                      <span className="instant-pack-cat-badge">
                        {categoryBadgeLabel(pack.category, pack.appKind)}
                      </span>
                    )}
                    {!pack.isBuiltin && pack.probeSummary && (
                      <span className="instant-pack-probe-badge" title={pack.probeSummary}>
                        {pack.probeSummary}
                      </span>
                    )}
                  </div>
                  <div className="instant-pack-actions">
                    <button
                      type="button"
                      className="instant-pill"
                      disabled={missingCount === 0 || busyId === "pack:" + pack.title}
                      onClick={() => void onInstallPack(pack.recipes, pack.title)}
                    >
                      {missingCount === 0 ? "✓ All added" : "Add all (" + missingCount + ")"}
                    </button>
                    {!pack.isBuiltin && (
                      <>
                        <button
                          type="button"
                          className="instant-pack-icon-btn"
                          title={"Refresh " + pack.title + " recipe pack"}
                          disabled={busyId === "refresh:" + pack.packId}
                          onClick={() => void onRefreshPack(pack)}
                        >
                          {busyId === "refresh:" + pack.packId ? "Probing…" : "↻ Refresh"}
                        </button>
                        <button
                          type="button"
                          className="instant-pack-icon-btn is-danger"
                          title={"Remove " + pack.title + " recipe pack (keeps enabled actions)"}
                          disabled={busyId === "delpack:" + pack.packId}
                          onClick={() => void onDeletePack(pack)}
                        >
                          Remove
                        </button>
                      </>
                    )}
                  </div>
                </div>
                <ul className="instant-recipe-list">
                  {pack.recipes.map((r) => (
                    <li key={r.id} className="instant-recipe-row">
                      <div className="instant-recipe-info">
                        <span className="instant-recipe-title">
                          {r.title}
                          {!pack.isBuiltin && originBadgeLabel(r.origin, r.requiresAuth) && (
                            <span
                              className={
                                "instant-recipe-origin-tag" +
                                (r.requiresAuth
                                  ? " is-auth"
                                  : r.origin === "cdp_macro" || r.origin === "cdp_handoff"
                                    ? " is-cdp"
                                    : "")
                              }
                            >
                              {originBadgeLabel(r.origin, r.requiresAuth)}
                            </span>
                          )}
                          {r.permissionTier === "ask_first" && (
                            <span className="instant-recipe-tier-tag">Ask first</span>
                          )}
                        </span>
                        <span className="instant-recipe-trig">{r.triggers[0]}</span>
                        {(r.origin === "cdp_macro" || r.origin === "cdp_handoff") && (
                          <span className="instant-cdp-hint">
                            Runs in Sidekix Chrome without moving your mouse
                          </span>
                        )}
                        {r.needsNote && (
                          <span className="instant-recipe-note">{r.needsNote}</span>
                        )}
                      </div>
                      {r.requiresAuth ? (
                        <button
                          type="button"
                          className="instant-add-btn is-added is-auth-locked"
                          disabled
                          title={r.needsNote ?? "Requires authentication / API token"}
                        >
                          Needs Token
                        </button>
                      ) : (
                        <button
                          type="button"
                          className={"instant-add-btn" + (r.installed ? " is-added" : "")}
                          disabled={r.installed || busyId === r.id}
                          onClick={() => void onInstallRecipe(r)}
                        >
                          {r.installed ? "✓ Added" : "+ Add"}
                        </button>
                      )}
                    </li>
                  ))}
                </ul>
              </div>
            );
          })}
        </div>
      </section>

      <section className="set-card" aria-labelledby="instant-apps-heading">
        <div className="instant-toolbar">
          <div>
            <h3 id="instant-apps-heading" className="perm-heading">Installed Apps &amp; Chrome Web Apps</h3>
            <p className="set-hint">
              Detected from <code>/Applications</code> and Chrome Web Apps. One click turns any app into an instant launch phrase.
            </p>
          </div>
          <input
            type="search"
            className="instant-search"
            placeholder="Find an app…"
            value={appSearch}
            onChange={(e) => setAppSearch(e.target.value)}
          />
        </div>
        {filteredApps.length === 0 ? (
          <p className="set-hint perm-empty">No matching apps found.</p>
        ) : (
          <>
            <div className="instant-apps-grid">
              {filteredApps.map((app) => (
                <div key={app.kind + ":" + app.name} className="instant-app-chip">
                  <div className="instant-app-chip-text">
                    <span className="instant-app-chip-name">{app.name}</span>
                    <span className="instant-app-chip-kind">
                      {app.kind === "web_app" ? "Chrome Web App" : "Mac App"}
                    </span>
                  </div>
                  <div className="instant-app-chip-btns">
                    {app.alreadyAdded && !existingPackAppNames.has(app.name.toLowerCase()) && (
                      <button
                        type="button"
                        className="instant-pack-icon-btn"
                        title={"Generate a recipe pack for " + app.name}
                        disabled={busyId === "genpack:" + app.name}
                        onClick={() => void onGeneratePackOnly(app)}
                      >
                        {busyId === "genpack:" + app.name ? "Probing…" : "+ Pack"}
                      </button>
                    )}
                    <button
                      type="button"
                      className={"instant-add-btn" + (app.alreadyAdded ? " is-added" : "")}
                      disabled={app.alreadyAdded || busyId === "app:" + app.name}
                      onClick={() => void onQuickAddApp(app)}
                    >
                      {app.alreadyAdded ? "✓ Added" : busyId === "app:" + app.name ? "Probing…" : "⚡ Make Instant"}
                    </button>
                  </div>
                </div>
              ))}
            </div>
            {!appSearch.trim() && apps.length > 14 && (
              <div className="instant-more-row">
                <button
                  type="button"
                  className="instant-ghost-btn"
                  onClick={() => setShowAllApps((v) => !v)}
                >
                  {showAllApps ? "Show fewer apps" : "Show all " + apps.length + " apps"}
                </button>
              </div>
            )}
          </>
        )}
      </section>
        </div>
      </CollapsibleSection>

      <CollapsibleSection
        id="instant-chrome-profile"
        title="Chrome profile"
        description="Choose which Chrome profile Instant Actions open links and CDP sessions in."
        badge={chromeProfile ? chromeProfile : "Default"}
        forceOpen={openDisclosures?.has("instant-chrome-profile")}
      >
        <div data-setting-id="instant-chrome-profile">
      <section className="set-card instant-chrome-bar" aria-label="Chrome profile">
        <label>
          <span>Chrome profile</span>
          <select
            value={chromeCustom ? "__custom__" : chromeProfile}
            onChange={(e) => {
              const v = e.target.value;
              if (v === "__custom__") {
                setChromeCustom(true);
                setCustomDraft(chromeProfile);
                return;
              }
              setChromeCustom(false);
              void saveChromeProfile(v);
            }}
          >
            <option value="">Auto (last active)</option>
            <option value="Default">Default</option>
            <option value="Profile 1">Profile 1</option>
            <option value="Profile 2">Profile 2</option>
            <option value="Profile 3">Profile 3</option>
            <option value="__custom__">Custom…</option>
          </select>
        </label>
        {chromeCustom && (
          <span className="instant-chrome-custom">
            <input
              type="text"
              value={customDraft}
              placeholder="Profile folder, e.g. Profile 4"
              aria-label="Custom Chrome profile folder"
              onChange={(e) => setCustomDraft(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") {
                  e.preventDefault();
                  void saveChromeProfile(customDraft);
                }
              }}
            />
            <button type="button" className="instant-ghost-btn" onClick={() => void saveChromeProfile(customDraft)}>
              Set
            </button>
          </span>
        )}
        <p className="instant-chrome-note">
          If Chrome shows 'Who's using Chrome?', pick your profile here (or uncheck 'Show on startup' inside Chrome).
        </p>
      </section>

        </div>
      </CollapsibleSection>
    </div>
  );
}
