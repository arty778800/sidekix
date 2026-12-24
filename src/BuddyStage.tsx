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
import { getCurrentWindow } from "@tauri-apps/api/window";
import { motionFx, setCompanionMotion, setLatched, setLatchHooks, settle, startDrag } from "./companion";
import { setFrameCap } from "./frameCap";
import { CharacterView } from "./characters/CharacterView";
import { useWander } from "./characters/useWander";
import { characterById, CHARACTERS, DEFAULT_CHARACTER, type StateName } from "./characters/registry";
import { setVisiFigure } from "./characters/VisiFigure";
import { setGrokBotColor, setGrokBotMod } from "./characters/GrokBot3DFigure";
import { setCatMuted, setCatShowRig, setCatSounds } from "./components/orb/CatCompanion";
import type { Mood } from "./OrbStage";
import {
  latchAttach,
  latchDetach,
  latchHold,
  latchPreviewOff,
  latchProbe,
  meldPalette,
  setMeldLook,
  type ChainItem,
} from "./latch";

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
  // Full parity: this companion can meld to an app window on its own, like the main Sidekix.
  const [chain, setChain] = useState<ChainItem[]>([]);
  const chainRef = useRef<ChainItem[]>([]);
  const meldTimer = useRef(0);
  const skinRef = useRef<string>(DEFAULT_CHARACTER);
  skinRef.current = skin ?? DEFAULT_CHARACTER;
  const [note, setNote] = useState<{ text: string; key: number } | null>(null);
  const noteTimer = useRef(0);

  const publish = (next: ChainItem[]) => {
    chainRef.current = next;
    setChain(next);
    setLatched(next.length > 0);
    void invoke("buddy_chain_set", {
      chain: next.map((item) => ({ hwnd: item.hwnd, title: item.title, process: item.process, readAt: 0 })),
    }).catch(() => undefined);
  };
  const showNote = (text: string) => {
    window.clearTimeout(noteTimer.current);
    setNote({ text, key: Date.now() });
    noteTimer.current = window.setTimeout(() => setNote(null), 1700);
  };
  const squish = () => {
    const root = document.documentElement;
    root.classList.remove("latch-squish");
    void root.offsetWidth;
    root.classList.add("latch-squish");
    window.setTimeout(() => root.classList.remove("latch-squish"), 720);
  };
  const attachTo = async (hwnd: number, side: "left" | "right", frac: number) => {
    const palette = meldPalette(characterById(skinRef.current).id);
    const head = await latchAttach(hwnd, side, frac, palette);
    squish();
    window.clearTimeout(meldTimer.current);
    meldTimer.current = window.setTimeout(() => setMeldLook(true, head, palette), 300);
  };
  const unmeldLook = () => {
    window.clearTimeout(meldTimer.current);
    setMeldLook(false);
  };
  const unstick = async (fall = true) => {
    unmeldLook();
    await latchDetach().catch(() => undefined);
    publish([]);
    if (fall) void settle();
  };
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
          setCatMuted(settings.muted);
          setCatSounds(settings.catSounds);
          setCatShowRig(settings.catShowRig);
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

  // Same drag -> hover -> drop meld pipeline as the main companion (companion.ts calls these hooks).
  useEffect(() => {
    setLatchHooks({
      start: () => {
        if (!chainRef.current.length) return;
        window.clearTimeout(meldTimer.current);
        setMeldLook(false);
        void latchHold(true).catch(() => undefined);
      },
      hover: () => void latchProbe(true).catch(() => undefined),
      drop: async () => {
        await latchPreviewOff().catch(() => undefined);
        const hit = await latchProbe(false).catch(() => null);
        const current = chainRef.current;
        if (!hit) {
          if (current.length) await unstick(false);
          return false;
        }
        const existing = current.some((item) => item.hwnd === hit.hwnd);
        const fresh: ChainItem = { hwnd: hit.hwnd, title: hit.title, process: hit.process, readAt: 0 };
        const next = existing ? current : hit.add && current.length ? [...current, fresh] : [fresh];
        try {
          await attachTo(hit.hwnd, hit.side, hit.frac);
        } catch {
          if (current.length) await unstick(false);
          return false;
        }
        publish(next);
        if (!existing) showNote(next.length > 1 ? `Added · ${next.length} windows` : "Stuck");
        return true;
      },
    });
    const stops = [
      listen<number>("latch-lost", () => {
        unmeldLook();
        publish([]);
        showNote("Unstuck");
        void settle();
      }),
      listen<number>("latch-gone", (event) => {
        if (chainRef.current.some((item) => item.hwnd === event.payload)) {
          publish(chainRef.current.filter((item) => item.hwnd !== event.payload));
        }
      }),
      listen<{ hwnd: number; title: string; process: string }>("latch-stack-add", (event) => {
        const target = event.payload;
        if (!chainRef.current.length || chainRef.current.some((item) => item.hwnd === target.hwnd)) return;
        const next = [...chainRef.current, { hwnd: target.hwnd, title: target.title, process: target.process, readAt: 0 }];
        publish(next);
        squish();
        showNote(`Stacked · ${next.length} windows`);
      }),
      listen<number>("latch-stack-remove", (event) => {
        if (!chainRef.current.some((item) => item.hwnd === event.payload)) return;
        publish(chainRef.current.filter((item) => item.hwnd !== event.payload));
        showNote("Unstacked");
      }),
      listen<{ hwnd: number; title: string }>("latch-title", (event) => {
        if (chainRef.current.some((item) => item.hwnd === event.payload.hwnd)) {
          publish(chainRef.current.map((item) => (item.hwnd === event.payload.hwnd ? { ...item, title: event.payload.title } : item)));
        }
      }),
      // The chat window's Latch strip (remove, unstick, add) changes the chain: follow it here.
      listen<ChainItem[]>("buddy-chain", (event) => {
        const items = event.payload ?? [];
        const same =
          items.length === chainRef.current.length && items.every((item, i) => item.hwnd === chainRef.current[i]?.hwnd);
        if (same) return;
        chainRef.current = items;
        setChain(items);
        setLatched(items.length > 0);
        if (!items.length) {
          unmeldLook();
          void latchDetach().catch(() => undefined);
          void settle();
        }
      }),
    ];
    void getCurrentWindow();
    return () => {
      setLatchHooks(null);
      stops.forEach((u) => void u.then((stop) => stop()).catch(() => undefined));
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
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
      {chain.length > 0 && (
        <div className="meld-head" aria-hidden="true">
          <div className="meld-blob" />
          <svg className="meld-eyes" viewBox="0 0 40 16" width="34" height="14">
            <path d="M3 13 Q9 2 15 13" />
            <path d="M25 13 Q31 2 37 13" />
          </svg>
        </div>
      )}
      {note && (
        <div key={note.key} className="orb-note" role="status" aria-live="polite">
          {note.text}
        </div>
      )}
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
