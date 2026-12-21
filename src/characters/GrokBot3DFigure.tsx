// 3D WebGL Grok Bot companion driven directly by @bible-strong/avatar-core!
// Keeps 100% of OG Grok Bot's whimsical personality (look-around, blink, 360-degree spins,
// squash-and-stretch, and state expressions) AND supports any custom base color.

import { useEffect, useId, useRef, useState } from "react";
import {
  advanceEngine,
  characterOf,
  createAvatarEngine,
  engineFrame,
  renderCharacterFrame,
  resolveStateName,
  seedOfName,
  setEngineState,
  type AvatarEngine,
} from "@bible-strong/avatar-core";
import { liveLevel } from "../voice";
import { entryFor, type Character, type StateName } from "./registry";
import {
  DEFAULT_GROKBOT_COLOR,
  DEFAULT_GROKBOT_MOD,
  GROKBOT_COLOR_PRESETS,
  GROKBOT_MODS,
  GROKBOT_MOD_META,
  GrokBot3DRenderer,
  HIDDEN_GROKBOT_IDS,
  hexToHsl,
  hslToHex,
  isGrokBotMod,
  isLightColor,
  isModdableGrokBot,
  normalizeGrokBotColor,
  renderGrokBot3DSnapshot,
  type GrokBot3DMod,
  type GrokBotMod,
} from "./grokbot3d/renderer";

export {
  DEFAULT_GROKBOT_COLOR,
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
  type GrokBot3DMod,
  type GrokBotMod,
};

/** Must match layout.rs / companion.ts: the window width and where the feet rest in it. */
const WINDOW = 192;
const FOOT = 158;
/** 156 px WebGL canvas with R = 0.6154 => exact 96.0 px sphere diameter resting flush on FOOT = 158. */
const SIZE = 156;
const FOOT_Y = 0.8277;
const SPHERE_R = 0.6154;
/** 120 px SVG (viewBox -150..150, R=120 => 96.0 px diameter) aligned 1:1 with WebGL sphere center (78.0, 81.12). */
const SVG_SIZE = 120;
const SVG_LEFT = 18.0;
const SVG_TOP = 21.12;

const AVATAR_STATE: Record<StateName, string> = {
  startup: "waking",
  idle: "idle",
  listening: "listening",
  thinking: "thinking",
  talking: "streaming",
  walking: "idle",
  sitting: "idle",
};

// ---- live 3D mod & base color chosen in Settings, shared across main companion + Desktop Crew ----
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

let chosenColor: string = DEFAULT_GROKBOT_COLOR;
const colorListeners = new Set<(hex: string) => void>();

export function getGrokBotColor(): string {
  return chosenColor;
}

export function setGrokBotColor(hex: string | undefined) {
  const next = normalizeGrokBotColor(hex);
  if (next === chosenColor) return;
  chosenColor = next;
  for (const listener of colorListeners) listener(next);
}

export function useGrokBotColor(): string {
  const [color, setColor] = useState<string>(chosenColor);
  useEffect(() => {
    setColor(chosenColor);
    colorListeners.add(setColor);
    return () => {
      colorListeners.delete(setColor);
    };
  }, []);
  return color;
}

