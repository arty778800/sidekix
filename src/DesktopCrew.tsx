// Settings > Companion > Desktop crew: spawn extra companions onto the desktop, see who is
// out, and dismiss them one by one or all at once. The windows themselves are made in Rust
// (buddies.rs).

import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { CHARACTERS, characterById } from "./characters/registry";
import { HIDDEN_GROKBOT_IDS } from "./characters/GrokBot3DFigure";

interface BuddyInfo {
  id: string;
  skin: string;
}

const CREW_PROVIDER_OPTIONS: { value: string; label: string }[] = [
  { value: "", label: "Global default" },
  { value: "api_key", label: "API Key" },
  { value: "grok", label: "Grok CLI" },
  { value: "claude", label: "Claude Code" },
  { value: "codex", label: "Codex" },
  { value: "gemini", label: "Gemini" },
  { value: "custom", label: "Custom ACP" },
  { value: "local", label: "Local" },
];

export function DesktopCrew({ selected }: { selected: string }) {
  const [crew, setCrew] = useState<BuddyInfo[]>([]);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  // Phase 2: per-companion provider overrides (buddy id -> provider), saved in settings.
  const [providers, setProviders] = useState<Record<string, string>>({});

  useEffect(() => {
    void invoke<Record<string, string>>("buddy_provider_overrides").then(setProviders).catch(() => undefined);
    const unlisten = listen<Record<string, string>>("companion-providers-changed", (event) => setProviders(event.payload));
    return () => {
      void unlisten.then((stop) => stop()).catch(() => undefined);
    };
  }, []);

  const setProvider = (id: string, provider: string) => {
    setError("");
    void invoke<Record<string, string>>("buddy_set_provider_override", { id, provider: provider || null })
      .then(setProviders)
      .catch((err: unknown) => setError(String(err)));
  };

  useEffect(() => {
    void invoke<BuddyInfo[]>("buddy_list").then(setCrew).catch(() => undefined);
    const unlisten = listen<BuddyInfo[]>("crew-changed", (event) => setCrew(event.payload));
    return () => {
      void unlisten.then((stop) => stop()).catch(() => undefined);
    };
  }, []);

  const run = (command: string, args?: Record<string, unknown>) => {
    setBusy(true);
    setError("");
    void invoke<BuddyInfo[]>(command, args)
      .then(setCrew)
      .catch((err: unknown) => setError(String(err)))
      .finally(() => setBusy(false));
  };

  const selectedName = characterById(selected).name;

  return (
    <fieldset className="character-picker desktop-crew">
      <legend className="set-label">Desktop crew</legend>
      <p className="set-hint">Put more companions on your desktop. They wander, can be tossed around, and react along with Sidekix. Right-click one to dismiss it.</p>
      <div className="set-inline-actions">
        <button type="button" disabled={busy} onClick={() => run("buddy_spawn", { skin: selected })}>
          Spawn {selectedName}
        </button>
        <button
          type="button"
          disabled={busy}
          onClick={() => run("buddy_spawn_many", { skins: CHARACTERS.map((c) => c.id).filter((id) => id !== selected && !HIDDEN_GROKBOT_IDS.has(id)) })}
        >
          Spawn all
        </button>
        {crew.length > 0 && (
          <button type="button" disabled={busy} onClick={() => run("buddy_dismiss_all")}>
            Dismiss all
          </button>
        )}
      </div>
      {crew.length > 0 && (
        <div className="crew-chips" aria-label={`${crew.length} extra companions on the desktop`}>
          <span className="crew-count">{crew.length} on desktop</span>
          {crew.map((buddy) => (
            <span key={buddy.id} className="crew-chip">
              <button
                type="button"
                className="crew-chip-name"
                aria-label={`Open ${characterById(buddy.skin).name}'s chat`}
                title="Open this companion's chat"
                onClick={() => {
                  setError("");
                  void invoke("buddy_request_chat", { id: buddy.id }).catch((err: unknown) => setError(String(err)));
                }}
              >
                {characterById(buddy.skin).name}
              </button>
              <select
                className="crew-provider-select"
                aria-label={`Provider for ${characterById(buddy.skin).name}`}
                title="Which provider answers in this companion's own chat"
                value={providers[buddy.id] ?? ""}
                onChange={(event) => setProvider(buddy.id, event.target.value)}
              >
                {CREW_PROVIDER_OPTIONS.map((option) => (
                  <option key={option.value} value={option.value}>
                    {option.label}
                  </option>
                ))}
              </select>
              <button
                type="button"
                className="crew-chip-x"
                aria-label={`Dismiss ${characterById(buddy.skin).name}`}
                title="Dismiss"
                onClick={() => run("buddy_dismiss", { id: buddy.id })}
              >
                ×
              </button>
            </span>
          ))}
        </div>
      )}
      {error && <p className="set-hint">{error}</p>}
    </fieldset>
  );
}
