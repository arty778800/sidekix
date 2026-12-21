// Companion-to-chat morph, driven on the ONE companion element (.orb-slot).
//
// Open: the chat panel grows upward from its bottom edge while the single companion rises
// with it, staying in the open space above the panel's moving top edge. At the top his whole
// body is visible above the panel's top border for a moment, then he plops down (small squash
// and stretch) to rest behind the opaque panel with about 85% of him showing above the border.
// Close: the panel squishes down toward its bottom edge while he rides it back down to his spot.
//
// Both are driven from the same requestAnimationFrame loop through CSS variables on <html>:
// --peek-shift (window px, applied to .orb-slot), --peek-sx / --peek-sy (squash on .orb-visual),
// --panel-sy / --panel-sx (the panel's grow / squish, origin at its bottom edge).
// No clip-path and no top-layer switching: the opaque panel itself hides the tucked part.

import { useLayoutEffect, useRef } from "react";
import type { Character } from "./characters/registry";

/** Slot-local y of the companion's foot (arrange.rs SLOT_FOOT). */
const SLOT_FOOT = 152;
/** Share of the companion left showing above the panel's top border at rest. */
const SHOW_FRACTION = 0.85;
const RISE_MS = 440;
const HOLD_MS = 120;
const PLOP_MS = 360;
const CLOSE_MS = 300;
/** Panel open: uniform jelly-spring scale + lift + fade, ~440 ms. */
const OPEN_MS = 440;
const OPEN_SCALE = 0.76;
const LIFT_PX = 26;
/** Panel close: UI clears first, then a steep uniform collapse toward the companion, done by ~280 ms. */
const CLOSE_DELAY_MS = 40;
const CLOSE_COLLAPSE_MS = 240;
const CLOSE_SCALE = 0.72;
const CLOSE_LIFT = 22 / 26;
/** Gap kept between his feet and the panel's moving top edge while rising. */
const FEET_GAP = 3;

type Phase = "idle" | "open" | "rest" | "closing";

const clamp = (v: number, lo: number, hi: number) => Math.max(lo, Math.min(hi, v));
const lerp = (a: number, b: number, t: number) => a + (b - a) * t;
const easeOutCubic = (t: number) => 1 - Math.pow(1 - t, 3);
const easeInOutCubic = (t: number) => (t < 0.5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2);
/** Lands past the target and settles back: the plop. */
/** CSS cubic-bezier(x1, y1, x2, y2) evaluated for progress x. */
function cubicBezier(x1: number, y1: number, x2: number, y2: number) {
  const cx = 3 * x1;
  const bx = 3 * (x2 - x1) - cx;
  const ax = 1 - cx - bx;
  const cy = 3 * y1;
  const by = 3 * (y2 - y1) - cy;
  const ay = 1 - cy - by;
  const sx = (t: number) => ((ax * t + bx) * t + cx) * t;
  const sy = (t: number) => ((ay * t + by) * t + cy) * t;
  const dx = (t: number) => (3 * ax * t + 2 * bx) * t + cx;
  return (x: number) => {
    if (x <= 0) return 0;
    if (x >= 1) return 1;
    let t = x;
    for (let i = 0; i < 8; i++) {
      const err = sx(t) - x;
      if (Math.abs(err) < 1e-5) break;
      const d = dx(t);
      if (Math.abs(d) < 1e-6) break;
      t -= err / d;
    }
    return sy(t);
  };
}
/** Open: subtle spring-like settle (cubic-bezier(0.22, 1.06, 0.36, 1)). */
const easeOpen = cubicBezier(0.2, 1.16, 0.32, 1);
/** Close: quick ease-in (cubic-bezier(0.4, 0, 0.85, 0.6)). */
const easeClose = cubicBezier(0.55, 0.05, 0.85, 0.18);
/** Lift offset: toward the companion. Up-opening chat has him below the panel, so +y. */
function lift(up: boolean, k: number) {
  return (up ? 1 : -1) * LIFT_PX * k;
}

function easeOutBack(t: number, overshoot = 1.35) {
  const c = overshoot + 1;
  return 1 + c * Math.pow(t - 1, 3) + overshoot * Math.pow(t - 1, 2);
}

