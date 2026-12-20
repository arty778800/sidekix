// The orb is Sidekix's own OrbSphere (v0.8.34), driven entirely through its props. Sidekix's moods pick its
// energy, colours and speed; two small eyes can sit on top (off unless "Show eyes" is on).
// Frames are paced for the CPU budget: full rate while something happens, 20 fps when the
// orb sits quietly (15 fps after two quiet minutes), so the ribbons always drift. Only while
// hidden, away, locked or under reduced motion is the last frame held.

import { useEffect, useRef, useState, type ComponentProps, type CSSProperties } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { PcStatus } from "./api";
import { beginChatDragOrClick, beginDragOrClick } from "./drag";
import { motionFx, onFlyerFacing, setFlyerMode, startDrag } from "./companion";
import { liveLevel } from "./voice";
import { setFrameCap } from "./frameCap";
import OrbSphere from "@/components/orb/OrbSphere";
import { CharacterView } from "./characters/CharacterView";
import { useWander } from "./characters/useWander";
import type { Character, StateName } from "./characters/registry";

export type Mood = "idle" | "thinking" | "talking" | "listening" | "error";

/** Sitting still, the ribbons keep drifting at this rate, never frozen. */
const IDLE_FPS = 20;
/** Quiet this long and the drift slows to the lower rate. */
const DEEP_IDLE_AFTER_MS = 120_000;
const DEEP_IDLE_FPS = 15;
/** Pointer activity keeps the full frame rate for this long. */
const POINTER_HOLD_MS = 1500;
const TIP_DELAY_MS = 450;
/** Reduced motion: frames allowed after a change of mood, so a companion drawn still can show the new state. */
const REDUCED_BURST_MS = 1500;
/** Turns of hue (0..1) that move the orb's palette toward purple while thinking. */
const THINKING_HUE = 0.08;

const REDUCED_MOTION = "(prefers-reduced-motion: reduce)";

type Pace = "full" | "idle" | "deep" | "sleep";
type SphereProps = ComponentProps<typeof OrbSphere>;

interface OrbStageProps {
  mood: Mood;
  ripple: number;
  paused: boolean;
  stats: PcStatus | null;
  alert: boolean;
  showTip: boolean;
  /** Two small eyes over the orb. Off by default. */
  showEyes: boolean;
  /** The chat is open. The frame ceiling is never used then, so the glass animates freely. */
  chatOpen: boolean;
  onOpen: () => void;
  onMenu: () => void;
  /** Which companion from the built-in bank is drawn. */
  character: Character;
}

/** The one launch bounce: starts once the window has faded in, lasts this long. */
const BOUNCE_DELAY_MS = 950;
const BOUNCE_MS = 700;

const hasWebgl2 = (() => {
  try {
    return !!document.createElement("canvas").getContext("webgl2");
  } catch {
    return false;
  }
})();

/** Red palette for the brief error flash, in the orb's dark-to-light colour order. */
const ERROR_COLORS = ["#ff3b30", "#d92b2b", "#ff7a45", "#ffd2b8", "#ff9a8a", "#c0392b", "#6e1414"];
/** Mood to OrbSphere props. `level` is the mic or Grok's voice, 0..1. */
function sphereFor(mood: Mood, level: number, boost: number): Partial<SphereProps> {
  switch (mood) {
    case "listening":
      return { listening: true, level, energy: 0.45 + boost, speed: 1.1 };
    case "thinking":
      return { energy: 0.6 + boost, hueShift: THINKING_HUE, speed: 1.5 };
    case "talking":
      return { level, energy: 0.3 + boost, speed: 1 };
    case "error":
      return { colors: ERROR_COLORS, energy: 0.7, speed: 1.2 };
    default:
      return { energy: 0.3 + boost, speed: 1.2 };
  }
}

export function tipLines(stats: PcStatus): string[] {
  const head = `CPU ${Math.round(stats.cpu)}% · RAM ${Math.round(stats.ram)}% · Disk ${Math.round(stats.disk)}%`;
  const gpu = stats.gpuTemp != null ? `GPU ${Math.round(stats.gpuTemp)}°` : stats.gpuNote;
  return gpu ? [head, gpu] : [head];
}

