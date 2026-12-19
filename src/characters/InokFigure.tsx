// Inok 3D companions: real-time WebGL raymarched gummy / frosted-glass 3D bots
// inspired by @alanomrv's Inok 3D bot demo.
//
// Features:
// - 2 raymarched 3D SDF head shapes: organic slightly squashed sphere (blue) & heavily beveled rounded cube (coral, purple)
// - Translucent gummy / frosted-glass volumetric shading with top-left specular & luminous Fresnel rim glow
// - 3D surface-mapped stark white pill eyes, curved smile, and horizontal-dash wink in local rotated head space
// - Continuous gentle floating bob, smooth 3D look-around (cursor gaze + natural idle glances, never freezes)
// - Periodic natural blinks & playful winks
// - Tap-to-spin: clicking/tapping triggers a snappy 360° horizontal yaw spin (stackable on rapid clicks!)
// - Reacts to Sidekix states (startup, idle, listening, thinking, talking, walking, sitting, reply-done, error)

import { useEffect, useRef } from "react";
import { liveLevel } from "../voice";
import { InokRenderer, type InokVariant } from "./inok/renderer";
import type { Character, StateName } from "./registry";

/** Must match layout.rs / companion.ts: the window width and where the feet rest in it. */
const WINDOW = 192;
const FOOT = 158;

const TAU = Math.PI * 2;

function clamp(v: number, lo: number, hi: number) {
  return Math.max(lo, Math.min(hi, v));
}