/** Height of the drawn companion above its foot, slot px at 100% (manifest geometry). */
export function companionBodyHeight(c: Character): number {
  const foot = (fallback: number) => (typeof c.footY === "number" && c.footY > 0 ? Math.min(c.footY, 1.05) : fallback);
  switch (c.type) {
    case "fluffy":
      return (c.fluffySize ?? 192) * foot(0.83) + 6;
    case "avatar":
      return (c.avatarSize ?? 120) * foot(0.9);
    case "inok":
      return (c.inokSize ?? 168) * foot(0.87) + 4;
    case "winkfold":
      return (c.winkfoldSize ?? 124) * foot(0.94) + 2;
    case "visi":
      return (c.visiSize ?? 188) * foot(0.9);
    case "tension":
      return (c.tensionSize ?? 184) * foot(0.9);
    case "still":
      return c.height ?? 132;
    case "sprite":
      return (c.cell ?? 128) * (c.scale ?? 1);
    case "lottie":
      return c.artBox?.h && c.comp ? (c.artBox.h / c.comp[1]) * (c.artWidth ?? 150) + 8 : 140;
    default:
      // Sidekix's own orb: centre 96, radius 62 in the 192 px window.
      return 126;
  }
}

function cssNum(name: string, fallback: number) {
  const v = parseFloat(getComputedStyle(document.documentElement).getPropertyValue(name));
  return Number.isFinite(v) ? v : fallback;
}

interface Geom {
  zoom: number;
  slotTop0: number;
  /** Foot in the window with no shift, logical px. The slot scales around its foot, so this is
   *  slotTop0 + 152 at every companion size. */
  foot0: number;
  panelTop: number;
  panelH: number;
  panelBottom: number;
  body: number;
  /** Chat opened upward (panel above the companion, companion on the taskbar). */
  up: boolean;
  apex: number;
  rest: number;
}

function geometry(character: Character): Geom | null {
  const slotTop0 = cssNum("--lay-slot-top", NaN);
  const panelTop = cssNum("--lay-panel-y", NaN);
  const panelH = cssNum("--lay-panel-h", NaN);
  if (!Number.isFinite(slotTop0) || !Number.isFinite(panelTop) || !Number.isFinite(panelH) || panelH <= 0) return null;
  const zoom = cssNum("--companion-scale", 1);
  const foot0 = slotTop0 + SLOT_FOOT;
  const body = companionBodyHeight(character) * zoom;
  // Apex: his whole body just above the panel's top border, never above the window top.
  let apex = panelTop - FEET_GAP - foot0;
  const topAtApex = foot0 + apex - body;
  if (topAtApex < 2) apex += 2 - topAtApex;
  // Rest: about 64% showing above the border, the rest tucked behind the opaque panel.
  const rest = panelTop + (1 - SHOW_FRACTION) * body - foot0;
  const up = !!document.querySelector(".app.is-up");
  return { zoom, slotTop0, foot0, panelTop, panelH, panelBottom: panelTop + panelH, body, up, apex, rest };
}

const root = () => document.documentElement;

function setVar(name: string, value: string) {
  root().style.setProperty(name, value);
}

function setShift(shift: number) {
  setVar("--peek-shift", shift.toFixed(2) + "px");
}

/** Uniform panel transform: scale s on both axes, lift ty px, opacity op. */
function setPanel(s: number, ty: number, op: number) {
  setVar("--panel-s", s.toFixed(4));
  setVar("--panel-ty", ty.toFixed(2) + "px");
  setVar("--panel-op", clamp(op, 0, 1).toFixed(4));
}

function setSquash(sx: number, sy: number) {
  setVar("--peek-sx", sx.toFixed(3));
  setVar("--peek-sy", sy.toFixed(3));
}

function setMorphClass(on: boolean) {
  root().classList.toggle("is-peek-morph", on);
}

function clearAll() {
  const s = root().style;
  for (const name of ["--peek-shift", "--peek-sx", "--peek-sy", "--panel-s", "--panel-ty", "--panel-op"]) s.removeProperty(name);
  setMorphClass(false);
}

/**
 * Drives the morph. "chat" is true while the window is in chat mode, "open" while the chat
 * panel is asked to show. Opening runs rise, hold, plop; closing runs the ride down.
 */
