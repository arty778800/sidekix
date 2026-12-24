// 100% original clean-room procedural 2D spring-rigged Cat Sidekix companion.
// Renders at silky 60fps via SVG + spring kinematics with zero external assets,
// crisp die-cut sticker rim, drag/shake physics, yarn play, purr hearts, dizzy tumbles,
// idle sleep curl, optional Web Audio meow/purr, and a toggleable bone-rig debug overlay.

import { useEffect, useId, useRef, useState } from "react";
import { motionFx } from "../../companion";
import { playCatChirp, playCatMeow, playCatPurr } from "../../lib/catSynth";
import type { Character, StateName } from "../../characters/registry";

export type CatVariant = "obsidian" | "tabby";
export type CatAction = "meow" | "purr" | "swat" | "pounce" | "stretch" | "sleep" | "dizzy";

const WINDOW = 192;
const FOOT = 158;
const IDLE_SLEEP_MS = 28_000;

// --- Shared reactive preferences (synced from Settings across main, settings, and buddy windows) ---
let catSoundsEnabled = true;
let catShowRigEnabled = false;
let catGlobalMuted = false;
const soundListeners = new Set<(on: boolean) => void>();
const rigListeners = new Set<(on: boolean) => void>();
const actionListeners = new Set<(action: CatAction) => void>();

export function setCatSounds(on: boolean | undefined): void {
  const next = on !== false;
  if (next === catSoundsEnabled) return;
  catSoundsEnabled = next;
  soundListeners.forEach((fn) => fn(next));
}

export function setCatShowRig(on: boolean | undefined): void {
  const next = on === true;
  if (next === catShowRigEnabled) return;
  catShowRigEnabled = next;
  rigListeners.forEach((fn) => fn(next));
}

export function setCatMuted(muted: boolean | undefined): void {
  catGlobalMuted = muted === true;
}

export function useCatSounds(): boolean {
  const [on, setOn] = useState(catSoundsEnabled);
  useEffect(() => {
    setOn(catSoundsEnabled);
    soundListeners.add(setOn);
    return () => {
      soundListeners.delete(setOn);
    };
  }, []);
  return on;
}

export function useCatShowRig(): boolean {
  const [on, setOn] = useState(catShowRigEnabled);
  useEffect(() => {
    setOn(catShowRigEnabled);
    rigListeners.add(setOn);
    return () => {
      rigListeners.delete(setOn);
    };
  }, []);
  return on;
}

/** Trigger an interactive cat action from Settings or external controls. */
export function catPlay(action: CatAction): void {
  actionListeners.forEach((fn) => fn(action));
}

function canPlaySound(): boolean {
  return catSoundsEnabled && !catGlobalMuted;
}

interface CatPalette {
  fur: string;
  furShade: string;
  furHighlight: string;
  belly: string;
  stripe: string;
  innerEar: string;
  nose: string;
  eyeIris: string;
  eyePupil: string;
  whisker: string;
  yarn: string;
  yarnThread: string;
  hasStripes: boolean;
  hasCreamChest: boolean;
}

const PALETTES: Record<CatVariant, CatPalette> = {
  obsidian: {
    fur: "#141418",
    furShade: "#0b0b0e",
    furHighlight: "#2b2d38",
    belly: "#1d1e25",
    stripe: "#252630",
    innerEar: "#7a4d62",
    nose: "#e091a7",
    eyeIris: "#e9b53a",
    eyePupil: "#121016",
    whisker: "#d8dce6",
    yarn: "#f59e0b",
    yarnThread: "#fde68a",
    hasStripes: false,
    hasCreamChest: false,
  },
  tabby: {
    fur: "#ea7c30",
    furShade: "#cf621a",
    furHighlight: "#f69d58",
    belly: "#fff2df",
    stripe: "#b84d12",
    innerEar: "#f7b29c",
    nose: "#f07b8c",
    eyeIris: "#34d399",
    eyePupil: "#0f1c18",
    whisker: "#fff5e8",
    yarn: "#fb7185",
    yarnThread: "#ffe4e6",
    hasStripes: true,
    hasCreamChest: true,
  },
};

function clamp(v: number, lo: number, hi: number): number {
  return Math.max(lo, Math.min(hi, v));
}

function lerp(a: number, b: number, t: number): number {
  return a + (b - a) * clamp(t, 0, 1);
}

interface Spring {
  v: number;
  vel: number;
}

function stepSpring(s: Spring, target: number, stiffness: number, damping: number, dt: number): number {
  const force = (target - s.v) * stiffness;
  s.vel = (s.vel + force * dt) * Math.exp(-damping * dt);
  s.v += s.vel * dt;
  return s.v;
}

interface HeartParticle {
  id: number;
  x: number;
  y: number;
  vx: number;
  vy: number;
  age: number;
  life: number;
  scale: number;
  color: string;
}

interface RenderPose {
  t: number;
  headX: number;
  headY: number;
  headRot: number;
  earLRot: number;
  earRRot: number;
  eyeX: number;
  eyeY: number;
  blink: number;
  bodyScaleX: number;
  bodyScaleY: number;
  bodyY: number;
  bodyLean: number;
  tumbleRot: number;
  pawFLX: number;
  pawFLY: number;
  pawFRX: number;
  pawFRY: number;
  pawBLX: number;
  pawBLY: number;
  pawBRX: number;
  pawBRY: number;
  tailM1X: number;
  tailM1Y: number;
  tailM2X: number;
  tailM2Y: number;
  tailTipX: number;
  tailTipY: number;
  sleepAmt: number;
  stretchAmt: number;
  eyeMode: "normal" | "happy" | "dizzy" | "sleep" | "wide";
  purring: boolean;
  dizzy: boolean;
  sleeping: boolean;
  bubble: string | null;
  bubbleAlpha: number;
  yarnVisible: boolean;
  yarnX: number;
  yarnY: number;
  yarnRot: number;
  hearts: HeartParticle[];
}

function defaultPose(state: StateName, error: boolean): RenderPose {
  const listening = state === "listening";
  const thinking = state === "thinking" || state === "walking";
  const talking = state === "talking";
  return {
    t: 0,
    headX: 0,
    headY: listening ? -3 : 0,
    headRot: thinking ? -8 : error ? 6 : 0,
    earLRot: listening ? 10 : error ? -28 : 0,
    earRRot: listening ? -10 : error ? 28 : 0,
    eyeX: 0,
    eyeY: 0,
    blink: 0,
    bodyScaleX: 1,
    bodyScaleY: 1,
    bodyY: 0,
    bodyLean: 0,
    tumbleRot: 0,
    pawFLX: 77,
    pawFLY: 145,
    pawFRX: 103,
    pawFRY: 145,
    pawBLX: 70,
    pawBLY: 144,
    pawBRX: 110,
    pawBRY: 144,
    tailM1X: 44,
    tailM1Y: 122,
    tailM2X: 35,
    tailM2Y: 96,
    tailTipX: listening ? 52 : 44,
    tailTipY: listening ? 68 : 80,
    sleepAmt: 0,
    stretchAmt: 0,
    eyeMode: talking ? "happy" : listening ? "wide" : "normal",
    purring: false,
    dizzy: false,
    sleeping: false,
    bubble: error ? "!" : null,
    bubbleAlpha: error ? 1 : 0,
    yarnVisible: false,
    yarnX: 138,
    yarnY: 143,
    yarnRot: 0,
    hearts: [],
  };
}