export function InokFigure({
  character,
  state,
  running,
  still,
  error,
}: {
  character: Character;
  state: StateName;
  running: boolean;
  still: boolean;
  error: boolean;
}) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const rendererRef = useRef<InokRenderer | null>(null);
  const variant: InokVariant = character.inokVariant ?? "blue";
  const size = character.inokSize ?? 168;
  const foot = character.footY ?? 0.87;

  const live = useRef({ state, error, running, still });
  live.current = { state, error, running, still };
  const prevState = useRef<StateName>(state);

  // Interactive & animation state kept in a ref so the rAF loop runs with zero React re-renders.
  const anim = useRef({
    time: variant === "coral" ? 1.7 : variant === "purple" ? 3.4 : 0.2,
    yaw: 0,
    pitch: 0,
    roll: 0,
    bobY: 0,
    scale: 1,
    spinCurrent: 0,
    spinTarget: 0,
    hopOffset: 0,
    hopVel: 0,
    pointerX: 0,
    pointerY: 0,
    pointerActiveUntil: 0,
    blinkUntil: 0,
    winkUntil: 0,
    nextEyeEventAt: performance.now() + 2400 + Math.random() * 1800,
    happyUntil: 0,
    talkVal: 0,
    talkVel: 0,
    perk: 0,
    errorFlash: 0,
  });

  // Create WebGL renderer for this variant.
  useEffect(() => {
    const el = canvas.current;
    if (!el) return;
    const ratio = Math.min(2, window.devicePixelRatio || 1);
    el.width = el.height = Math.round(size * ratio);
    let r: InokRenderer | null = null;
    try {
      r = new InokRenderer(el, variant);
      rendererRef.current = r;
    } catch {
      rendererRef.current = null;
    }
    return () => {
      rendererRef.current = null;
      r?.dispose();
    };
  }, [size, variant]);

  // React to Sidekix state transitions.
  useEffect(() => {
    const prev = prevState.current;
    prevState.current = state;
    const a = anim.current;
    const now = performance.now();
    if (error) return;
    if (state === "startup") {
      a.spinTarget += TAU;
      a.winkUntil = now + 750;
      a.hopVel = 0.65;
    } else if (state === "idle" && (prev === "thinking" || prev === "talking" || prev === "listening")) {
      // Celebratory happy spin + wink when a reply finishes.
      a.spinTarget += TAU;
      a.winkUntil = now + 680;
      a.happyUntil = now + 1800;
      a.hopVel = 0.72;
    }
  }, [state, error]);

  // Pointer tracking (3D cursor gaze) & tap-to-spin (360° yaw spin, stackable on rapid taps).
  // Listens on window so .orb-hit keeps full native drag, chat-open, and right-click behavior.
  useEffect(() => {
    let downInfo: { x: number; y: number; t: number } | null = null;

    const hitCanvas = (clientX: number, clientY: number) => {
      const box = canvas.current?.getBoundingClientRect();
      if (!box || box.width <= 0 || box.height <= 0) return null;
      const u = (clientX - box.left) / box.width;
      const v = (clientY - box.top) / box.height;
      return { u, v, inside: u >= 0.04 && u <= 0.96 && v >= 0.04 && v <= 0.96 };
    };

    const onMove = (event: PointerEvent) => {
      const box = canvas.current?.getBoundingClientRect();
      if (!box || box.width <= 0 || box.height <= 0) return;
      const cx = box.left + box.width * 0.5;
      const cy = box.top + box.height * 0.5;
      const nx = clamp((event.clientX - cx) / (box.width * 0.65), -1, 1);
      const ny = clamp((event.clientY - cy) / (box.height * 0.65), -1, 1);
      anim.current.pointerX = nx;
      anim.current.pointerY = ny;
      anim.current.pointerActiveUntil = performance.now() + 2200;
    };

    const onDown = (event: PointerEvent) => {
      if (event.button !== 0) return;
      const h = hitCanvas(event.clientX, event.clientY);
      if (h?.inside) {
        downInfo = { x: event.clientX, y: event.clientY, t: performance.now() };
      } else {
        downInfo = null;
      }
    };

    const onUp = (event: PointerEvent) => {
      if (!downInfo) return;
      const dist = Math.hypot(event.clientX - downInfo.x, event.clientY - downInfo.y);
      const elapsed = performance.now() - downInfo.t;
      downInfo = null;
      // Crisp tap/click (not a drag): trigger a snappy 360° yaw spin!
      if (dist < 10 && elapsed < 420) {
        const a = anim.current;
        a.spinTarget += TAU;
        a.hopVel = Math.min(1.1, a.hopVel + 0.58);
        a.happyUntil = Math.max(a.happyUntil, performance.now() + 850);
        // Playful wink on every other tap or when landing from a single spin.
        if (Math.random() < 0.55) {
          a.winkUntil = performance.now() + 520;
        }
      }
    };

    const onCancel = () => {
      downInfo = null;
    };

    window.addEventListener("pointermove", onMove, { passive: true });
    window.addEventListener("pointerdown", onDown, { passive: true });
    window.addEventListener("pointerup", onUp, { passive: true });
    window.addEventListener("pointercancel", onCancel, { passive: true });
    return () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerdown", onDown);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onCancel);
    };
  }, []);

  // Continuous animation loop (never freezes while visible & running).
  useEffect(() => {
    const r = rendererRef.current;
    if (!r) return;

    const drawStill = () => {
      const s = live.current;
      const poseYaw = variant === "coral" ? -0.22 : variant === "purple" ? 0.28 : -0.06;
      const posePitch = variant === "coral" ? 0.14 : variant === "purple" ? -0.10 : 0.04;
      const poseRoll = variant === "coral" ? -0.07 : variant === "purple" ? 0.06 : 0.0;
      r.render({
        time: 0,
        yaw: poseYaw,
        pitch: posePitch,
        roll: poseRoll,
        bobY: 0,
        scale: 1,
        blink: 0,
        wink: 0,
        talk: s.state === "talking" ? 0.5 : 0,
        perk: s.state === "listening" ? 0.6 : 0,
        errorFlash: s.error ? 0.7 : 0,
        happyGlow: 0,
      });
    };

    if (still) {
      drawStill();
      return;
    }

    if (!running) {
      drawStill();
      return;
    }

    let rafId = 0;
    let last = performance.now();

    const tick = (now: number) => {
      const dt = Math.min(0.1, Math.max(0.001, (now - last) / 1000));
      last = now;

      const s = live.current;
      const a = anim.current;
      a.time += dt;
      const t = a.time;

      // Periodic natural blinks & playful winks.
      if (now >= a.nextEyeEventAt && !s.error) {
        if (Math.random() < 0.34) {
          a.winkUntil = now + 480 + Math.random() * 140;
        } else {
          a.blinkUntil = now + 135;
        }
        a.nextEyeEventAt = now + 2900 + Math.random() * 2600;
      }

      // Compute smooth blink & wink envelope (0..1).
      const blinkRem = a.blinkUntil - now;
      const blink = blinkRem > 0 ? Math.sin(clamp(blinkRem / 135, 0, 1) * Math.PI) : 0;
      const winkRem = a.winkUntil - now;
      let wink = 0;
      if (winkRem > 0) {
        const u = clamp(winkRem / 520, 0, 1);
        // Smooth ease-in, hold, ease-out envelope.
        wink = Math.sin(Math.min(1, u * 3.0) * (Math.PI * 0.5)) * Math.sin(Math.min(1, (1 - u) * 3.5) * (Math.PI * 0.5));
        wink = clamp(wink * 1.15, 0, 1);
      }

      // Voice level spring for talking / listening.
      const vocal = (s.state === "talking" || s.state === "listening") && !s.error;
      const rawVoice = vocal ? clamp(liveLevel() * (s.state === "talking" ? 2.1 : 1.3), 0, 1) : 0;
      const talkTarget = s.state === "talking" ? Math.max(rawVoice, 0.25 + 0.32 * Math.sin(t * 15.0) * Math.sin(t * 6.3)) : 0;
      a.talkVel += (talkTarget - a.talkVal) * 220 * dt - a.talkVel * 22 * dt;
      a.talkVal = clamp(a.talkVal + a.talkVel * dt, 0, 1);

      // Tap-to-spin: snappy 360° yaw rotation with smooth ease-out deceleration.
      const spinRem = a.spinTarget - a.spinCurrent;
      if (Math.abs(spinRem) > 0.0005) {
        const rate = Math.abs(spinRem) > Math.PI ? 9.5 : 7.4;
        a.spinCurrent += spinRem * (1 - Math.exp(-dt * rate));
      } else {
        // Keep angles bounded near 0 once settled so floating-point precision stays crisp forever.
        a.spinCurrent = 0;
        a.spinTarget = 0;
      }

      // Playful hop spring triggered by tap-to-spin & happy reactions.
      a.hopVel += -48 * a.hopOffset * dt - 10.5 * a.hopVel * dt;
      a.hopOffset += a.hopVel * dt;

      // Target 3D gaze: cursor tracking when active, natural idle glances otherwise.
      let goalYaw = 0;
      let goalPitch = 0;
      let goalRoll = 0;
      let goalPerk = 0;
      let goalScale = 1.0;

      const pointerActive = now < a.pointerActiveUntil;
      if (s.error) {
        goalYaw = Math.sin(t * 24.0) * 0.24;
        goalPitch = -0.08;
        goalRoll = Math.sin(t * 18.0) * 0.1;
      } else if (s.state === "thinking") {
        goalYaw = Math.sin(t * 1.15) * 0.34;
        goalPitch = 0.18 + Math.sin(t * 0.8) * 0.07;
        goalRoll = Math.sin(t * 0.95) * 0.12;
        goalPerk = 0.25;
      } else if (s.state === "listening") {
        goalYaw = pointerActive ? a.pointerX * 0.32 : Math.sin(t * 0.8) * 0.14;
        goalPitch = pointerActive ? -a.pointerY * 0.22 + 0.06 : 0.08;
        goalRoll = 0.09 + Math.sin(t * 1.4) * 0.04;
        goalPerk = 0.75 + rawVoice * 0.35;
        goalScale = 1.035 + rawVoice * 0.025;
      } else if (s.state === "talking") {
        goalYaw = pointerActive ? a.pointerX * 0.28 : Math.sin(t * 1.7) * 0.18;
        goalPitch = Math.sin(t * 3.8) * 0.07 + a.talkVal * 0.06;
        goalRoll = Math.sin(t * 2.3) * 0.07;
        goalPerk = 0.55;
        goalScale = 1.015 + a.talkVal * 0.03;
      } else if (s.state === "walking") {
        goalYaw = Math.sin(t * 2.6) * 0.28;
        goalPitch = -0.04 + Math.abs(Math.sin(t * 5.2)) * 0.08;
        goalRoll = Math.sin(t * 5.2) * 0.1;
      } else if (s.state === "sitting") {
        goalYaw = Math.sin(t * 0.45) * 0.15;
        goalPitch = -0.10;
        goalRoll = Math.sin(t * 0.35) * 0.05;
      } else if (pointerActive) {
        goalYaw = a.pointerX * 0.48;
        goalPitch = -a.pointerY * 0.30;
        goalRoll = -a.pointerX * 0.10;
      } else {
        // Natural lively idle glances & gentle head tilts (never freezes).
        goalYaw = Math.sin(t * 0.62) * 0.24 + Math.sin(t * 0.27 + 1.1) * 0.16;
        goalPitch = Math.sin(t * 0.48 + 0.6) * 0.12 + Math.cos(t * 0.21) * 0.05;
        goalRoll = Math.sin(t * 0.41 + 2.0) * 0.09;
      }

      // Smoothly ease orientation, perk, scale, error tint.
      const kPose = 1 - Math.exp(-dt * 7.5);
      a.yaw += (goalYaw - a.yaw) * kPose;
      a.pitch += (goalPitch - a.pitch) * kPose;
      a.roll += (goalRoll - a.roll) * kPose;
      a.perk += (goalPerk - a.perk) * (1 - Math.exp(-dt * 6.0));
      a.scale += (goalScale - a.scale) * (1 - Math.exp(-dt * 6.5));
      a.errorFlash += ((s.error ? 1 : 0) - a.errorFlash) * (1 - Math.exp(-dt * 8.0));

      // Gentle continuous floating bob + organic breathing.
      const bobAmp = s.state === "walking" ? 0.075 : s.state === "sitting" ? 0.025 : 0.052;
      const bobFreq = s.state === "walking" ? 5.2 : s.state === "thinking" ? 2.4 : 1.85;
      const bob = Math.sin(t * bobFreq) * bobAmp + a.hopOffset * 0.18;
      const breathe = 1.0 + Math.sin(t * 2.1 + 0.4) * 0.014;

      // Subtle playful tilt during a fast spin.
      const spinTilt = clamp(spinRem * 0.08, -0.22, 0.22);
      const happyGlow = now < a.happyUntil ? clamp((a.happyUntil - now) / 1400, 0, 1) : 0;

      r.render({
        time: t,
        yaw: a.yaw + a.spinCurrent,
        pitch: a.pitch + Math.abs(spinTilt) * 0.35,
        roll: a.roll + spinTilt * 0.55,
        bobY: bob,
        scale: a.scale * breathe,
        blink,
        wink,
        talk: a.talkVal,
        perk: a.perk,
        errorFlash: a.errorFlash,
        happyGlow,
      });

      rafId = requestAnimationFrame(tick);
    };

    rafId = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(rafId);
  }, [running, still, variant, still ? state : null, still ? error : null]);

  return (
    <div
      className="char-inok"
      aria-hidden="true"
      data-running={running ? "1" : "0"}
      style={{
        position: "absolute",
        width: size,
        height: size,
        left: (WINDOW - size) / 2,
        top: FOOT - foot * size,
        pointerEvents: "none",
      }}
    >
      <canvas
        ref={canvas}
        aria-label={character.name}
        style={{
          width: "100%",
          height: "100%",
          display: "block",
          filter: "drop-shadow(0 8px 14px rgba(0, 0, 0, 0.22))",
        }}
      />
    </div>
  );
}