export function OrbStage({
  mood,
  ripple,
  paused,
  stats,
  alert,
  showTip,
  showEyes,
  chatOpen,
  onOpen,
  onMenu,
  character,
}: OrbStageProps) {
  const visualRef = useRef<HTMLDivElement>(null);
  const eyesRef = useRef<HTMLDivElement>(null);
  const hitRef = useRef<HTMLButtonElement>(null);
  const look = useRef({ x: 0, y: 0 });
  const hover = useRef(false);
  const pointerAt = useRef(performance.now());
  const activeAt = useRef(performance.now());
  const tipTimer = useRef(0);
  const tipShown = useRef(false);
  const live = useRef({ mood, paused, alert, chatOpen, stats, showTip });
  live.current = { mood, paused, alert, chatOpen, stats, showTip };
  /** A Lottie companion that lottie-web plays itself: it needs the display's full frame rate. */
  const nativeLottie = useRef(false);
  nativeLottie.current = !!character.nativePlayback;

  const [, setPace] = useState<Pace>("idle");
  const [level, setLevel] = useState(0);
  const [boost, setBoost] = useState(0);
  // v0.9.6 (after visi): follows the system setting live instead of reading it once at launch.
  const reduce = useReducedMotion();
  /** Reduced motion holds the frame; after a change of mood a moment of frames lets a still-drawn companion arrive. */
  const stillBurstUntil = useRef(0);
  const builtin = character.type === "builtin";
  const [bouncing, setBouncing] = useState(false);
  const [poke, setPoke] = useState(0);
  const wander = useWander({
    enabled: !builtin && !reduce && !!character.states.walking,
    busy: mood !== "idle" || paused || chatOpen || bouncing,
    poke,
  });

  // Flying companion (Jetpack Guy): cruises across the screen while Sidekix is busy (listening,
  // thinking, talking, running a task), then flies home and settles when it is idle again.
  const flyer = !!character.flyer;
  const [flyFacing, setFlyFacing] = useState<"left" | "right">("right");
  useEffect(() => onFlyerFacing(setFlyFacing), []);
  const flyerBusy = mood !== "idle" || alert;
  useEffect(() => {
    if (!flyer || reduce) {
      void setFlyerMode("off");
      return;
    }
    if (paused || chatOpen) return; // frozen where he is; picks up again when back
    void setFlyerMode(flyerBusy ? "busy" : "idle");
  }, [flyer, flyerBusy, paused, chatOpen, reduce]);
  useEffect(() => () => void setFlyerMode("off"), []);

  // One short bounce at launch to show it's alive (skipped under reduced motion).
  useEffect(() => {
    if (reduce) return;
    const start = window.setTimeout(() => setBouncing(true), BOUNCE_DELAY_MS);
    const end = window.setTimeout(() => setBouncing(false), BOUNCE_DELAY_MS + BOUNCE_MS);
    return () => {
      window.clearTimeout(start);
      window.clearTimeout(end);
    };
  }, [reduce]);

  /** The sphere listens on its own element, which the orb's click target covers. Pass pointer events on. */
  const forward = (type: "pointermove" | "pointerleave" | "pointerdown", x = 0, y = 0) => {
    const root = visualRef.current?.querySelector(".orb-sphere");
    root?.dispatchEvent(new PointerEvent(type, { clientX: x, clientY: y, bubbles: false }));
  };

  const placeEyes = () => {
    const eyes = eyesRef.current;
    if (!eyes) return;
    const x = look.current.x * 6;
    const y = look.current.y * 4;
    eyes.style.setProperty("--look-x", `${x.toFixed(2)}px`);
    eyes.style.setProperty("--look-y", `${y.toFixed(2)}px`);
  };

  const hideTip = () => {
    window.clearTimeout(tipTimer.current);
    if (tipShown.current) {
      tipShown.current = false;
      void invoke("tip_hide").catch(() => undefined);
    }
  };

  const wake = () => {
    activeAt.current = performance.now();
    setPace((current) => (current === "full" ? current : "full"));
    if (!live.current.chatOpen) setFrameCap(0);
  };

  // Eyes follow the cursor. Moving the pointer over the window also counts as activity.
  useEffect(() => {
    const move = (event: PointerEvent) => {
      const rect = visualRef.current?.getBoundingClientRect();
      if (!rect) return;
      look.current = {
        x: clamp((event.clientX - (rect.left + rect.width / 2)) / 90, -1, 1),
        y: clamp((event.clientY - (rect.top + rect.height / 2)) / 90, -1, 1),
      };
      placeEyes();
      forward("pointermove", event.clientX, event.clientY);
      pointerAt.current = performance.now();
      wake();
    };
    const leave = () => forward("pointerleave");
    window.addEventListener("pointermove", move, { passive: true });
    document.documentElement.addEventListener("pointerleave", leave);
    return () => {
      window.removeEventListener("pointermove", move);
      document.documentElement.removeEventListener("pointerleave", leave);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Pacing: four checks a second decide full rate, 20 fps, 15 fps after two quiet minutes, or held (hidden, away, locked, reduced motion).
  useEffect(() => {
    const tick = () => {
      const now = performance.now();
      const l = live.current;
      const busy =
        l.mood !== "idle" ||
        hover.current ||
        motionFx.moving ||
        l.alert ||
        now - pointerAt.current < POINTER_HOLD_MS;
      if (busy) activeAt.current = now;
      let next: Pace;
      if (l.paused || document.hidden || (reduce && now > stillBurstUntil.current)) next = "sleep";
      else if (busy) next = "full";
      else if (now - activeAt.current > DEEP_IDLE_AFTER_MS) next = "deep";
      else next = "idle";
      // Only hidden, away (fullscreen app), locked or reduced motion holds the frame.
      setFrameCap(
        l.chatOpen || next === "full" || (nativeLottie.current && next !== "sleep")
          ? 0
          : next === "sleep"
            ? "hold"
            : next === "deep"
              ? DEEP_IDLE_FPS
              : IDLE_FPS,
      );
      setPace((current) => (current === next ? current : next));
    };
    tick();
    const timer = window.setInterval(tick, 250);
    document.addEventListener("visibilitychange", tick);
    return () => {
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", tick);
      setFrameCap(0);
    };
  }, [reduce]);

  // Reduced motion: let frames through briefly on each change so the new state is drawn, then hold again.
  useEffect(() => {
    if (!reduce) return;
    stillBurstUntil.current = performance.now() + REDUCED_BURST_MS;
  }, [reduce, mood, character.id]);

  // Mic or voice level, sampled 15 times a second only while listening or talking.
  useEffect(() => {
    if (mood !== "listening" && mood !== "talking") {
      setLevel(0);
      return;
    }
    const timer = window.setInterval(() => {
      const next = Math.round(Math.min(1, liveLevel() * 2.2) * 20) / 20;
      setLevel((current) => (current === next ? current : next));
    }, 66);
    return () => window.clearInterval(timer);
  }, [mood]);

  // A reply or an alert gives the glow a short lift.
  useEffect(() => {
    if (ripple === 0 && !alert) return;
    setBoost(0.3);
    wake();
    const timer = window.setTimeout(() => setBoost(0), 700);
    return () => window.clearTimeout(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [ripple, alert]);

  // Natural blinks every few seconds, sometimes a double blink. Cheap: a class for 120 ms.
  useEffect(() => {
    if (reduce) return;
    let timer = 0;
    const schedule = (delay: number) => {
      timer = window.setTimeout(() => {
        const eyes = eyesRef.current;
        eyes?.classList.add("is-blink");
        window.setTimeout(() => eyes?.classList.remove("is-blink"), 120);
        schedule(Math.random() < 0.18 ? 260 : 2600 + Math.random() * 3800);
      }, delay);
    };
    schedule(2500);
    return () => window.clearTimeout(timer);
  }, [reduce]);

  // The status tip lives in its own small window beside the orb, never on top of it.
  useEffect(() => {
    if (!showTip || chatOpen || paused) hideTip();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [showTip, chatOpen, paused]);
  useEffect(() => {
    if (tipShown.current && stats) {
      void invoke("tip_show", { lines: tipLines(stats) }).catch(() => undefined);
    }
  }, [stats]);
  // eslint-disable-next-line react-hooks/exhaustive-deps
  useEffect(() => () => hideTip(), []);

  const orb = sphereFor(mood, level, boost);
  const title = stats ? tipLines(stats).join(". ") : "Sidekix";

  return (
    <div className="orb-slot">
      <p id="orb-status" className="sr-only">
        {title}
      </p>
      <div ref={visualRef} className={`orb-visual${bouncing ? " is-bounce" : ""}`}>
        {!builtin ? (
          <CharacterView
            character={character}
            state={characterState(mood, bouncing, wander.state)}
            facing={flyer ? flyFacing : wander.facing}
            paused={paused}
            reduced={reduce}
            error={mood === "error"}
          />
        ) : hasWebgl2 ? (
          <OrbSphere
            {...orb}
            className="orb-sphere"
            glassSize={0.78}
            interactive
            clickPulse
            intro
            maxDevicePixelRatio={2}
          />
        ) : (
          <div className="orb-ball-fallback" data-mood={mood} />
        )}
        <div
          ref={eyesRef}
          className={`orb-eyes is-${mood}`}
          hidden={!showEyes || !builtin}
          style={{ "--look-x": "0px", "--look-y": "0px" } as CSSProperties}
          aria-hidden="true"
        >
          <i />
          <i />
        </div>
      </div>
      <button
        type="button"
        ref={hitRef}
        className="orb-hit"
        aria-label={mood === "listening" ? "Listening" : "Open chat with Grok"}
        aria-describedby="orb-status"
        onPointerEnter={() => {
          hover.current = true;
          if (!builtin) setPoke((value) => value + 1);
          wake();
          window.clearTimeout(tipTimer.current);
          tipTimer.current = window.setTimeout(() => {
            const l = live.current;
            if (!hover.current || motionFx.moving || !l.stats || !l.showTip || l.chatOpen || l.paused) return;
            tipShown.current = true;
            void invoke("tip_show", { lines: tipLines(l.stats) }).catch(() => undefined);
          }, TIP_DELAY_MS);
        }}
        onPointerLeave={() => {
          hover.current = false;
          hideTip();
        }}
        onPointerDown={(event) => {
          hideTip();
          wake();
          forward("pointerdown", event.clientX, event.clientY);
          if (live.current.chatOpen) {
            // Chat open: move the whole window (chat + companion) with the pre-clamped
            // cursor-following drag, so screen edges are solid walls with no flicker.
            beginChatDragOrClick(event, onOpen);
          } else {
            beginDragOrClick(event, onOpen, () => startDrag());
          }
        }}
        onContextMenu={(event) => {
          event.preventDefault();
          hideTip();
          onMenu();
        }}
        onKeyDown={(event) => {
          if (event.key === "Enter" || event.key === " ") {
            event.preventDefault();
            onOpen();
          }
          if (event.key === "ContextMenu" || (event.shiftKey && event.key === "F10")) {
            event.preventDefault();
            onMenu();
          }
        }}
      />
    </div>
  );
}

/** Which drawing a sprite or Lottie companion shows for Sidekix's mood. */
function characterState(mood: Mood, bouncing: boolean, wandering: StateName): StateName {
  if (bouncing) return "startup";
  if (mood === "listening" || mood === "thinking" || mood === "talking") return mood;
  if (mood === "error") return "idle";
  return wandering;
}

function clamp(value: number, min: number, max: number) {
  return Math.max(min, Math.min(max, value));
}

/** True while the system asks for reduced motion. Follows changes to the setting. */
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