export function usePeekMorph(chat: boolean, open: boolean, character: Character) {
  const phase = useRef<Phase>("idle");
  const raf = useRef(0);
  const timers = useRef<number[]>([]);
  const shift = useRef(0);
  const geom = useRef<Geom | null>(null);
  const charRef = useRef(character);
  charRef.current = character;

  // Layout effect: runs before the browser paints, so the panel never flashes at full size.
  useLayoutEffect(() => {
    const stop = () => {
      cancelAnimationFrame(raf.current);
      timers.current.forEach((t) => window.clearTimeout(t));
      timers.current = [];
    };
    const reduce = window.matchMedia("(prefers-reduced-motion: reduce)").matches;

    if (chat && open) {
      if (phase.current === "open" || phase.current === "rest") return;
      stop();
      const resuming = phase.current === "closing";
      phase.current = "open";
      if (!reduce && !resuming) {
        // Before the first paint of the chat: panel small, lifted toward the companion, invisible.
        setMorphClass(true);
        setPanel(OPEN_SCALE, lift(!!document.querySelector(".app.is-up"), 1), 0);
        setShift(shift.current);
      }
      const begin = (tries: number) => {
        const g = document.querySelector(".orb-panel[data-laid='1']") ? geometry(charRef.current) : null;
        if (!g) {
          if (tries < 120) raf.current = requestAnimationFrame(() => begin(tries + 1));
          return;
        }
        geom.current = g;
        if (reduce) {
          setMorphClass(false);
          shift.current = g.rest;
          setShift(g.rest);
          phase.current = "rest";
          return;
        }
        setMorphClass(true);
        const from = shift.current;
        // Resume from wherever a close left the panel.
        const sFrom = resuming ? cssNum("--panel-s", OPEN_SCALE) : OPEN_SCALE;
        const tyFrom = resuming ? cssNum("--panel-ty", lift(g.up, 1)) : lift(g.up, 1);
        const opFrom = resuming ? cssNum("--panel-op", 0) : 0;
        const start = performance.now();
        const rise = (now: number) => {
          const t = clamp((now - start) / OPEN_MS, 0, 1);
          const e = easeOpen(t);
          // Uniform scale + short lift + fade: the panel keeps its shape the whole way.
          setPanel(lerp(sFrom, 1, e), lerp(tyFrom, 0, e), lerp(opFrom, 1, easeOutCubic(clamp(t / 0.6, 0, 1))));
          const s = lerp(from, g.apex, easeOutCubic(clamp((now - start) / RISE_MS, 0, 1)));
          shift.current = s;
          setShift(s);
          if (t >= 1) setPanel(1, 0, 1);
          if (t < 1 || now - start < RISE_MS) {
            raf.current = requestAnimationFrame(rise);
            return;
          }
          shift.current = g.apex;
          setShift(g.apex);
          timers.current.push(
            window.setTimeout(() => {
              const plopStart = performance.now();
              const plop = (n: number) => {
                const p = clamp((n - plopStart) / PLOP_MS, 0, 1);
                const s2 = lerp(g.apex, g.rest, easeOutBack(p));
                shift.current = s2;
                setShift(s2);
                const land = Math.exp(-Math.pow((p - 0.74) / 0.12, 2));
                const rebound = Math.exp(-Math.pow((p - 0.92) / 0.08, 2));
                setSquash(1 + 0.07 * land - 0.03 * rebound, 1 - 0.09 * land + 0.04 * rebound);
                if (p < 1) {
                  raf.current = requestAnimationFrame(plop);
                  return;
                }
                shift.current = g.rest;
                setShift(g.rest);
                setSquash(1, 1);
                phase.current = "rest";
              };
              raf.current = requestAnimationFrame(plop);
            }, HOLD_MS),
          );
        };
        raf.current = requestAnimationFrame(rise);
      };
      begin(0);
      return;
    }

    if (phase.current === "idle") return;

    if (chat && !open) {
      // Closing: the panel eases back toward the companion, uniformly smaller and fading,
      // while he rides back down to his spot.
      stop();
      phase.current = "closing";
      const g = geom.current;
      if (reduce) {
        shift.current = 0;
        clearAll();
        return;
      }
      setMorphClass(true);
      const from = shift.current;
      const sFrom = cssNum("--panel-s", 1);
      const tyFrom = cssNum("--panel-ty", 0);
      const opFrom = cssNum("--panel-op", 1);
      const up = g ? g.up : !!document.querySelector(".app.is-up");
      const start = performance.now();
      const close = (now: number) => {
        const t = clamp((now - start) / CLOSE_MS, 0, 1);
        const tc = clamp((now - start - CLOSE_DELAY_MS) / CLOSE_COLLAPSE_MS, 0, 1);
        const e = easeClose(tc);
        setPanel(lerp(sFrom, CLOSE_SCALE, e), lerp(tyFrom, lift(up, CLOSE_LIFT), e), lerp(opFrom, 0, e));
        const s = lerp(from, 0, easeInOutCubic(t));
        shift.current = s;
        setShift(s);
        if (t < 1) raf.current = requestAnimationFrame(close);
        else {
          shift.current = 0;
          setShift(0);
        }
      };
      raf.current = requestAnimationFrame(close);
      return;
    }

    // Back in orb/menu mode: make sure nothing of the morph is left.
    stop();
    phase.current = "idle";
    shift.current = 0;
    clearAll();
  }, [chat, open]);

  useLayoutEffect(
    () => () => {
      cancelAnimationFrame(raf.current);
      timers.current.forEach((t) => window.clearTimeout(t));
      clearAll();
    },
    [],
  );
}
