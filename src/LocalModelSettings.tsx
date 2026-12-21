// v0.9.5: Settings > Account > "Use a local model". Chat goes to an OpenAI-compatible server
// (LM Studio, Ollama, or one on another computer on the network) instead of xAI.

import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import OrbSwitch from "@/components/orb/OrbSwitch";
import { errorText, type Settings } from "./api";

interface LocalModelInfo {
  id: string;
  contextTokens?: number | null;
}

const PRESETS = [
  { id: "lmstudio", label: "LM Studio (http://localhost:1234/v1)", url: "http://localhost:1234/v1" },
  { id: "ollama", label: "Ollama (http://localhost:11434/v1)", url: "http://localhost:11434/v1" },
  { id: "custom", label: "Custom (another port or computer)", url: "" },
];

export function LocalModelSettings({ settings, patch }: { settings: Settings; patch: (partial: Partial<Settings>) => void }) {
  const base = settings.localBaseUrl ?? "http://localhost:1234/v1";
  const preset = PRESETS.find((p) => p.url && p.url === base.replace(/\/+$/, ""))?.id ?? "custom";
  const [models, setModels] = useState<LocalModelInfo[]>([]);
  const [listNote, setListNote] = useState("");
  const [testNote, setTestNote] = useState<{ ok: boolean; text: string } | null>(null);
  const [busy, setBusy] = useState<"list" | "test" | null>(null);
  const enabled = settings.localEnabled === true;

  async function refresh(silent = false) {
    setBusy("list");
    if (!silent) setListNote("");
    try {
      const list = await invoke<LocalModelInfo[]>("local_models", { baseUrl: base, apiKey: settings.localApiKey ?? "" });
      setModels(list);
      setListNote(list.length ? `${list.length} model${list.length === 1 ? '' : 's'} found.` : "The server answered, but lists no models. Load one in LM Studio or pull one in Ollama.");
      const current = list.find((m) => m.id === settings.localModel);
      if (current && (current.contextTokens ?? 0) !== (settings.localContextTokens ?? 0)) patch({ localContextTokens: current.contextTokens ?? 0 });
      if (!settings.localModel && list.length === 1) patch({ localModel: list[0].id, localContextTokens: list[0].contextTokens ?? 0 });
    } catch (err) {
      setModels([]);
      setListNote(errorText(err));
    } finally {
      setBusy(null);
    }
  }

  useEffect(() => {
    if (enabled) void refresh(true);
    // Only when the section is switched on.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [enabled]);

  async function test() {
    setBusy("test");
    setTestNote(null);
    try {
      const text = await invoke<string>("local_test", { baseUrl: base, apiKey: settings.localApiKey ?? "", model: settings.localModel ?? "" });
      setTestNote({ ok: true, text });
    } catch (err) {
      setTestNote({ ok: false, text: errorText(err) });
    } finally {
      setBusy(null);
    }
  }

  const chosen = settings.localModel ?? "";
  const options = models.some((m) => m.id === chosen) || !chosen ? models : [{ id: chosen }, ...models];

  return (
    <div className="local-model">
      <div className="set-row set-toggle">
        <div className="set-text">
          <label htmlFor="local-enabled" className="set-label">Use a local model</label>
          <p className="set-hint">
            Send chat, window-chain and document questions to a model on this computer or your network (LM Studio, Ollama or any
            OpenAI-compatible server) instead of the cloud. Voice still uses your xAI key.
          </p>
        </div>
        <OrbSwitch id="local-enabled" checked={enabled} onChange={(checked) => patch({ localEnabled: checked, providerMode: checked ? "local" : "api_key" })} width={44} height={24} radius={12}
          trackColor="rgba(244, 241, 234, 0.16)" trackOnColor="#3ee0c8" thumbColor="#f4f1ea" thumbOnColor="#10231f" />
      </div>
      {enabled && (
        <div className="local-model-fields">
          <label className="set-label" htmlFor="local-preset">Server</label>
          <select id="local-preset" value={preset} onChange={(e) => {
            const p = PRESETS.find((x) => x.id === e.target.value);
            if (p?.url) patch({ localBaseUrl: p.url });
            else if (preset !== "custom") patch({ localBaseUrl: base });
          }}>
            {PRESETS.map((p) => <option key={p.id} value={p.id}>{p.label}</option>)}
          </select>
          <label className="set-label" htmlFor="local-base">Base URL</label>
          <input id="local-base" type="text" spellCheck={false} autoCapitalize="off" autoCorrect="off" value={base}
            placeholder="http://192.168.1.20:1234/v1" onChange={(e) => patch({ localBaseUrl: e.target.value })} />
          <p className="set-hint">For LM Studio on another computer, use its address, e.g. http://192.168.1.20:1234/v1, and turn on "Serve on Local Network" in LM Studio.</p>
          <label className="set-label" htmlFor="local-key">API key (optional)</label>
          <input id="local-key" type="password" autoComplete="off" value={settings.localApiKey ?? ""} onChange={(e) => patch({ localApiKey: e.target.value })} />
          <label className="set-label" htmlFor="local-model">Model</label>
          <div className="key-row">
            <select id="local-model" value={chosen} onChange={(e) => {
              const m = models.find((x) => x.id === e.target.value);
              patch({ localModel: e.target.value, localContextTokens: m?.contextTokens ?? 0 });
            }}>
              <option value="">{options.length ? "Pick a model" : "No models loaded"}</option>
              {options.map((m) => <option key={m.id} value={m.id}>{m.id}{m.contextTokens ? " (" + Math.round(m.contextTokens / 1024) + "k context)" : ""}</option>)}
            </select>
            <button type="button" disabled={busy !== null} onClick={() => void refresh()}>{busy === "list" ? "Loading…" : "Refresh"}</button>
          </div>
          {listNote && <p className="set-hint">{listNote}</p>}
          <div className="set-inline-actions">
            <button type="button" disabled={busy !== null || !chosen} onClick={() => void test()}>{busy === "test" ? "Testing…" : "Test"}</button>
            {testNote && <span className={testNote.ok ? "local-ok" : "local-bad"}>{testNote.text}</span>}
          </div>
          <p className="set-hint">
            Local models answer chat only: web and X search, file tools and connectors stay with the cloud. Pictures are sent along; if the
            model can't see images, Sidekix retries without the picture. Speech-to-text and spoken replies need an xAI key.
          </p>
          <p className="set-hint">Press Save to keep these settings.</p>
        </div>
      )}
    </div>
  );
}

interface Caps {
  os: string;
  meldSupported: boolean;
  meldNote: string;
}

/** v0.9.5: Settings > Companion > window melding and stacking, with the system's support. */
export function MeldSetting({ settings, patch }: { settings: Settings; patch: (partial: Partial<Settings>) => void }) {
  const [caps, setCaps] = useState<Caps | null>(null);
  useEffect(() => {
    invoke<Caps>("platform_caps").then(setCaps).catch(() => setCaps({ os: "", meldSupported: true, meldNote: "" }));
  }, []);
  const supported = caps?.meldSupported ?? true;
  const on = supported && settings.windowMeld !== false;
  return (
    <div className={"set-row set-toggle" + (supported ? "" : " is-disabled")}>
      <div className="set-text">
        <label htmlFor="window-meld" className="set-label">Window melding and stacking</label>
        <p className="set-hint">
          {supported
            ? "Drop a companion next to a window to meld into it, and drag other windows onto it to stack them into one context chain."
            : caps?.meldNote || "Not supported on this system."}
          {supported && caps?.os === "linux" ? " On Linux this works in X11 sessions." : ""}
          {supported && caps?.os === "macos" && caps?.meldNote ? " " + caps.meldNote : ""}
        </p>
      </div>
      <OrbSwitch id="window-meld" checked={on} disabled={!supported} onChange={(checked) => patch({ windowMeld: checked })} width={44} height={24} radius={12}
        trackColor="rgba(244, 241, 234, 0.16)" trackOnColor="#3ee0c8" thumbColor="#f4f1ea" thumbOnColor="#10231f" />
    </div>
  );
}
