// Desktop crew: one extra companion in its own transparent window ("buddy-N").
//
// It draws the same CharacterView as the main companion, with the same size and motion
// settings, and reuses the drag / toss / gravity physics and wandering. It follows what
// Sidekix is doing (listening, thinking, talking, error) through the "crew-mood" event the
// main window sends, so the whole crew reacts together. Right-click opens a small menu:
// Next companion, Open Settings, Dismiss.

import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { emit, listen } from "@tauri-apps/api/event";
import { getSettings } from "./api";
import { beginDragOrClick } from "./drag";
import { motionFx, setCompanionMotion, startDrag } from "./companion";
import { setFrameCap } from "./frameCap";
import { CharacterView } from "./characters/CharacterView";
import { useWander } from "./characters/useWander";
import { characterById, CHARACTERS, DEFAULT_CHARACTER, type StateName } from "./characters/registry";
import { setVisiFigure } from "./characters/VisiFigure";
import { setGrokBotColor, setGrokBotMod } from "./characters/GrokBot3DFigure";
import type { Mood } from "./OrbStage";

interface BuddyInfo {
  id: string;
  skin: string;
}

const REDUCED_MOTION = "(prefers-reduced-motion: reduce)";
const IDLE_FPS = 20;
const DEEP_IDLE_AFTER_MS = 120_000;
const DEEP_IDLE_FPS = 15;

function useReducedMotion() {
  const [reduce, setReduce] = useState(() => window.matchMedia(REDUCED_MOTION).matches);
  useEffect(() => {
    const media = window.matchMedia(REDUCED_MOTION);
    const update = () => setReduce(media.matches);
    update();
    media.addEventListener("change", update);
    return () => media.removeEventListener("change", update);
  }, []);
  return reduce;
}

function applyScale(percent: number | undefined) {
  const scale = Math.min(200, Math.max(50, percent || 100)) / 100;
  document.documentElement.style.setProperty("--companion-scale", String(scale));
}

function characterState(mood: Mood, wandering: StateName): StateName {
  if (mood === "listening" || mood === "thinking" || mood === "talking") return mood;
  if (mood === "error") return "idle";
  return wandering;
}

export function BuddyStage() {
  const [skin, setSkin] = useState<string | null>(null);
  const [mood, setMood] = useState<Mood>("idle");
  const [away, setAway] = useState(false);
  const [menu, setMenu] = useState(false);
  const [poke, setPoke] = useState(0);
  const reduce = useReducedMotion();
  const character = characterById(skin ?? DEFAULT_CHARACTER);
  const activeAt = useRef(performance.now());

  // Own skin, settings, and the mood Sidekix is in right now.
  useEffect(() => {
    void invoke<BuddyInfo | null>("buddy_self")
      .then((info) => setSkin(info?.skin ?? DEFAULT_CHARACTER))
      .catch(() => setSkin(DEFAULT_CHARACTER));
    // Same slot placement as the main companion's collapsed window (arrange.rs): without it the
    // slot sits at the default 6 px, which clips big companions at the top and lifts them off the taskbar.
    const loadLayout = () =>
      invoke<{ zoom: number; slotTop: number }>("buddy_layout")
        .then((l) => {
          const root = document.documentElement.style;
          root.setProperty("--companion-scale", String(l.zoom));
          root.setProperty("--lay-slot-top", `${l.slotTop}px`);
        })
        .catch(() => undefined);
    void loadLayout();
    const loadSettings = () =>
      getSettings()
        .then((settings) => {
          setCompanionMotion(settings.companionMotion !== false);
          applyScale(settings.companionScale);
          setVisiFigure(settings.visiFigure);
          setGrokBotMod(settings.grokbotMod);
          setGrokBotColor(settings.grokbotColor);
        })
        .catch(() => undefined);
    void loadSettings();
    void emit("crew-hello", null).catch(() => undefined);
    const unlisteners = [
      listen<string>("buddy-skin", (event) => setSkin(event.payload)),
      listen<Mood>("crew-mood", (event) => setMood(event.payload)),
      listen("crew-settings", () => {
        void loadSettings();
        void loadLayout();
      }),
      listen<string>("presence", (event) => setAway(event.payload === "out")),
    ];
    return () => {
      unlisteners.forEach((u) => void u.then((stop) => stop()).catch(() => undefined));
    };
  }, []);

  const wander = useWander({
    enabled: !reduce && !!character.states.walking,
    busy: mood !== "idle" || away || menu,
    poke,
  });

  // Frame pacing like the main companion: slower when quiet, held while hidden or away.
  useEffect(() => {
    const tick = () => {
      const now = performance.now();
      if (mood !== "idle" || motionFx.moving) activeAt.current = now;
      if (away || document.hidden || reduce) setFrameCap("hold");
      else if (mood !== "idle" || now - activeAt.current < 1500) setFrameCap(0);
      else if (now - activeAt.current > DEEP_IDLE_AFTER_MS) setFrameCap(DEEP_IDLE_FPS);
      else setFrameCap(IDLE_FPS);
    };
    tick();
    const timer = window.setInterval(tick, 250);
    return () => {
      window.clearInterval(timer);
      setFrameCap(0);
    };
  }, [mood, away, reduce]);

  // Close the menu when the window loses focus.
  useEffect(() => {
    if (!menu) return;
    const close = () => setMenu(false);
    window.addEventListener("blur", close);
    return () => window.removeEventListener("blur", close);
  }, [menu]);

  const nextSkin = () => {
    const ids = CHARACTERS.map((c) => c.id);
    const at = ids.indexOf(character.id);
    const next = ids[(at + 1) % ids.length] ?? DEFAULT_CHARACTER;
    setSkin(next);
    setMenu(false);
    void invoke("buddy_set_skin", { id: null, skin: next }).catch(() => undefined);
  };

  if (skin === null) return null;

  return (
    <div className={`app is-companion buddy-app${away ? " is-away" : ""}`}>
      <div className="orb-slot">
        <div className="orb-visual">
          <CharacterView
            character={character}
            state={characterState(mood, wander.state)}
            facing={wander.facing}
            paused={away}
            reduced={reduce}
            error={mood === "error"}
          />
        </div>
        <button
          type="button"
          className="orb-hit"
          aria-label={character.name}
          title={`${character.name} · click to chat · right-click for options`}
          onPointerEnter={() => setPoke((value) => value + 1)}
          onPointerDown={(event) => {
            if (menu) setMenu(false);
            beginDragOrClick(
              event,
              () => void invoke("buddy_toggle_chat").catch(() => undefined),
              () => startDrag(),
            );
          }}
          onContextMenu={(event) => {
            event.preventDefault();
            setMenu((open) => !open);
          }}
          onKeyDown={(event) => {
            if (event.key === "ContextMenu" || (event.shiftKey && event.key === "F10")) {
              event.preventDefault();
              setMenu((open) => !open);
            }
          }}
        />
      </div>
      {menu && (
        <div className="buddy-menu" role="menu" aria-label={`${character.name} options`}>
          <button type="button" role="menuitem" onClick={nextSkin}>
            Next companion
          </button>
          <button
            type="button"
            role="menuitem"
            onClick={() => {
              setMenu(false);
              void invoke("buddy_open_settings").catch(() => undefined);
            }}
          >
            Open Settings
          </button>
          <button type="button" role="menuitem" onClick={() => void invoke("buddy_dismiss", { id: null }).catch(() => undefined)}>
            Dismiss
          </button>
        </div>
      )}
    </div>
  );
}
