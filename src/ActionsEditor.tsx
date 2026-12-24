// Settings > Actions & Shortcuts (v0.8.20). One list of everything Sidekix can do, from the action
// registry (src/actions.json via src/abilities.ts). Each row shows the action, its shortcut, and an
// on/off switch: for the quick buttons or the dropdown, or for the feature itself on rows that are
// settings (Right Shift talk, circle to ask...). A search box filters the list; rows are grouped by category.
//
// Click a shortcut, press the new keys, and it is saved right away; Rust re-registers the global
// shortcuts on every save, so no restart is needed (v0.8.6).
//
// v0.8.15 behaviour is kept:
//  - Recording takes whatever you press: a single key (F-keys, letters, numbers, punctuation, numpad,
//    media, navigation), a combination of Ctrl/Alt/Shift/Win plus a key, or a modifier key on its own
//    (press and release Right Ctrl / Left Alt / Right Shift...). Esc cancels.
//  - A key that another row already uses, or one that would stop working normally, only shows a warning.
//  - Every row has a reset arrow (back to the default) and a clear button (no shortcut).
//  - If Windows will not register a chord, the row says so and why; every record, key, save and
//    registration result is also written to ptt.log in Sidekix's data folder.
//  - While a row records, Rust pauses every global shortcut and the keyboard hook (v0.8.13), so pressing
//    a combination that is already bound is captured here instead of running it.
//  - Right Shift as the talk key (and any other bare modifier) goes through the keyboard hook in Rust.

import { useEffect, useMemo, useRef, useState } from "react";
import { HugeiconsIcon } from "@hugeicons/react";
import { ArrowTurnBackwardIcon, Cancel01Icon, Search01Icon } from "@hugeicons/core-free-icons";
import OrbSwitch from "@/components/orb/OrbSwitch";
import {
  bareNameFromCode,
  chordFor,
  chordFromEvent,
  hasShowSwitch,
  isModifierCode,
  isShown,
  normalizeChord,
  isMacOS, prettyChord, prettyShortcutText,
  searchAbilities,
  withChord,
  withShown,
  type Ability,
} from "./abilities";
import { errorText, getSettings, hotkeyFailures, hotkeysResume, hotkeysSuspend, orbLog, saveSettings, type HotkeyFailure, type Settings } from "./api";

interface ActionsEditorProps {
  /** The whole registry. Rows with `listed: false` stay out of this list. */
  abilities: Ability[];
  settings: Settings;
  /** Called with the saved settings after a change is written. */
  onChange: (settings: Settings) => void;
}

function modifierPreview(event: KeyboardEvent): string {
  const mods: string[] = [];
  if (event.ctrlKey) mods.push("Ctrl");
  if (event.altKey) mods.push("Alt");
  if (event.shiftKey) mods.push("Shift");
  if (event.metaKey) mods.push("Win");
  return mods.length ? `${mods.join("+")}+…` : "Press keys…";
}

/** Warnings only: nothing here ever blocks a binding. */
function warningFor(chord: string): string {
  if (/^(left|right) (ctrl|alt|shift|win)$/i.test(chord)) {
    return /alt|win/i.test(chord)
      ? `${chord} fires when you tap it on its own. Windows still sees the tap too (Alt can focus a menu, Win opens Start).`
      : `${chord} fires when you tap it on its own, with no other key in between.`;
  }
  if (!/\+/.test(chord) && !/^F\d+$/.test(chord)) {
    return `${prettyChord(chord)} on its own is a global shortcut now, so it stops doing its normal job in other apps while Sidekix runs.`;
  }
  return "";
}

