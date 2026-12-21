// 3D WebGL Grok Bot companion figure for the 8 GrokBot 3D Studio mods.
// Mirrors VisiFigure's shared setting store so Settings > Companion > 3D Style updates the
// live desktop companion and any Desktop Crew buddies immediately.

import { useEffect, useRef, useState } from "react";
import { liveLevel } from "../voice";
import type { Character, StateName } from "./registry";
import {
  DEFAULT_GROKBOT_MOD,
  GROKBOT_MODS,
  GROKBOT_MOD_META,
  GrokBot3DRenderer,
  isGrokBotMod,
  isModdableGrokBot,
  renderGrokBot3DSnapshot,
  type GrokBot3DMod,
  type GrokBot3DMood,
  type GrokBotMod,
} from "./grokbot3d/renderer";

export {
  DEFAULT_GROKBOT_MOD,
  GROKBOT_MODS,
  GROKBOT_MOD_META,
  isGrokBotMod,
  isModdableGrokBot,
  renderGrokBot3DSnapshot,
  type GrokBot3DMod,
  type GrokBotMod,
};

/** Must match layout.rs / companion.ts: the window width and where the feet rest in it. */
const WINDOW = 192;
const FOOT = 158;
/** Drawn canvas square in CSS px; sphere bottom sits at footY = 0.83 so it rests cleanly on FOOT. */
const SIZE = 148;
const FOOT_Y = 0.83;

// ---- the 3D mod chosen in Settings, shared with the companion on screen ----
let chosenMod: GrokBotMod = DEFAULT_GROKBOT_MOD;
const modListeners = new Set<(mod: GrokBotMod) => void>();

export function getGrokBotMod(): GrokBotMod {
  return chosenMod;
}

export function setGrokBotMod(name: string | undefined) {
  const next = isGrokBotMod(name) ? name : DEFAULT_GROKBOT_MOD;
  if (next === chosenMod) return;
  chosenMod = next;
  for (const listener of modListeners) listener(next);
}

export function useGrokBotMod(): GrokBotMod {
  const [mod, setMod] = useState<GrokBotMod>(chosenMod);
  useEffect(() => {
    setMod(chosenMod);
    modListeners.add(setMod);
    return () => {
      modListeners.delete(setMod);
    };
  }, []);
  return mod;
}

function toMood(state: StateName, error: boolean, happyUntil: number, now: number): GrokBot3DMood {
  if (error) return "error";
  if (now < happyUntil) return "happy";
  if (state === "listening") return "listening";
  if (state === "thinking") return "thinking";
  if (state === "talking") return "talking";
  return "idle";
}

export function GrokBot3DFigure({
  character,
  mod,
  state,
  running,
  error,
}: {
  character: Character;
  mod: GrokBot3DMod;
  state: StateName;
  running: boolean;
  error: boolean;
}) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const rendererRef = useRef<GrokBot3DRenderer | null>(null);
  const stateRef = useRef<StateName>(state);
  const prevStateRef = useRef<StateName>(state);
  const errorRef = useRef<boolean>(error);
  const modRef = useRef<GrokBot3DMod>(mod);
  const happyUntilRef = useRef<number>(0);
  const isWhite = character.id === "grok-white";

  modRef.current = mod;
  errorRef.current = error;

  // Celebrate briefly when a reply finishes (thinking or talking -> idle).
  useEffect(() => {
    const prev = prevStateRef.current;
    prevStateRef.current = state;
    stateRef.current = state;
    if (state === "idle" && (prev === "thinking" || prev === "talking") && !error) {
      happyUntilRef.current = performance.now() + 2100;
    }
  }, [state, error]);

  // Create WebGL renderer once per mount and dispose cleanly on unmount.
  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const renderer = new GrokBot3DRenderer(canvas);
    if (!renderer.ok) return;
    renderer.resize(SIZE, 2);
    rendererRef.current = renderer;
    return () => {
      renderer.dispose();
      rendererRef.current = null;
    };
  }, []);

  // Animation loop: paused cleanly when hidden / reduced motion (draws one crisp still frame).
  useEffect(() => {
    const renderer = rendererRef.current;
    if (!renderer || !renderer.ok) return;

    let raf = 0;
    let lastTs = performance.now();
    let elapsed = 0;
    let smoothVoice = 0;
    let smoothError = errorRef.current ? 1 : 0;
    let lookX = 0.08;
    let lookY = 0.02;
    let targetLookX = 0.08;
    let targetLookY = 0.02;
    let nextLookAt = lastTs + 2400;
    let nextBlinkAt = lastTs + 2600 + Math.random() * 2400;
    let blinkStart = -1;

    const renderOnce = (now: number, dt: number) => {
      elapsed += dt;
      const mood = toMood(stateRef.current, errorRef.current, happyUntilRef.current, now);

      // Smooth voice loudness when talking.
      const rawVoice = mood === "talking" ? Math.min(1, liveLevel() * 1.45) : 0;
      smoothVoice += (rawVoice - smoothVoice) * Math.min(1, dt * 16);
      const errTarget = errorRef.current ? 1 : 0;
      smoothError += (errTarget - smoothError) * Math.min(1, dt * 10);

      // Natural blinking (~160 ms total close+open).
      let blink = 0;
      if (blinkStart < 0 && now >= nextBlinkAt) {
        blinkStart = now;
        nextBlinkAt = now + 3100 + Math.random() * 2800;
      }
      if (blinkStart >= 0) {
        const bt = (now - blinkStart) / 160;
        if (bt >= 1) {
          blinkStart = -1;
        } else {
          blink = Math.sin(bt * Math.PI);
        }
      }

      // Subtle expressive gaze targets per mood.
      if (mood === "thinking") {
        targetLookX = Math.sin(elapsed * 1.3) * 0.24;
        targetLookY = 0.16 + Math.cos(elapsed * 1.1) * 0.06;
      } else if (mood === "listening") {
        targetLookX = Math.sin(elapsed * 0.9) * 0.10;
        targetLookY = 0.05;
      } else if (mood === "error") {
        targetLookX = Math.sin(elapsed * 22.0) * 0.14;
        targetLookY = -0.06;
      } else if (now >= nextLookAt) {
        targetLookX = (Math.random() - 0.5) * 0.34;
        targetLookY = (Math.random() - 0.45) * 0.16;
        nextLookAt = now + 2200 + Math.random() * 2800;
      }
      lookX += (targetLookX - lookX) * Math.min(1, dt * 5.5);
      lookY += (targetLookY - lookY) * Math.min(1, dt * 5.5);

      renderer.resize(SIZE, 2);
      renderer.draw({
        time: elapsed,
        mod: modRef.current,
        isWhite,
        mood,
        voice: smoothVoice,
        error: smoothError,
        blink,
        lookX,
        lookY,
      });
    };

    if (!running) {
      renderOnce(lastTs, 0);
      return;
    }

    const tick = (now: number) => {
      const dt = Math.min(0.1, Math.max(0, (now - lastTs) / 1000));
      lastTs = now;
      renderOnce(now, dt);
      raf = window.requestAnimationFrame(tick);
    };
    raf = window.requestAnimationFrame(tick);
    return () => {
      window.cancelAnimationFrame(raf);
    };
  }, [running, isWhite, mod]);

  return (
    <canvas
      ref={canvasRef}
      className="char-grokbot3d"
      aria-hidden="true"
      style={{
        width: SIZE,
        height: SIZE,
        left: (WINDOW - SIZE) / 2,
        top: FOOT - FOOT_Y * SIZE,
      }}
    />
  );
}