function eyeStyleFor(mod: GrokBot3DMod, isLight: boolean): { fill: string; filter?: string; neonRing?: boolean } {
  if (mod === "hologram") {
    return { fill: isLight ? "#063a52" : "#d4fcff", filter: "drop-shadow(0 0 3px rgba(45, 240, 255, 0.72))" };
  }
  if (mod === "neon") {
    return {
      fill: isLight ? "#111318" : "#ffffff",
      filter: isLight ? undefined : "drop-shadow(0 0 2.5px rgba(255, 255, 255, 0.55))",
      neonRing: true,
    };
  }
  if (mod === "glass") {
    return {
      fill: isLight ? "#111318" : "#ffffff",
      filter: isLight ? "drop-shadow(0 1px 2px rgba(0, 0, 0, 0.25))" : "drop-shadow(0 0 3px rgba(130, 210, 255, 0.55))",
    };
  }
  if (mod === "disco") {
    return {
      fill: isLight ? "#0d0e14" : "#ffffff",
      filter: isLight ? "drop-shadow(0 0 2px rgba(255, 255, 255, 0.85))" : "drop-shadow(0 0 2.5px rgba(0, 0, 0, 0.88))",
    };
  }
  return { fill: isLight ? "#111318" : "#ffffff" };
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
  const clipId = useId();
  const baseColor = useGrokBotColor();
  const isLight = isLightColor(baseColor);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const rendererRef = useRef<GrokBot3DRenderer | null>(null);
  const engineRef = useRef<AvatarEngine | null>(null);
  const charDefRef = useRef<ReturnType<typeof characterOf> | null>(null);
  const bodyGroupRef = useRef<SVGGElement>(null);
  const clipPathRef = useRef<SVGPathElement>(null);
  const leftEyeRef = useRef<SVGPathElement>(null);
  const rightEyeRef = useRef<SVGPathElement>(null);
  const neonEyeRingRef = useRef<SVGPathElement>(null);
  const prevStateRef = useRef<StateName>(state);
  const errorRef = useRef<boolean>(error);
  const modRef = useRef<GrokBot3DMod>(mod);
  const colorRef = useRef<string>(baseColor);

  modRef.current = mod;
  errorRef.current = error;
  colorRef.current = baseColor;

  const targetState = (s: StateName, failed: boolean, before: StateName) => {
    if (failed) return "failed";
    if (s === "idle" && (before === "thinking" || before === "talking")) return "finished";
    return entryFor(character, s).avatarState ?? AVATAR_STATE[s];
  };

  // Create real AvatarEngine + WebGL renderer once per character mount.
  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas || !character.avatarData) return;
    const chDef = characterOf(character.avatarData as never);
    const eng = createAvatarEngine({ seed: seedOfName(chDef.name ?? character.id) });
    const first = resolveStateName(targetState(state, error, state));
    setEngineState(eng, first);
    charDefRef.current = chDef;
    engineRef.current = eng;
    prevStateRef.current = state;

    const renderer = new GrokBot3DRenderer(canvas);
    if (renderer.ok) {
      renderer.resize(SIZE, 2);
      rendererRef.current = renderer;
    }
    return () => {
      renderer.dispose();
      rendererRef.current = null;
      engineRef.current = null;
      charDefRef.current = null;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [character.id]);

  // Follow Sidekix state changes identically to AvatarFigure.
  useEffect(() => {
    const eng = engineRef.current;
    if (!eng) return;
    const before = prevStateRef.current;
    prevStateRef.current = state;
    const next = resolveStateName(targetState(state, error, before));
    setEngineState(eng, next);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [state, error]);

  // Drive both WebGL 3D orb and real AvatarEngine SVG eyes in 1:1 lockstep.
  useEffect(() => {
    const renderer = rendererRef.current;
    const eng = engineRef.current;
    const chDef = charDefRef.current;
    if (!renderer || !renderer.ok || !eng || !chDef) return;

    let raf = 0;
    let lastTs = performance.now();
    let elapsed = 0;
    let smoothVoice = 0;
    let smoothError = errorRef.current ? 1 : 0;

    const renderOnce = (dt: number) => {
      elapsed += dt;
      if (dt > 0) advanceEngine(eng, dt);
      const ef = engineFrame(eng);
      const rf = renderCharacterFrame(chDef, ef);

      const rawVoice = state === "talking" ? Math.min(1, liveLevel() * 1.4) : 0;
      smoothVoice += (rawVoice - smoothVoice) * Math.min(1, Math.max(dt, 0.016) * 16);
      const errTarget = errorRef.current ? 1 : 0;
      smoothError += (errTarget - smoothError) * Math.min(1, Math.max(dt, 0.016) * 10);

      const [a, b, c, d, tx, ty] = rf.transform;
      const offsetX = (tx / 120) * SPHERE_R;
      const offsetY = -(ty / 120) * SPHERE_R;

      renderer.resize(SIZE, 2);
      renderer.draw({
        time: elapsed,
        mod: modRef.current,
        baseColor: colorRef.current,
        offsetX,
        offsetY,
        scaleX: a,
        scaleY: d,
        rotX: ef.rotation[0] ?? 0,
        rotY: ef.rotation[1] ?? 0,
        rotZ: ef.rotation[2] ?? 0,
        voice: smoothVoice,
        error: smoothError,
        drawEyes: false,
      });

      if (bodyGroupRef.current) {
        bodyGroupRef.current.setAttribute("transform", `matrix(${a} ${b} ${c} ${d} ${tx} ${ty})`);
      }
      if (clipPathRef.current) {
        clipPathRef.current.setAttribute("d", rf.geometry.headPath);
      }
      if (leftEyeRef.current) {
        leftEyeRef.current.setAttribute("d", rf.geometry.leftVisible ? rf.geometry.leftPath : "");
      }
      if (rightEyeRef.current) {
        const rPath = rf.geometry.rightVisible ? rf.geometry.rightPath : "";
        rightEyeRef.current.setAttribute("d", rPath);
        if (neonEyeRingRef.current) {
          neonEyeRingRef.current.setAttribute("d", rPath);
        }
      }
    };

    if (!running) {
      renderOnce(0);
      return;
    }

    const tick = (now: number) => {
      const dt = Math.min(0.1, Math.max(0, (now - lastTs) / 1000));
      lastTs = now;
      renderOnce(dt);
      raf = window.requestAnimationFrame(tick);
    };
    raf = window.requestAnimationFrame(tick);
    return () => {
      window.cancelAnimationFrame(raf);
    };
  }, [running, baseColor, mod, state]);

  const overlayScale = mod === "planet" ? 0.86 : mod === "particles" ? 0.88 : mod === "ghost" ? 0.92 : 1;
  const overlayShiftY = mod === "ghost" ? -4.68 : 0;
  const eyeStyle = eyeStyleFor(mod, isLight);

  return (
    <div
      className="char-grokbot3d"
      aria-hidden="true"
      style={{
        width: SIZE,
        height: SIZE,
        left: (WINDOW - SIZE) / 2,
        top: FOOT - FOOT_Y * SIZE,
      }}
    >
      <canvas ref={canvasRef} style={{ width: SIZE, height: SIZE, display: "block" }} />
      <svg
        viewBox="-150 -150 300 300"
        style={{
          position: "absolute",
          left: SVG_LEFT,
          top: SVG_TOP + overlayShiftY,
          width: SVG_SIZE,
          height: SVG_SIZE,
          overflow: "visible",
          pointerEvents: "none",
          transform: overlayScale === 1 ? undefined : `scale(${overlayScale})`,
          transformOrigin: "center center",
          filter: eyeStyle.filter,
        }}
      >
        <defs>
          <clipPath id={clipId}>
            <path ref={clipPathRef} />
          </clipPath>
        </defs>
        <g ref={bodyGroupRef}>
          <g clipPath={`url(#${clipId})`} fill={eyeStyle.fill}>
            <path ref={leftEyeRef} />
            {eyeStyle.neonRing && (
              <path
                ref={neonEyeRingRef}
                fill="none"
                stroke="#ff28cc"
                strokeWidth={8}
                strokeLinejoin="round"
                opacity={0.82}
              />
            )}
            <path ref={rightEyeRef} />
          </g>
        </g>
      </svg>
    </div>
  );
}