function CatSvg({
  variant,
  pose,
  showRig,
  size,
  filterId,
}: {
  variant: CatVariant;
  pose: RenderPose;
  showRig: boolean;
  size: number;
  filterId: string;
}) {
  const p = PALETTES[variant];
  const s = pose.sleepAmt;
  const st = pose.stretchAmt;

  // Derived anchor joints for both drawing and optional bone-rig overlay
  const hipX = 90 - 22 * (1 - s * 0.35);
  const hipY = 126 + s * 10 + pose.bodyY;
  const spineX = 90 + pose.bodyLean * 4;
  const spineY = 114 + s * 14 + pose.bodyY + st * 4;
  const neckX = 90 + pose.headX * 0.45 + pose.bodyLean * 7 + st * 5;
  const neckY = 84 + pose.headY * 0.45 + s * 28 + pose.bodyY + st * 9;
  const headCx = 90 + pose.headX + pose.bodyLean * 9 + st * 7;
  const headCy = 70 + pose.headY + s * 34 + pose.bodyY + st * 10;

  const tailPath = `M ${hipX.toFixed(1)} ${hipY.toFixed(1)} C ${pose.tailM1X.toFixed(1)} ${pose.tailM1Y.toFixed(1)}, ${pose.tailM2X.toFixed(1)} ${pose.tailM2Y.toFixed(1)}, ${pose.tailTipX.toFixed(1)} ${pose.tailTipY.toFixed(1)}`;

  // Torso shape morphs smoothly between upright cute teardrop and curled sleep ball
  const torsoRx = lerp(31, 38, s) * pose.bodyScaleX * (1 + st * 0.14);
  const torsoRy = lerp(33, 23, s) * pose.bodyScaleY * (1 - st * 0.16);
  const torsoCy = lerp(115, 130, s) + pose.bodyY + st * 6;

  // Purr micro-vibration
  const purrJitX = pose.purring ? Math.sin(pose.t * 58) * 0.85 : 0;
  const purrJitY = pose.purring ? Math.cos(pose.t * 64) * 0.55 : 0;

  const eyeOpenScaleY = Math.max(0.08, 1 - pose.blink);
  const spiralAngle = (pose.t * 420) % 360;

  return (
    <svg
      viewBox="0 0 180 180"
      width={size}
      height={size}
      className="cat-companion-svg"
      aria-hidden="true"
      style={{ overflow: "visible", display: "block" }}
    >
      <defs>
        {/* Seamless die-cut sticker rim (#f8f8f5) + soft grounded drop shadow */}
        <filter id={filterId} x="-18%" y="-18%" width="136%" height="136%">
          <feMorphology in="SourceAlpha" operator="dilate" radius="2.9" result="dilated" />
          <feFlood floodColor="#f8f8f5" floodOpacity="0.98" result="rimColor" />
          <feComposite in="rimColor" in2="dilated" operator="in" result="rim" />
          <feDropShadow dx="0" dy="3" stdDeviation="2.6" floodColor="#000000" floodOpacity="0.26" result="rimShadow" />
          <feMerge>
            <feMergeNode in="rimShadow" />
            <feMergeNode in="SourceGraphic" />
          </feMerge>
        </filter>
      </defs>

      {/* Subtle ground contact shadow */}
      <ellipse
        cx={90 + pose.bodyLean * 4}
        cy={152}
        rx={lerp(34, 42, s) * (1 - clamp(-pose.bodyY / 45, 0, 0.35))}
        ry={lerp(6.2, 7.2, s)}
        fill="rgba(0, 0, 0, 0.22)"
      />

      {/* Playful yarn ball prop (inside stage, never blocks clicks) */}
      {pose.yarnVisible && (
        <g transform={`translate(${pose.yarnX.toFixed(1)}, ${pose.yarnY.toFixed(1)}) rotate(${pose.yarnRot.toFixed(1)})`}>
          <circle r="10.5" fill="#f8f8f5" />
          <circle r="8.6" fill={p.yarn} />
          <path d="M -6.5 -2.5 Q 0 -6.5 6.8 -1.5" fill="none" stroke={p.yarnThread} strokeWidth="1.4" strokeLinecap="round" opacity="0.85" />
          <path d="M -7.2 2.2 Q 0.5 -1.5 7 3" fill="none" stroke={p.yarnThread} strokeWidth="1.4" strokeLinecap="round" opacity="0.85" />
          <path d="M -3.5 -7.5 Q 1.5 0 -3 7.5" fill="none" stroke={p.yarnThread} strokeWidth="1.3" strokeLinecap="round" opacity="0.72" />
          <path d="M 3.5 -6.5 Q 6.5 0 2.5 7" fill="none" stroke={p.yarnThread} strokeWidth="1.2" strokeLinecap="round" opacity="0.65" />
        </g>
      )}

      {/* Main articulated cat silhouette with seamless die-cut sticker outline */}
      <g
        filter={`url(#${filterId})`}
        transform={`translate(${(90 + purrJitX).toFixed(2)}, ${(108 + purrJitY).toFixed(2)}) rotate(${pose.tumbleRot.toFixed(1)}) translate(-90, -108)`}
      >
        {/* Multi-segment cubic Bezier tail */}
        <path
          d={tailPath}
          fill="none"
          stroke={p.fur}
          strokeWidth="11.5"
          strokeLinecap="round"
        />
        {p.hasStripes && (
          <path
            d={tailPath}
            fill="none"
            stroke={p.stripe}
            strokeWidth="11.5"
            strokeDasharray="4.5 9"
            strokeDashoffset="4"
            strokeLinecap="round"
            opacity="0.58"
          />
        )}

        {/* Back paws (hide cleanly when curled asleep) */}
        {s < 0.85 && (
          <g opacity={1 - s * 0.9}>
            <ellipse cx={pose.pawBLX} cy={pose.pawBLY} rx="9.5" ry="6.2" fill={p.furShade} />
            <ellipse cx={pose.pawBRX} cy={pose.pawBRY} rx="9.5" ry="6.2" fill={p.furShade} />
            {p.hasCreamChest && (
              <>
                <ellipse cx={pose.pawBLX} cy={pose.pawBLY + 1.5} rx="5.5" ry="3.4" fill={p.belly} />
                <ellipse cx={pose.pawBRX} cy={pose.pawBRY + 1.5} rx="5.5" ry="3.4" fill={p.belly} />
              </>
            )}
          </g>
        )}

        {/* Articulated soft teardrop torso */}
        <g transform={`translate(${(90 + pose.bodyLean * 4).toFixed(1)}, ${torsoCy.toFixed(1)}) rotate(${(pose.bodyLean * 8).toFixed(1)})`}>
          <ellipse cx="0" cy="0" rx={torsoRx} ry={torsoRy} fill={p.fur} />
          {/* Soft chest/belly highlight */}
          {p.hasCreamChest ? (
            <ellipse cx="0" cy={lerp(5, 3, s)} rx={torsoRx * 0.56} ry={torsoRy * 0.62} fill={p.belly} />
          ) : (
            <path
              d={`M ${(-torsoRx * 0.66).toFixed(1)} ${(-torsoRy * 0.45).toFixed(1)} Q ${(-torsoRx * 0.82).toFixed(1)} 0 ${(-torsoRx * 0.5).toFixed(1)} ${(torsoRy * 0.55).toFixed(1)}`}
              fill="none"
              stroke={p.furHighlight}
              strokeWidth="3.2"
              strokeLinecap="round"
              opacity="0.72"
            />
          )}
          {/* Subtle flank tabby stripes */}
          {p.hasStripes && (
            <g stroke={p.stripe} strokeWidth="3.2" strokeLinecap="round" opacity="0.52">
              <path d={`M ${(-torsoRx * 0.84).toFixed(1)} -8 Q ${(-torsoRx * 0.56).toFixed(1)} -5 ${(-torsoRx * 0.46).toFixed(1)} -9`} fill="none" />
              <path d={`M ${(-torsoRx * 0.88).toFixed(1)} 2 Q ${(-torsoRx * 0.58).toFixed(1)} 5 ${(-torsoRx * 0.48).toFixed(1)} 1`} fill="none" />
              <path d={`M ${(torsoRx * 0.84).toFixed(1)} -8 Q ${(torsoRx * 0.56).toFixed(1)} -5 ${(torsoRx * 0.46).toFixed(1)} -9`} fill="none" />
              <path d={`M ${(torsoRx * 0.88).toFixed(1)} 2 Q ${(torsoRx * 0.58).toFixed(1)} 5 ${(torsoRx * 0.48).toFixed(1)} 1`} fill="none" />
            </g>
          )}
        </g>

        {/* Front paws (articulated for walk trot, left/right swat, pounce, and stretch!) */}
        <g>
          <ellipse cx={pose.pawFLX} cy={pose.pawFLY} rx={8.8 + st * 2.5} ry={6.4 - st * 0.8} fill={p.fur} />
          <ellipse cx={pose.pawFRX} cy={pose.pawFRY} rx={8.8 + st * 2.5} ry={6.4 - st * 0.8} fill={p.fur} />
          {p.hasCreamChest ? (
            <>
              <ellipse cx={pose.pawFLX} cy={pose.pawFLY + 1.3} rx="5.6" ry="3.6" fill={p.belly} />
              <ellipse cx={pose.pawFRX} cy={pose.pawFRY + 1.3} rx="5.6" ry="3.6" fill={p.belly} />
            </>
          ) : (
            <>
              <path d={`M ${(pose.pawFLX - 2.5).toFixed(1)} ${(pose.pawFLY + 1.2).toFixed(1)} L ${(pose.pawFLX - 2.5).toFixed(1)} ${(pose.pawFLY + 4.2).toFixed(1)}`} stroke={p.furHighlight} strokeWidth="1.2" strokeLinecap="round" />
              <path d={`M ${(pose.pawFLX + 2.5).toFixed(1)} ${(pose.pawFLY + 1.2).toFixed(1)} L ${(pose.pawFLX + 2.5).toFixed(1)} ${(pose.pawFLY + 4.2).toFixed(1)}`} stroke={p.furHighlight} strokeWidth="1.2" strokeLinecap="round" />
              <path d={`M ${(pose.pawFRX - 2.5).toFixed(1)} ${(pose.pawFRY + 1.2).toFixed(1)} L ${(pose.pawFRX - 2.5).toFixed(1)} ${(pose.pawFRY + 4.2).toFixed(1)}`} stroke={p.furHighlight} strokeWidth="1.2" strokeLinecap="round" />
              <path d={`M ${(pose.pawFRX + 2.5).toFixed(1)} ${(pose.pawFRY + 1.2).toFixed(1)} L ${(pose.pawFRX + 2.5).toFixed(1)} ${(pose.pawFRY + 4.2).toFixed(1)}`} stroke={p.furHighlight} strokeWidth="1.2" strokeLinecap="round" />
            </>
          )}
        </g>

        {/* Articulated Head Group */}
        <g transform={`translate(${headCx.toFixed(1)}, ${headCy.toFixed(1)}) rotate(${pose.headRot.toFixed(1)})`}>
          {/* Left pointy ear */}
          <g transform={`translate(-21, -18) rotate(${pose.earLRot.toFixed(1)})`}>
            <path d="M -9 10 L -5 -19 Q -3 -24 2 -19 L 13 4 Z" fill={p.fur} strokeLinejoin="round" />
            <path d="M -4 6 L -2 -12 Q -1 -15 2 -12 L 8 2 Z" fill={p.innerEar} opacity="0.88" />
          </g>

          {/* Right pointy ear */}
          <g transform={`translate(21, -18) rotate(${pose.earRRot.toFixed(1)})`}>
            <path d="M 9 10 L 5 -19 Q 3 -24 -2 -19 L -13 4 Z" fill={p.fur} strokeLinejoin="round" />
            <path d="M 4 6 L 2 -12 Q 1 -15 -2 -12 L -8 2 Z" fill={p.innerEar} opacity="0.88" />
          </g>

          {/* Head cranium + soft cheeks */}
          <ellipse cx="0" cy="0" rx="31" ry="25.5" fill={p.fur} />
          <ellipse cx="-16" cy="7" rx="14" ry="11" fill={p.fur} />
          <ellipse cx="16" cy="7" rx="14" ry="11" fill={p.fur} />

          {/* Obsidian subtle crown specular sheen */}
          {!p.hasStripes && (
            <path
              d="M -13 -17 Q 0 -22 13 -17"
              fill="none"
              stroke={p.furHighlight}
              strokeWidth="2.8"
              strokeLinecap="round"
              opacity="0.78"
            />
          )}

          {/* Tabby forehead M-mark & cream muzzle */}
          {p.hasStripes && (
            <>
              <g stroke={p.stripe} strokeWidth="2.4" strokeLinecap="round" opacity="0.72">
                <path d="M 0 -20 L 0 -11" />
                <path d="M -7 -18 L -5 -10.5" />
                <path d="M 7 -18 L 5 -10.5" />
              </g>
              <ellipse cx="0" cy="11.5" rx="13.5" ry="8.5" fill={p.belly} />
            </>
          )}

          {/* Expressive Eyes */}
          <g transform={`translate(${(pose.eyeX * 3.2).toFixed(2)}, ${(pose.eyeY * 2.2).toFixed(2)})`}>
            {pose.eyeMode === "happy" ? (
              <g stroke={p.eyeIris} strokeWidth="3.2" strokeLinecap="round" fill="none">
                <path d="M -18.5 1 Q -12.5 -6.5 -6.5 1" />
                <path d="M 6.5 1 Q 12.5 -6.5 18.5 1" />
              </g>
            ) : pose.eyeMode === "sleep" ? (
              <g stroke={p.hasCreamChest ? "#7a3b14" : "#8b8f9e"} strokeWidth="2.6" strokeLinecap="round" fill="none">
                <path d="M -18 0.5 Q -12.5 5.5 -7 0.5" />
                <path d="M 7 0.5 Q 12.5 5.5 18 0.5" />
              </g>
            ) : pose.eyeMode === "dizzy" ? (
              <>
                <g transform={`translate(-12.5, -1) rotate(${spiralAngle.toFixed(1)})`}>
                  <circle r="7.5" fill={p.eyeIris} />
                  <path
                    d="M 0 0 C 1.5 -1.5 3.5 -0.5 3.5 1.5 C 3.5 4 -1 5 -3.5 3 C -6 1 -5 -4 -1 -5.2 C 3 -6.2 6 -3 5.5 1"
                    fill="none"
                    stroke={p.eyePupil}
                    strokeWidth="1.6"
                    strokeLinecap="round"
                  />
                </g>
                <g transform={`translate(12.5, -1) rotate(${(-spiralAngle).toFixed(1)})`}>
                  <circle r="7.5" fill={p.eyeIris} />
                  <path
                    d="M 0 0 C -1.5 -1.5 -3.5 -0.5 -3.5 1.5 C -3.5 4 1 5 3.5 3 C 6 1 5 -4 1 -5.2 C -3 -6.2 -6 -3 -5.5 1"
                    fill="none"
                    stroke={p.eyePupil}
                    strokeWidth="1.6"
                    strokeLinecap="round"
                  />
                </g>
              </>
            ) : (
              <>
                {/* Left eye */}
                <g transform={`translate(-12.5, -1) scale(1, ${eyeOpenScaleY.toFixed(3)})`}>
                  <ellipse cx="0" cy="0" rx={pose.eyeMode === "wide" ? 7.8 : 7.1} ry={pose.eyeMode === "wide" ? 8.2 : 7.4} fill={p.eyeIris} />
                  <ellipse
                    cx={pose.eyeX * 2.1}
                    cy={pose.eyeY * 1.7}
                    rx={pose.eyeMode === "wide" ? 4.4 : 3.5}
                    ry={pose.eyeMode === "wide" ? 5.6 : 5.2}
                    fill={p.eyePupil}
                  />
                  <circle cx={-2.2 + pose.eyeX * 1.1} cy={-2.6 + pose.eyeY * 0.9} r="2.0" fill="#ffffff" opacity="0.95" />
                  <circle cx={2.1 + pose.eyeX * 0.7} cy={2.2 + pose.eyeY * 0.7} r="0.95" fill="#ffffff" opacity="0.7" />
                </g>
                {/* Right eye */}
                <g transform={`translate(12.5, -1) scale(1, ${eyeOpenScaleY.toFixed(3)})`}>
                  <ellipse cx="0" cy="0" rx={pose.eyeMode === "wide" ? 7.8 : 7.1} ry={pose.eyeMode === "wide" ? 8.2 : 7.4} fill={p.eyeIris} />
                  <ellipse
                    cx={pose.eyeX * 2.1}
                    cy={pose.eyeY * 1.7}
                    rx={pose.eyeMode === "wide" ? 4.4 : 3.5}
                    ry={pose.eyeMode === "wide" ? 5.6 : 5.2}
                    fill={p.eyePupil}
                  />
                  <circle cx={-2.2 + pose.eyeX * 1.1} cy={-2.6 + pose.eyeY * 0.9} r="2.0" fill="#ffffff" opacity="0.95" />
                  <circle cx={2.1 + pose.eyeX * 0.7} cy={2.2 + pose.eyeY * 0.7} r="0.95" fill="#ffffff" opacity="0.7" />
                </g>
              </>
            )}
          </g>

          {/* Cute pink nose + tiny cat mouth */}
          <path d="M -3.2 7.2 Q 0 5.6 3.2 7.2 L 0 10.6 Z" fill={p.nose} />
          <path
            d="M -4.6 12.2 Q -2.3 14.8 0 11.4 Q 2.3 14.8 4.6 12.2"
            fill="none"
            stroke={p.hasCreamChest ? "#7a3b14" : "#c8ccd8"}
            strokeWidth="1.5"
            strokeLinecap="round"
            opacity="0.86"
          />

          {/* Delicate cheek whiskers */}
          <g stroke={p.whisker} strokeWidth="1.25" strokeLinecap="round" opacity="0.75">
            <path d="M -22 6 L -36 3.5" />
            <path d="M -23 10 L -37 10.5" />
            <path d="M -21 13.5 L -34 16.5" />
            <path d="M 22 6 L 36 3.5" />
            <path d="M 23 10 L 37 10.5" />
            <path d="M 21 13.5 L 34 16.5" />
          </g>
        </g>
      </g>

      {/* Floating Purr Hearts */}
      {pose.hearts.map((h) => {
        const progress = h.age / h.life;
        const alpha = progress < 0.2 ? progress / 0.2 : 1 - (progress - 0.2) / 0.8;
        return (
          <path
            key={h.id}
            d="M 0 3 C -3.5 -1 -7 1 -4.5 4.5 L 0 9 L 4.5 4.5 C 7 1 3.5 -1 0 3 Z"
            fill={h.color}
            opacity={clamp(alpha, 0, 1).toFixed(2)}
            transform={`translate(${h.x.toFixed(1)}, ${h.y.toFixed(1)}) scale(${h.scale.toFixed(2)})`}
          />
        );
      })}

      {/* Dizzy Orbiting Stars */}
      {pose.dizzy && (
        <g>
          {[0, 1, 2].map((idx) => {
            const ang = pose.t * 5.2 + (idx * Math.PI * 2) / 3;
            const sx = headCx + Math.cos(ang) * 28;
            const sy = headCy - 32 + Math.sin(ang) * 8;
            return (
              <path
                key={idx}
                d="M 0 -5 L 1.4 -1.4 L 5 0 L 1.4 1.4 L 0 5 L -1.4 1.4 L -5 0 L -1.4 -1.4 Z"
                fill="#fde047"
                stroke="#f59e0b"
                strokeWidth="0.6"
                transform={`translate(${sx.toFixed(1)}, ${sy.toFixed(1)}) scale(${(0.75 + 0.25 * Math.sin(ang)).toFixed(2)})`}
              />
            );
          })}
        </g>
      )}

      {/* Peaceful Sleep zZz Glyphs */}
      {pose.sleeping && (
        <g fontFamily="ui-rounded, system-ui, sans-serif" fontWeight="700" fill="#e2e8f0" stroke="#0f172a" strokeWidth="0.7">
          {[0, 1, 2].map((idx) => {
            const phase = (pose.t * 0.55 + idx * 0.33) % 1;
            const zx = headCx + 18 + idx * 9 + Math.sin(phase * Math.PI * 2) * 3;
            const zy = headCy - 8 - phase * 28;
            const alpha = Math.sin(phase * Math.PI);
            const fontSize = idx === 1 ? 13 : idx === 2 ? 15 : 10;
            return (
              <text key={idx} x={zx.toFixed(1)} y={zy.toFixed(1)} fontSize={fontSize} opacity={(alpha * 0.92).toFixed(2)}>
                {idx === 1 ? "Z" : "z"}
              </text>
            );
          })}
        </g>
      )}

      {/* Crisp Mini Comic Speech Bubble */}
      {pose.bubble && pose.bubbleAlpha > 0.02 && (
        <g
          transform={`translate(${(headCx + 24).toFixed(1)}, ${(headCy - 36).toFixed(1)})`}
          opacity={pose.bubbleAlpha.toFixed(2)}
        >
          <rect
            x="-22"
            y="-12"
            width="46"
            height="20"
            rx="10"
            fill="#ffffff"
            stroke="#18181b"
            strokeWidth="1.5"
          />
          <path d="M -8 7.5 L -12 13.5 L -2 7.5 Z" fill="#ffffff" stroke="#18181b" strokeWidth="1.3" strokeLinejoin="round" />
          <path d="M -9 7.2 L -1.5 7.2" stroke="#ffffff" strokeWidth="2.4" />
          <text
            x="1"
            y="1.5"
            textAnchor="middle"
            fontFamily="ui-rounded, system-ui, sans-serif"
            fontSize="9.5"
            fontWeight="700"
            fill="#18181b"
          >
            {pose.bubble}
          </text>
        </g>
      )}

      {/* Optional Procedural Bone-Rig Debug Overlay */}
      {showRig && (
        <g className="cat-rig-overlay" opacity="0.92">
          {/* Connecting bones */}
          <g stroke="#38bdf8" strokeWidth="1.5" strokeDasharray="3 2" fill="none">
            <line x1={hipX} y1={hipY} x2={spineX} y2={spineY} />
            <line x1={spineX} y1={spineY} x2={neckX} y2={neckY} />
            <line x1={neckX} y1={neckY} x2={headCx} y2={headCy} />
            <line x1={headCx} y1={headCy} x2={headCx - 24} y2={headCy - 32} />
            <line x1={headCx} y1={headCy} x2={headCx + 24} y2={headCy - 32} />
            <line x1={spineX} y1={spineY} x2={pose.pawFLX} y2={pose.pawFLY} />
            <line x1={spineX} y1={spineY} x2={pose.pawFRX} y2={pose.pawFRY} />
            <line x1={hipX} y1={hipY} x2={pose.pawBLX} y2={pose.pawBLY} />
            <line x1={hipX} y1={hipY} x2={pose.pawBRX} y2={pose.pawBRY} />
            <polyline
              points={`${hipX},${hipY} ${pose.tailM1X},${pose.tailM1Y} ${pose.tailM2X},${pose.tailM2Y} ${pose.tailTipX},${pose.tailTipY}`}
              stroke="#f472b6"
            />
          </g>
          {/* Joint nodes */}
          {[
            { x: hipX, y: hipY, c: "#34d399" },
            { x: spineX, y: spineY, c: "#38bdf8" },
            { x: neckX, y: neckY, c: "#38bdf8" },
            { x: headCx, y: headCy, c: "#facc15" },
            { x: headCx - 24, y: headCy - 32, c: "#facc15" },
            { x: headCx + 24, y: headCy - 32, c: "#facc15" },
            { x: pose.pawFLX, y: pose.pawFLY, c: "#34d399" },
            { x: pose.pawFRX, y: pose.pawFRY, c: "#34d399" },
            { x: pose.pawBLX, y: pose.pawBLY, c: "#34d399" },
            { x: pose.pawBRX, y: pose.pawBRY, c: "#34d399" },
            { x: pose.tailM1X, y: pose.tailM1Y, c: "#f472b6" },
            { x: pose.tailM2X, y: pose.tailM2Y, c: "#f472b6" },
            { x: pose.tailTipX, y: pose.tailTipY, c: "#f472b6" },
          ].map((j, i) => (
            <circle key={i} cx={j.x} cy={j.y} r="2.7" fill={j.c} stroke="#0f172a" strokeWidth="1" />
          ))}
        </g>
      )}
    </svg>
  );
}

