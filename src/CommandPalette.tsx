// v0.8.6: command palette. Ctrl+K while the panel is focused, or the global palette hotkey.
// Lists the ability registry (src/abilities.ts) with fuzzy search; each row shows its hotkey.
// No animation loop: it only renders while open, with one short CSS ease-out entrance.

import { useEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { HugeiconsIcon } from "@hugeicons/react";
import { Search01Icon } from "@hugeicons/core-free-icons";
import { chordFor, searchAbilities, type Ability, prettyChord, prettyShortcutText } from "./abilities";
import type { Settings } from "./api";

interface CommandPaletteProps {
  open: boolean;
  abilities: Ability[];
  settings: Settings | null;
  onClose: () => void;
}

export function CommandPalette({ open, abilities, settings, onClose }: CommandPaletteProps) {
  const [query, setQuery] = useState("");
  const [active, setActive] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLUListElement>(null);

  const results = useMemo(() => searchAbilities(abilities, query), [abilities, query]);

  useEffect(() => {
    if (!open) return;
    setQuery("");
    setActive(0);
    const timer = window.setTimeout(() => inputRef.current?.focus(), 20);
    return () => window.clearTimeout(timer);
  }, [open]);

  useEffect(() => {
    setActive(0);
  }, [query]);

  useEffect(() => {
    const item = listRef.current?.querySelector<HTMLElement>(`[data-index="${active}"]`);
    item?.scrollIntoView({ block: "nearest" });
  }, [active]);

  if (!open) return null;

  function run(ability: Ability | undefined) {
    if (!ability) return;
    onClose();
    window.setTimeout(() => void ability.run(), 0);
  }

  function onKeyDown(event: KeyboardEvent) {
    if (event.key === "ArrowDown") {
      event.preventDefault();
      setActive((i) => (results.length ? (i + 1) % results.length : 0));
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      setActive((i) => (results.length ? (i - 1 + results.length) % results.length : 0));
    } else if (event.key === "Enter") {
      event.preventDefault();
      run(results[active]);
    } else if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      onClose();
    }
  }

  return (
    <div
      className="cmdk-layer"
      onPointerDown={(event) => {
        if (event.target === event.currentTarget) onClose();
      }}
    >
      <div className="cmdk" role="dialog" aria-modal="true" aria-label="Command palette" onKeyDown={onKeyDown}>
        <div className="cmdk-input-row">
          <HugeiconsIcon icon={Search01Icon} size={16} />
          <input
            ref={inputRef}
            className="cmdk-input"
            type="text"
            role="combobox"
            aria-expanded="true"
            aria-controls="cmdk-list"
            aria-activedescendant={results[active] ? `cmdk-${results[active].id}` : undefined}
            placeholder="Type a command or search abilities…"
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            autoComplete="off"
            spellCheck={false}
          />
          <kbd className="kbd">Esc</kbd>
        </div>
        <ul className="cmdk-list" id="cmdk-list" role="listbox" ref={listRef} aria-label="Abilities">
          {results.length === 0 && <li className="cmdk-empty">No matching ability.</li>}
          {results.map((ability, index) => {
            const chord = prettyChord(chordFor(ability, settings)) || prettyShortcutText(ability.gesture || ability.note || "");
            return (
              <li
                key={ability.id}
                id={`cmdk-${ability.id}`}
                data-index={index}
                role="option"
                aria-selected={index === active}
                className={`cmdk-item${index === active ? " is-active" : ""}`}
                onPointerMove={() => setActive(index)}
                onClick={() => run(ability)}
              >
                <span className="cmdk-icon" aria-hidden="true">
                  <HugeiconsIcon icon={ability.icon} size={16} />
                </span>
                <span className="cmdk-label">{ability.label}</span>
                <span className="cmdk-group">{ability.group}</span>
                {chord && <kbd className="kbd">{chord}</kbd>}
              </li>
            );
          })}
        </ul>
        <div className="cmdk-foot">
          <span>↑↓ move</span>
          <span>Enter run</span>
          <span>Esc close</span>
        </div>
      </div>
    </div>
  );
}