export function ActionsEditor({ abilities, settings, onChange }: ActionsEditorProps) {
  const [recording, setRecording] = useState<string | null>(null);
  const [preview, setPreview] = useState("Press keys…");
  const [note, setNote] = useState("");
  const [error, setError] = useState("");
  const [failed, setFailed] = useState<HotkeyFailure[]>([]);
  const [query, setQuery] = useState("");
  const rows = useMemo(() => abilities.filter((ability) => ability.listed !== false), [abilities]);
  const settingsRef = useRef(settings);
  settingsRef.current = settings;
  const rowsRef = useRef(rows);
  rowsRef.current = rows;
  /** When recording last ended, so the key-up of the bound key can't click the button again. */
  const stoppedAt = useRef(0);

  useEffect(() => {
    void hotkeyFailures().then(setFailed).catch(() => undefined);
  }, []);

  /** Save a change. It is applied to freshly loaded settings, so a concurrent change (panel size,
   *  companion size) isn't overwritten. */
  async function commit(change: (latest: Settings) => Settings, message: string, label: string, chord?: string) {
    setError("");
    setNote("");
    orbLog(`rebind save: ${label} -> ${chord ?? "(settings)"}`);
    try {
      const latest = await getSettings();
      const saved = await saveSettings(change(latest));
      onChange(saved);
      // The save re-registered the shortcuts live. Say so if Windows refused one.
      const refused = await hotkeyFailures().catch(() => [] as HotkeyFailure[]);
      setFailed(refused);
      const bad = chord ? refused.find((item) => normalizeChord(item.chord) === normalizeChord(chord)) : undefined;
      if (bad) {
        orbLog(`rebind result: ${label} -> ${chord} saved but NOT registered (${bad.reason})`);
        setError(`${prettyChord(chord ?? bad.chord)} is saved, but Windows would not register it: ${bad.reason}. Another app may already use it. Pick a different key.`);
      } else {
        orbLog(`rebind result: ${label} -> ${chord ?? "(settings)"} saved and registered`);
        setNote(message);
      }
    } catch (err) {
      orbLog(`rebind result: ${label} -> ${chord ?? "(settings)"} save FAILED (${errorText(err)})`);
      setError(`Could not save: ${errorText(err)}`);
    }
  }

  function setChord(ability: Ability, chord: string) {
    const said = chord ? `Saved. "${ability.label}" is now ${prettyChord(chord)}.` : `Saved. "${ability.label}" has no global shortcut.`;
    return commit((latest) => withChord(ability, latest, chord), said, ability.id, chord);
  }

  function setShown(ability: Ability, on: boolean) {
    const where = ability.quick !== undefined ? "the quick buttons" : "the menu after a snip or capture";
    return commit(
      (latest) => withShown(ability, latest, on),
      on ? `Saved. "${ability.label}" shows in ${where}.` : `Saved. "${ability.label}" is hidden from ${where}.`,
      `${ability.id} show`,
    );
  }

  function setFeature(ability: Ability, on: boolean) {
    const key = ability.setting ?? "";
    return commit(
      (latest) => ({ ...latest, [key]: on }) as Settings,
      `Saved. ${ability.label}: ${on ? "on" : "off"}.`,
      `${ability.id} ${on ? "on" : "off"}`,
    );
  }

  /** The other rows that use this chord (a warning, never a block). */
  function ownersOf(chord: string, except: string): Ability[] {
    const wanted = normalizeChord(chord);
    return rowsRef.current.filter((row) => row.id !== except && normalizeChord(chordFor(row, settingsRef.current)) === wanted);
  }

  /** Warnings to show after a chord is saved. */
  function warnings(chord: string, except: string): string {
    const parts: string[] = [];
    const owners = ownersOf(chord, except);
    if (owners.length) parts.push(`${prettyChord(chord)} is also used by ${owners.map((o) => `"${o.label}"`).join(", ")}; only one of them will win.`);
    const extra = warningFor(chord);
    if (extra) parts.push(extra);
    return parts.join(" ");
  }

  async function finish(ability: Ability, chord: string) {
    const warn = warnings(chord, ability.id);
    await setChord(ability, chord);
    if (warn) setNote((prev) => (prev ? `${prev} ${warn}` : warn));
  }

  useEffect(() => {
    if (!recording) return;
    setPreview("Press keys…");
    const ability = rowsRef.current.find((row) => row.id === recording);
    orbLog(`record start: ${recording} (window focused: ${document.hasFocus()})`);
    // Pause the global shortcuts while keys are being recorded, bring them back afterwards.
    void hotkeysSuspend()
      .then(() => orbLog("record: global shortcuts paused"))
      .catch((err) => {
        orbLog(`record: could not pause shortcuts (${errorText(err)})`);
        setNote("Could not pause the global shortcuts; a key that is already bound may run instead of being recorded.");
      });
    const stop = () => {
      stoppedAt.current = Date.now();
      setRecording(null);
    };
    /** A modifier pressed and released on its own is a candidate bare-key binding. */
    let solo: string | null = null;
    let sawKey = false;

    const bindBare = (name: string) => {
      stop();
      if (ability) void finish(ability, name);
    };

    const onKey = (event: KeyboardEvent) => {
      event.preventDefault();
      event.stopPropagation();
      if (event.repeat) return;
      orbLog(`record key down: code=${event.code} key=${JSON.stringify(event.key)} ctrl=${event.ctrlKey} alt=${event.altKey} shift=${event.shiftKey} meta=${event.metaKey}`);
      if (event.code === "Escape" && !event.ctrlKey && !event.altKey && !event.shiftKey && !event.metaKey) {
        orbLog("record: cancelled with Esc");
        stop();
        return;
      }
      if (isModifierCode(event.code)) {
        // Only a modifier so far: a lone one that is released again is bound as that key.
        solo = sawKey ? null : event.code;
        sawKey = true;
        setPreview(modifierPreview(event));
        return;
      }
      solo = null;
      sawKey = true;
      const chord = chordFromEvent(event);
      if (!chord) {
        const what = event.code ? `${event.key || event.code} (${event.code})` : event.key;
        orbLog(`record: key has no shortcut name: ${what}`);
        setNote("");
        setError(`That key (${what}) can't be a global shortcut: Windows' shortcut API has no name for it. Press a different key, or Esc to cancel.`);
        return;
      }
      if (!ability) return;
      orbLog(`record: captured ${chord}`);
      stop();
      void finish(ability, chord);
    };
    const onKeyUp = (event: KeyboardEvent) => {
      event.preventDefault();
      event.stopPropagation();
      const none = !event.ctrlKey && !event.altKey && !event.shiftKey && !event.metaKey;
      if (!isModifierCode(event.code)) {
        if (none) sawKey = false;
        return;
      }
      if (solo === event.code) {
        const name = bareNameFromCode(event.code);
        orbLog(`record: captured bare key ${name}`);
        solo = null;
        sawKey = false;
        if (name) bindBare(name);
        return;
      }
      if (none) sawKey = false;
      setPreview(modifierPreview(event));
    };
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("keyup", onKeyUp, true);
    return () => {
      window.removeEventListener("keydown", onKey, true);
      window.removeEventListener("keyup", onKeyUp, true);
      void hotkeysResume()
        .then(() => orbLog("record: global shortcuts resumed"))
        .catch((err) => orbLog(`record: could not resume shortcuts (${errorText(err)})`));
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [recording]);

  // Conflicts: the same chord on two rows.
  const byChord = new Map<string, string[]>();
  for (const ability of rows) {
    if (ability.setting) continue;
    const chord = chordFor(ability, settings);
    if (!chord) continue;
    const key = normalizeChord(chord);
    byChord.set(key, [...(byChord.get(key) ?? []), ability.label]);
  }

  const changed =
    Object.keys(settings.abilityHotkeys ?? {}).length > 0 ||
    Object.keys(settings.actionShow ?? {}).length > 0 ||
    settings.pttRightShift === false;

  function resetAll() {
    void commit(
      (latest) => ({ ...latest, abilityHotkeys: {}, actionShow: {}, pttRightShift: true }),
      "All shortcuts and quick-button switches are back to their defaults.",
      "reset-all",
    );
  }

  function startRecording(id: string, isRecording: boolean) {
    // The key-up of the key that was just bound would otherwise "click" this button again.
    if (!isRecording && Date.now() - stoppedAt.current < 400) return;
    setNote("");
    setError("");
    setRecording(isRecording ? null : id);
  }

  // Search, then group by category in the order the registry lists them.
  const shown = useMemo(() => searchAbilities(rows, query), [rows, query]);
  const groups = useMemo(() => {
    const byCategory = new Map<string, Ability[]>();
    for (const ability of shown) byCategory.set(ability.category, [...(byCategory.get(ability.category) ?? []), ability]);
    return [...byCategory.entries()];
  }, [shown]);

  function switchFor(ability: Ability) {
    if (ability.setting) {
      const stored = (settings as unknown as Record<string, unknown>)[ability.setting];
      const on = typeof stored === "boolean" ? stored : ability.settingDefault === true;
      return { on, title: `${ability.label}: ${on ? "on" : "off"}`, change: (next: boolean) => void setFeature(ability, next) };
    }
    if (hasShowSwitch(ability)) {
      const on = isShown(ability, settings);
      const where = ability.quick !== undefined ? "quick button in the chat panel" : "choice in the menu after a snip or capture";
      return { on, title: `${on ? "Shown" : "Hidden"} as a ${where}`, change: (next: boolean) => void setShown(ability, next) };
    }
    return null;
  }

  return (
    <div className="set-card shortcuts-editor actions-editor">
      <div className="actions-search">
        <HugeiconsIcon icon={Search01Icon} size={16} />
        <input
          type="text"
          value={query}
          placeholder="Search actions…"
          aria-label="Search actions"
          spellCheck={false}
          autoComplete="off"
          onChange={(event) => setQuery(event.target.value)}
        />
        {query && (
          <button type="button" className="shortcut-reset orb-plain" aria-label="Clear the search" onClick={() => setQuery("")}>
            <HugeiconsIcon icon={Cancel01Icon} size={14} />
          </button>
        )}
      </div>
      <div className="shortcut-rows" role="list">
        {groups.length === 0 && <p className="set-hint">No action matches “{query}”.</p>}
        {groups.map(([category, items]) => (
          <div key={category} className="actions-group" role="group" aria-label={category}>
            <h3 className="actions-group-title">{category}</h3>
            {items.map((ability) => {
              const isGesture = !!ability.setting;
              const chord = isGesture ? "" : chordFor(ability, settings);
              const conflict = chord ? (byChord.get(normalizeChord(chord)) ?? []) : [];
              const refused = chord ? failed.find((item) => normalizeChord(item.chord) === normalizeChord(chord)) : undefined;
              const isRecording = recording === ability.id;
              const isDefault = normalizeChord(chord) === normalizeChord(ability.defaultChord);
              const toggle = switchFor(ability);
              return (
                <div key={ability.id} className={`shortcut-row action-row${isRecording ? " is-recording" : ""}`} role="listitem">
                  <span className="shortcut-icon" aria-hidden="true">
                    <HugeiconsIcon icon={ability.icon} size={16} />
                  </span>
                  <span className="shortcut-name">
                    {ability.label}
                    {ability.note && <span className="set-hint">{prettyShortcutText(ability.note)}</span>}
                    {conflict.length > 1 && (
                      <span className="shortcut-conflict" role="alert">
                        Also used by {conflict.filter((label) => label !== ability.label).join(", ")}
                      </span>
                    )}
                    {refused && (
                      <span className="shortcut-conflict" role="alert">
                        Not active: {isMacOS() ? "macOS" : "Windows"} would not register it ({refused.reason})
                      </span>
                    )}
                  </span>
                  {isGesture ? (
                    <span className="shortcut-key shortcut-fixed">
                      <kbd className="kbd">{prettyShortcutText(ability.gesture ?? "")}</kbd>
                    </span>
                  ) : (
                    <button
                      type="button"
                      className={`shortcut-key orb-plain${isRecording ? " is-recording" : ""}${conflict.length > 1 || refused ? " has-conflict" : ""}`}
                      aria-label={`Change the shortcut for ${ability.label}`}
                      onClick={() => startRecording(ability.id, isRecording)}
                    >
                      {isRecording ? preview : chord ? <kbd className="kbd">{prettyChord(chord)}</kbd> : <span className="shortcut-none">Not set</span>}
                    </button>
                  )}
                  <span className="action-switch" title={toggle?.title}>
                    {toggle && (
                      <OrbSwitch
                        checked={toggle.on}
                        onChange={toggle.change}
                        ariaLabel={toggle.title}
                        width={38}
                        height={22}
                        radius={11}
                        trackColor="rgba(244, 241, 234, 0.16)"
                        trackOnColor="#3ee0c8"
                        thumbColor="#f4f1ea"
                        thumbOnColor="#10231f"
                      />
                    )}
                  </span>
                  {isGesture ? (
                    <>
                      <span />
                      <span />
                    </>
                  ) : (
                    <>
                      <button
                        type="button"
                        className="shortcut-reset orb-plain"
                        title={ability.defaultChord ? `Reset to ${prettyChord(ability.defaultChord)}` : "Reset (no shortcut)"}
                        aria-label={`Reset ${ability.label} to default`}
                        disabled={isDefault}
                        onClick={() => void setChord(ability, ability.defaultChord)}
                      >
                        <HugeiconsIcon icon={ArrowTurnBackwardIcon} size={14} />
                      </button>
                      <button
                        type="button"
                        className="shortcut-reset orb-plain"
                        title="Clear this shortcut"
                        aria-label={`Clear the shortcut for ${ability.label}`}
                        disabled={!chord}
                        onClick={() => void setChord(ability, "")}
                      >
                        <HugeiconsIcon icon={Cancel01Icon} size={14} />
                      </button>
                    </>
                  )}
                </div>
              );
            })}
          </div>
        ))}
      </div>
      <div className="set-inline-actions">
        <button type="button" disabled={!changed} onClick={resetAll}>
          Reset all to defaults
        </button>
      </div>
      <p className="set-hint">
        Click a shortcut, then press any key you want: one key, a combination, or a modifier key on its own (press and release it). Esc
        cancels. The arrow puts a row back to its default and the cross clears it. The switch turns an action into a quick button in the
        chat panel or a choice in the menu after a snip or capture (on rows that are settings, it turns the feature on or off). Changes apply right away.
      </p>
      {(note || error) && (
        <p className={error ? "error" : "status"} aria-live="polite">
          {error || note}
        </p>
      )}
    </div>
  );
}
