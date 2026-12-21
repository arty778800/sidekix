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

export function DesktopCrew({ selected }: { selected: string }) {
  const [crew, setCrew] = useState<BuddyInfo[]>([]);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);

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
              {characterById(buddy.skin).name}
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