/** Crisp instant mini preview for Settings & Desktop Crew cards (zero WebGL cost). */
export function CatPreview({
  character,
  size,
}: {
  character: Character;
  size: number;
}) {
  const showRig = useCatShowRig();
  const filterId = useId().replace(/:/g, "");
  const variant: CatVariant = character.catVariant ?? (character.id.includes("tabby") ? "tabby" : "obsidian");
  const pose = defaultPose("idle", false);

  return (
    <span className="companion-preview" aria-hidden="true" style={{ width: size, height: size }}>
      <CatSvg variant={variant} pose={pose} showRig={showRig} size={Math.round(size * 0.96)} filterId={`cat-prev-${filterId}`} />
    </span>
  );
}

export function CatCompanion({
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
  const variant: CatVariant = character.catVariant ?? (character.id.includes("tabby") ? "tabby" : "obsidian");
  const size = character.catSize ?? 174;
  const foot = character.footY ?? 0.87;
  const showRig = useCatShowRig();
  const filterId = useId().replace(/:/g, "");

  const boxRef = useRef<HTMLDivElement>(null);
  const [pose, setPose] = useState<RenderPose>(() => defaultPose(state, error));

  const live = useRef({ state, running, still, error, variant });
  live.current = { state, running, still, error, variant };

  // Mutable simulation state kept in a ref so the 60fps loop allocates minimally
  const sim = useRef({
    t: 0,
    lastActivityAt: performance.now(),
    cursorX: 0,
    cursorY: 0,
    hovering: false,
    petScore: 0,
    lastCursorX: 0,
    // Springs
    headX: { v: 0, vel: 0 } as Spring,
    headY: { v: 0, vel: 0 } as Spring,
    headRot: { v: 0, vel: 0 } as Spring,
    earL: { v: 0, vel: 0 } as Spring,
    earR: { v: 0, vel: 0 } as Spring,
    eyeX: { v: 0, vel: 0 } as Spring,
    eyeY: { v: 0, vel: 0 } as Spring,
    squashX: { v: 1, vel: 0 } as Spring,
    squashY: { v: 1, vel: 0 } as Spring,
    bodyY: { v: 0, vel: 0 } as Spring,
    bodyLean: { v: 0, vel: 0 } as Spring,
    sleepAmt: { v: 0, vel: 0 } as Spring,
    stretchAmt: { v: 0, vel: 0 } as Spring,
    // Blink & ear twitch
    nextBlinkAt: 2.2,
    blinkProg: 0,
    nextEarTwitchAt: 4.5,
    earTwitchSide: 0,
    earTwitchLeft: 0,
    // Interactive timers (seconds remaining)
    swatL: 0,
    swatR: 0,
    pounce: 0,
    stretchUntil: 0,
    purrUntil: 0,
    dizzyUntil: 0,
    tumbleAngle: 0,
    // Drag shake detection
    prevVxSign: 0,
    shakeReversals: [] as { t: number; speed: number }[],
    walkPhase: 0,
    // Speech bubble
    bubbleText: null as string | null,
    bubbleUntil: 0,
    // Yarn ball physics
    yarnVisibleUntil: 0,
    yarnX: 138,
    yarnY: 143,
    yarnVx: 0,
    yarnRot: 0,
    // Purr hearts
    nextHeartId: 1,
    heartSpawnCooldown: 0,
    hearts: [] as HeartParticle[],
    // Track previous Sidekix state for transitions
    prevState: state as StateName,
    prevError: error,
    wasSleeping: false,
  });

  const showBubble = (text: string, durationSec = 1.35) => {
    const s = sim.current;
    s.bubbleText = text;
    s.bubbleUntil = s.t + durationSec;
  };

  const spawnHeart = (cx: number, cy: number) => {
    const s = sim.current;
    const colors = ["#fb7185", "#f472b6", "#fda4af", "#fbbf24"];
    s.hearts.push({
      id: s.nextHeartId++,
      x: cx + (Math.random() - 0.5) * 34,
      y: cy - 10 + (Math.random() - 0.5) * 10,
      vx: (Math.random() - 0.5) * 18,
      vy: -26 - Math.random() * 18,
      age: 0,
      life: 1.05 + Math.random() * 0.45,
      scale: 0.7 + Math.random() * 0.55,
      color: colors[s.nextHeartId % colors.length],
    });
    if (s.hearts.length > 10) s.hearts.shift();
  };

  const wakeAndStretch = () => {
    const s = sim.current;
    s.lastActivityAt = performance.now();
    if (s.wasSleeping || s.sleepAmt.v > 0.35) {
      s.wasSleeping = false;
      s.stretchUntil = s.t + 1.35;
      showBubble("meow~", 1.1);
      if (canPlaySound()) playCatChirp(live.current.variant);
    }
  };

  const triggerAction = (action: CatAction) => {
    const s = sim.current;
    s.lastActivityAt = performance.now();
    if (action === "meow") {
      s.squashX.vel += 2.2;
      s.squashY.vel -= 2.4;
      showBubble("meow~", 1.35);
      if (canPlaySound()) playCatMeow(live.current.variant);
    } else if (action === "purr") {
      s.purrUntil = s.t + 2.4;
      showBubble("purr~", 1.4);
      spawnHeart(90, 56);
      if (canPlaySound()) playCatPurr(900);
    } else if (action === "swat") {
      s.swatL = 0.38;
      s.yarnVisibleUntil = s.t + 6.5;
      s.yarnVx = 95 * (s.yarnX > 90 ? -1 : 1);
      if (canPlaySound()) playCatChirp(live.current.variant);
    } else if (action === "pounce") {
      s.pounce = 0.52;
      s.bodyY.vel -= 210;
      s.squashY.vel += 3.5;
      s.squashX.vel -= 2.4;
      s.yarnVisibleUntil = s.t + 6.5;
      s.yarnVx = (Math.random() > 0.5 ? 1 : -1) * 115;
      showBubble("meow!", 1.1);
      if (canPlaySound()) playCatChirp(live.current.variant);
    } else if (action === "stretch") {
      s.stretchUntil = s.t + 1.6;
      s.purrUntil = Math.max(s.purrUntil, s.t + 1.5);
      spawnHeart(90, 58);
      if (canPlaySound()) playCatPurr(650);
    } else if (action === "sleep") {
      s.lastActivityAt = performance.now() - IDLE_SLEEP_MS - 1000;
      s.purrUntil = 0;
      s.dizzyUntil = 0;
    } else if (action === "dizzy") {
      s.dizzyUntil = s.t + 2.4;
      s.tumbleAngle = 360;
      showBubble("@_@", 1.3);
    }
  };

  // Subscribe to imperative Settings actions
  useEffect(() => {
    actionListeners.add(triggerAction);
    return () => {
      actionListeners.delete(triggerAction);
    };
  });

  // React to Sidekix state & error transitions
  useEffect(() => {
    const s = sim.current;
    const prev = s.prevState;
    s.prevState = state;
    const prevErr = s.prevError;
    s.prevError = error;

    if (error && !prevErr) {
      s.lastActivityAt = performance.now();
      s.bodyY.vel -= 140;
      s.squashX.vel += 2.6;
      s.squashY.vel -= 2.4;
      showBubble("!", 1.3);
      return;
    }

    if (state !== "idle") {
      wakeAndStretch();
    }

    if (state === "listening" && prev !== "listening") {
      showBubble("meow~", 1.15);
      s.squashY.vel += 1.8;
      if (canPlaySound()) playCatChirp(live.current.variant);
    } else if (state === "thinking" && prev !== "thinking") {
      s.yarnVisibleUntil = s.t + 8;
      s.yarnVx = -55;
    } else if (state === "idle" && (prev === "thinking" || prev === "talking")) {
      // Reply finished ("done") -> joyful stretch + happy eyes + purr hearts!
      s.stretchUntil = s.t + 1.55;
      s.purrUntil = s.t + 2.1;
      spawnHeart(90, 56);
      spawnHeart(102, 62);
      showBubble("purr~", 1.25);
      if (canPlaySound()) playCatPurr(750);
    }
  }, [state, error]);

  // Passive window-level pointer listeners (never intercept .orb-hit clicks, drags, or right-click menu!)
  useEffect(() => {
    const onMove = (ev: PointerEvent) => {
      const box = boxRef.current?.getBoundingClientRect();
      if (!box || box.width <= 0 || box.height <= 0) return;
      const nx = clamp(((ev.clientX - box.left) / box.width - 0.5) * 2, -1, 1);
      const ny = clamp(((ev.clientY - box.top) / box.height - 0.5) * 2, -1, 1);
      const s = sim.current;
      const dx = Math.abs(nx - s.lastCursorX);
      s.lastCursorX = nx;
      s.cursorX = nx;
      s.cursorY = ny;

      const inside =
        ev.clientX >= box.left &&
        ev.clientX <= box.right &&
        ev.clientY >= box.top &&
        ev.clientY <= box.bottom;
      s.hovering = inside;

      if (inside) {
        wakeAndStretch();
        s.yarnVisibleUntil = Math.max(s.yarnVisibleUntil, s.t + 5.5);
        // Gentle back-and-forth petting across the cat's head triggers purr!
        if (ny < 0.25 && dx > 0.03 && dx < 0.35 && !motionFx.moving) {
          s.petScore += dx;
          if (s.petScore > 1.35) {
            s.petScore = 0;
            s.purrUntil = Math.max(s.purrUntil, s.t + 2.1);
            spawnHeart(90, 56);
            if (canPlaySound()) playCatPurr(750);
          }
        }
      }
    };

    const onLeave = () => {
      sim.current.hovering = false;
    };

    const onPointerDown = (ev: PointerEvent) => {
      const s = sim.current;
      wakeAndStretch();
      if (ev.button === 0) {
        // Left click -> front-left paw swat + yarn bat!
        s.swatL = 0.34;
        s.yarnVisibleUntil = s.t + 6.5;
        s.yarnVx = s.yarnX < 90 ? 85 : -85;
      } else if (ev.button === 2) {
        // Right click -> front-right paw swat (context menu remains untouched!)
        s.swatR = 0.36;
        s.yarnVisibleUntil = s.t + 6.5;
        s.yarnVx = -90;
      } else if (ev.button === 1) {
        // Middle click -> joyful both-paw pounce!
        triggerAction("pounce");
      }
    };

    const onDblClick = () => {
      triggerAction("pounce");
    };

    window.addEventListener("pointermove", onMove, { passive: true });
    window.addEventListener("pointerdown", onPointerDown, { passive: true });
    window.addEventListener("dblclick", onDblClick, { passive: true });
    document.documentElement.addEventListener("pointerleave", onLeave);
    return () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerdown", onPointerDown);
      window.removeEventListener("dblclick", onDblClick);
      document.documentElement.removeEventListener("pointerleave", onLeave);
    };
  }, []);

  // Main 60fps spring-kinematics loop (stops completely when paused or prefers-reduced-motion)
  useEffect(() => {
    if (!running || still) {
      setPose(defaultPose(state, error));
      return;
    }

    let raf = 0;
    let lastTs = performance.now();

    const step = (now: number) => {
      raf = requestAnimationFrame(step);
      const dt = Math.min(0.05, Math.max(0.001, (now - lastTs) / 1000));
      lastTs = now;

      const s = sim.current;
      const curState = live.current.state;
      const isErr = live.current.error;
      s.t += dt;
      s.petScore = Math.max(0, s.petScore - dt * 0.45);

      // --- Drag velocity & gentle/hard shake detection ---
      const vx = motionFx.vx;
      const vy = motionFx.vy;
      const speed = Math.hypot(vx, vy);
      const dragging = motionFx.moving && speed > 18;
      if (dragging) {
        s.lastActivityAt = now;
        const sign = vx > 90 ? 1 : vx < -90 ? -1 : 0;
        if (sign !== 0 && s.prevVxSign !== 0 && sign !== s.prevVxSign) {
          s.shakeReversals.push({ t: s.t, speed });
        }
        if (sign !== 0) s.prevVxSign = sign;
        // Prune reversals older than 0.65s
        s.shakeReversals = s.shakeReversals.filter((r) => s.t - r.t < 0.65);
        if (s.shakeReversals.length >= 3) {
          const avgSpeed = s.shakeReversals.reduce((acc, r) => acc + r.speed, 0) / s.shakeReversals.length;
          s.shakeReversals = [];
          if (avgSpeed >= 780) {
            // Hard shake -> Spin & tumble with dizzy spiral eyes!
            s.dizzyUntil = s.t + 2.5;
            s.tumbleAngle = 360;
            showBubble("@_@", 1.3);
          } else if (avgSpeed >= 210) {
            // Gentle shake -> Purr & turn with floating hearts!
            s.purrUntil = s.t + 2.4;
            showBubble("purr~", 1.35);
            spawnHeart(90, 56);
            if (canPlaySound()) playCatPurr(850);
          }
        }
      } else {
        s.prevVxSign = 0;
      }

      // --- Mode flags ---
      const isDizzy = s.t < s.dizzyUntil;
      const isPurring = !isDizzy && s.t < s.purrUntil;
      const isStretching = !isDizzy && s.t < s.stretchUntil;
      const isListening = curState === "listening";
      const isWorking = curState === "thinking" || curState === "walking";
      const isTalking = curState === "talking";
      const shouldSleep =
        curState === "idle" &&
        !isErr &&
        !isDizzy &&
        !isPurring &&
        !dragging &&
        !s.hovering &&
        now - s.lastActivityAt > IDLE_SLEEP_MS;
      if (shouldSleep) s.wasSleeping = true;

      // Decay action timers
      s.swatL = Math.max(0, s.swatL - dt);
      s.swatR = Math.max(0, s.swatR - dt);
      s.pounce = Math.max(0, s.pounce - dt);
      if (s.tumbleAngle > 0.5) {
        s.tumbleAngle = Math.max(0, s.tumbleAngle - dt * 560);
      } else {
        s.tumbleAngle = 0;
      }

      // --- Natural blinking ---
      if (s.t >= s.nextBlinkAt) {
        s.blinkProg += dt * 7.5;
        if (s.blinkProg >= 2) {
          s.blinkProg = 0;
          s.nextBlinkAt = s.t + 2.4 + Math.random() * 3.8;
        }
      }
      const blink = s.blinkProg > 0 ? Math.sin(Math.min(1, s.blinkProg / 2) * Math.PI) : 0;

      // --- Occasional playful ear twitch ---
      if (s.t >= s.nextEarTwitchAt) {
        s.earTwitchSide = Math.random() > 0.5 ? 1 : -1;
        s.earTwitchLeft = 0.28;
        s.nextEarTwitchAt = s.t + 3.2 + Math.random() * 5.2;
      }
      s.earTwitchLeft = Math.max(0, s.earTwitchLeft - dt);
      const earTwitchWave = s.earTwitchLeft > 0 ? Math.sin((s.earTwitchLeft / 0.28) * Math.PI * 2) * 14 : 0;

      // --- Spring targets ---
      const sleepAmt = stepSpring(s.sleepAmt, shouldSleep ? 1 : 0, 26, 7.5, dt);
      const stretchAmt = stepSpring(s.stretchAmt, isStretching ? 1 : 0, 38, 8.5, dt);

      const targetHeadX = shouldSleep ? -5 : clamp(s.cursorX * 7 + (dragging ? clamp(vx / 110, -8, 8) : 0), -10, 10);
      const targetHeadY = shouldSleep
        ? 4
        : isListening
          ? -4
          : isTalking
            ? Math.sin(s.t * 14) * 2.8
            : clamp(s.cursorY * 4.5, -5, 5);
      const targetHeadRot = shouldSleep
        ? -8
        : isErr
          ? 9
          : isWorking
            ? -9 + Math.sin(s.t * 3.8) * 5
            : isPurring
              ? Math.sin(s.t * 5.5) * 7
              : clamp(s.cursorX * 8, -10, 10);

      const headX = stepSpring(s.headX, targetHeadX, 95, 11, dt);
      const headY = stepSpring(s.headY, targetHeadY, 95, 11, dt);
      const headRot = stepSpring(s.headRot, targetHeadRot, 85, 10, dt);

      const targetEarL = isErr || isDizzy ? -28 : isListening ? 11 : shouldSleep ? -10 : s.earTwitchSide < 0 ? earTwitchWave : 0;
      const targetEarR = isErr || isDizzy ? 28 : isListening ? -11 : shouldSleep ? 10 : s.earTwitchSide > 0 ? -earTwitchWave : 0;
      const earLRot = stepSpring(s.earL, targetEarL, 140, 12, dt);
      const earRRot = stepSpring(s.earR, targetEarR, 140, 12, dt);

      const eyeX = stepSpring(s.eyeX, shouldSleep ? 0 : s.cursorX, 110, 13, dt);
      const eyeY = stepSpring(s.eyeY, shouldSleep ? 0 : s.cursorY, 110, 13, dt);

      // Breathing + squash & stretch
      const breathe = Math.sin(s.t * (shouldSleep ? 1.65 : 2.7)) * (shouldSleep ? 0.038 : 0.025);
      const bodyScaleX = stepSpring(s.squashX, 1 + breathe, 120, 10, dt);
      const bodyScaleY = stepSpring(s.squashY, 1 - breathe * 0.85, 120, 10, dt);
      const bodyY = stepSpring(s.bodyY, isWorking ? 2.5 : 0, 130, 11, dt);
      const bodyLean = stepSpring(s.bodyLean, dragging ? clamp(vx / 480, -1, 1) : 0, 80, 10, dt);

      // --- Walk / Run trot cycle when dragging or working ---
      const trotSpeed = dragging ? clamp(speed / 52, 6, 20) : isWorking ? 7.5 : 0;
      s.walkPhase += dt * trotSpeed;
      const trotAmp = dragging ? clamp(speed / 120, 3, 10) : 0;
      const flWalkY = -Math.max(0, Math.sin(s.walkPhase)) * trotAmp;
      const frWalkY = -Math.max(0, Math.sin(s.walkPhase + Math.PI)) * trotAmp;
      const blWalkY = -Math.max(0, Math.sin(s.walkPhase + Math.PI * 0.5)) * trotAmp * 0.8;
      const brWalkY = -Math.max(0, Math.sin(s.walkPhase + Math.PI * 1.5)) * trotAmp * 0.8;

      // Playful paw batting when working/thinking
      const workBatL = isWorking ? Math.max(0, Math.sin(s.t * 6.5)) * 12 : 0;
      const workBatR = isWorking ? Math.max(0, Math.sin(s.t * 6.5 + Math.PI)) * 10 : 0;

      // Swat arcs on click
      const swatLArc = s.swatL > 0 ? Math.sin((s.swatL / 0.34) * Math.PI) : 0;
      const swatRArc = s.swatR > 0 ? Math.sin((s.swatR / 0.36) * Math.PI) : 0;
      const pounceArc = s.pounce > 0 ? Math.sin((s.pounce / 0.52) * Math.PI) : 0;

      const pawFLX = 77 - swatLArc * 15 - stretchAmt * 9 - pounceArc * 4 + bodyLean * 5;
      const pawFLY = 145 + bodyY + flWalkY - swatLArc * 22 - workBatL - pounceArc * 16 + stretchAmt * 2;
      const pawFRX = 103 + swatRArc * 15 + stretchAmt * 9 + pounceArc * 4 + bodyLean * 5;
      const pawFRY = 145 + bodyY + frWalkY - swatRArc * 22 - workBatR - pounceArc * 16 + stretchAmt * 2;
      const pawBLX = 70 + bodyLean * 2;
      const pawBLY = 144 + bodyY + blWalkY;
      const pawBRX = 110 + bodyLean * 2;
      const pawBRY = 144 + bodyY + brWalkY;

      // --- Multi-segment Bezier tail ---
      const tailFreq = isWorking ? 5.8 : isPurring ? 3.8 : dragging ? 7.5 : shouldSleep ? 0.9 : 2.1;
      const tailAmp = isWorking ? 14 : isListening ? 5 : shouldSleep ? 3 : 10;
      const wag1 = Math.sin(s.t * tailFreq) * tailAmp;
      const wag2 = Math.sin(s.t * tailFreq - 0.8) * (tailAmp * 1.35);

      const tailM1X = shouldSleep ? 54 : 44 + wag1 * 0.45;
      const tailM1Y = shouldSleep ? 146 : isListening ? 112 : 122 + bodyY;
      const tailM2X = shouldSleep ? 76 : isListening ? 46 + wag1 * 0.35 : 34 + wag1 * 0.7;
      const tailM2Y = shouldSleep ? 152 : isListening ? 82 : 95 + bodyY;
      const tailTipX = shouldSleep ? 102 + wag1 * 0.3 : isListening ? 54 + wag2 * 0.35 : 44 + wag2;
      const tailTipY = shouldSleep ? 146 : isListening ? 58 : 76 + bodyY - stretchAmt * 14;

      // --- Playful Yarn Ball physics ---
      const yarnVisible = s.t < s.yarnVisibleUntil && !shouldSleep;
      if (yarnVisible) {
        if (isWorking && Math.abs(s.yarnVx) < 12) {
          s.yarnVx = (s.yarnX > 126 ? -1 : 1) * 48;
        }
        s.yarnX += s.yarnVx * dt;
        s.yarnRot += (s.yarnVx * dt) * 6.5;
        s.yarnVx *= Math.exp(-1.9 * dt);
        if (s.yarnX < 32) {
          s.yarnX = 32;
          s.yarnVx = Math.abs(s.yarnVx) * 0.72;
        } else if (s.yarnX > 152) {
          s.yarnX = 152;
          s.yarnVx = -Math.abs(s.yarnVx) * 0.72;
        }
      }

      // --- Purr hearts spawning & stepping ---
      if (isPurring) {
        s.heartSpawnCooldown -= dt;
        if (s.heartSpawnCooldown <= 0) {
          s.heartSpawnCooldown = 0.42;
          spawnHeart(90 + headX, 56 + headY);
        }
      }
      for (let i = s.hearts.length - 1; i >= 0; i--) {
        const h = s.hearts[i];
        h.age += dt;
        h.x += h.vx * dt + Math.sin(s.t * 4 + h.id) * 8 * dt;
        h.y += h.vy * dt;
        if (h.age >= h.life) s.hearts.splice(i, 1);
      }

      // --- Speech bubble fade ---
      const bubbleRem = s.bubbleUntil - s.t;
      const bubbleAlpha = bubbleRem > 0 ? clamp(bubbleRem / 0.35, 0, 1) : 0;

      const eyeMode: RenderPose["eyeMode"] = isDizzy
        ? "dizzy"
        : shouldSleep && sleepAmt > 0.65
          ? "sleep"
          : isPurring || isStretching || (isTalking && Math.sin(s.t * 4) > 0.35)
            ? "happy"
            : isListening
              ? "wide"
              : "normal";

      setPose({
        t: s.t,
        headX,
        headY,
        headRot,
        earLRot,
        earRRot,
        eyeX,
        eyeY,
        blink,
        bodyScaleX,
        bodyScaleY,
        bodyY,
        bodyLean,
        tumbleRot: s.tumbleAngle,
        pawFLX,
        pawFLY,
        pawFRX,
        pawFRY,
        pawBLX,
        pawBLY,
        pawBRX,
        pawBRY,
        tailM1X,
        tailM1Y,
        tailM2X,
        tailM2Y,
        tailTipX,
        tailTipY,
        sleepAmt,
        stretchAmt,
        eyeMode,
        purring: isPurring,
        dizzy: isDizzy,
        sleeping: shouldSleep && sleepAmt > 0.65,
        bubble: bubbleAlpha > 0.02 ? s.bubbleText : null,
        bubbleAlpha,
        yarnVisible,
        yarnX: s.yarnX,
        yarnY: 143,
        yarnRot: s.yarnRot,
        hearts: s.hearts.slice(),
      });
    };

    raf = requestAnimationFrame(step);
    return () => cancelAnimationFrame(raf);
  }, [running, still, state, error]);

  const top = Math.round(FOOT - size * foot);
  const left = Math.round((WINDOW - size) / 2);

  return (
    <div
      ref={boxRef}
      className="char-cat"
      style={{
        position: "absolute",
        top,
        left,
        width: size,
        height: size,
        pointerEvents: "none",
      }}
    >
      <CatSvg variant={variant} pose={pose} showRig={showRig} size={size} filterId={`cat-main-${filterId}`} />
    </div>
  );
}
