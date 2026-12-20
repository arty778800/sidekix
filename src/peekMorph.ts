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
const CLOSE_MS = 360;
/** Panel scale at the start of the open (a thin strip at its bottom edge). */
const PANEL_START = 0.04;
/** Gap kept between his feet and the panel's moving top edge while rising. */
const FEET_GAP = 3;

type Phase = "idle" | "open" | "rest" | "closing";

const clamp = (v: number, lo: number, hi: number) => Math.max(lo, Math.min(hi, v));
const lerp = (a: number, b: number, t: number) => a + (b - a) * t;
const easeOutCubic = (t: number) => 1 - Math.pow(1 - t, 3);
const easeInOutCubic = (t: number) => (t < 0.5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2);
/** Lands past the target and settles back: the plop. */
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

function setPanel(sy: number, sx = 1) {
  setVar("--panel-sy", sy.toFixed(4));
  setVar("--panel-sx", sx.toFixed(4));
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
  for (const name of ["--peek-shift", "--peek-sx", "--peek-sy", "--panel-sy", "--panel-sx"]) s.removeProperty(name);
  setMorphClass(false);
}

/** Top edge of the panel as drawn at vertical scale sy (origin at its bottom edge). */
function drawnTop(g: Geom, sy: number) {
  return g.panelBottom - g.panelH * sy;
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
        // Before the first paint of the chat: panel collapsed to a strip at its bottom edge.
        setMorphClass(true);
        setPanel(PANEL_START);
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
        const panelFrom = resuming ? cssNum("--panel-sy", PANEL_START) : PANEL_START;
        const start = performance.now();
        const rise = (now: number) => {
          const t = clamp((now - start) / RISE_MS, 0, 1);
          const e = easeOutCubic(t);
          const sy = lerp(panelFrom, 1, e);
          let s = lerp(from, g.apex, e);
          if (g.up) {
            // Keep his feet at or above the panel's moving top edge once he has reached it.
            const limit = drawnTop(g, sy) - FEET_GAP - g.foot0;
            if (s > limit && from <= limit + 1) s = limit;
            else if (s > limit && t > 0.35) s = limit;
          }
          shift.current = s;
          setShift(s);
          setPanel(sy);
          if (t < 1) {
            raf.current = requestAnimationFrame(rise);
            return;
          }
          shift.current = g.apex;
          setShift(g.apex);
          setPanel(1);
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
      // Closing: ride back down while the panel squishes down under him.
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
      const panelFrom = cssNum("--panel-sy", 1);
      const start = performance.now();
      const close = (now: number) => {
        const t = clamp((now - start) / CLOSE_MS, 0, 1);
        const e = easeInOutCubic(t);
        const sy = lerp(panelFrom, 0.02, e);
        const sx = lerp(1, 1.04, e);
        let s = lerp(from, 0, e);
        if (g?.up) {
          // Ride the panel's moving top edge down, but never sink below his own spot.
          const ride = drawnTop(g, sy) - FEET_GAP - g.foot0;
          s = Math.max(lerp(from, 0, e), Math.min(ride, 0));
          if (t > 0.85) s = lerp(s, 0, (t - 0.85) / 0.15);
        }
        shift.current = s;
        setShift(s);
        setPanel(sy, sx);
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
