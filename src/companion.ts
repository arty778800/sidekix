// Drag, toss and gravity for the little orb window.
//
// Everything runs in physical pixels at requestAnimationFrame. The window is
// moved through tiny Rust commands (`orb_move`, `orb_drag_step`), which is
// smoother than the JS window API. The loop only runs while the orb is being
// dragged or is flying; at rest it costs nothing.

import { invoke } from "@tauri-apps/api/core";

/** Where the drawn sphere sits inside the 320px collapsed window, in CSS px at 100% scale. */
const CENTER_X = 160;
const CENTER_Y = 196;
const RADIUS = 62;
// v0.8.7: lowest visible point of the companion below the foot, plus bob/fly motion pad.
// Same numbers as layout.rs: slot below the foot 28, motion pad 6, slot drop for big scales.
const COLLAPSED_ABOVE_FOOT = 244;

function companionZoom(): number {
  const raw = getComputedStyle(document.documentElement).getPropertyValue("--companion-scale");
  const z = parseFloat(raw);
  return Number.isFinite(z) && z > 0 ? z : 1;
}

/** Physical px from the window top to the companion's foot (where the drawn companion ends). */
function companionBottom(dpi: number): number {
  const z = companionZoom();
  return COLLAPSED_ABOVE_FOOT * z * dpi;
}

/** v0.8.9: the foot rests this far (logical px) above the taskbar. Same as arrange.rs SEAT_GAP. */
const SEAT_GAP = 3;

interface Area {
  x: number;
  y: number;
  w: number;
  h: number;
}

interface Bounds {
  x: number;
  y: number;
  w: number;
  h: number;
  scale: number;
  areas: Area[];
}

interface DragStep {
  x: number;
  y: number;
  down: boolean;
}

/** Read by OrbStage every frame for squash-and-stretch and frame pacing. */
export const motionFx = {
  /** Current speed in CSS px/s (for stretch along the motion). */
  vx: 0,
  vy: 0,
  /** Impact impulses, consumed (zeroed) by OrbStage. Positive x = wider. */
  kick: 0,
  /** True while dragging or flying. */
  moving: false,
};

type Phase = "rest" | "drag" | "fly" | "walk" | "cruise";

let enabled = true;
let orbMode = true;
let phase: Phase = "rest";
let frame = 0;
let bounds: Bounds | null = null;
let pos = { x: 0, y: 0 };
let vel = { x: 0, y: 0 };
let grab = { x: 0, y: 0 };
let samples: { t: number; x: number; y: number }[] = [];
let last = 0;
let inFlight = false;
let sent = { x: NaN, y: NaN };
let moved = false;
let restFrames = 0;
/** v0.9.1 snap to window: hooks the page registers, and whether the companion is stuck to a window. */
export interface LatchHooks {
  /** A drag started. */
  start: () => void;
  /** Every few drag frames: outline the window a drop would stick to. */
  hover: () => void;
  /** The drag ended. Resolves true when the companion stuck to a window (no toss, no gravity). */
  drop: () => Promise<boolean>;
}
let latchHooks: LatchHooks | null = null;
let latched = false;
let dragFrames = 0;

export function setLatchHooks(hooks: LatchHooks | null) {
  latchHooks = hooks;
}

/** While latched, gravity, walking and flying leave the companion alone; Rust moves it. */
export function setLatched(on: boolean) {
  latched = on;
  if (on) {
    cancelWalk();
    if (phase === "fly" || phase === "cruise") {
      cruise = null;
      finish(false);
    }
  }
}

export function isLatched() {
  return latched;
}

/** A stroll along the floor (walking companions): target x and how it ends. */
let walk: { target: number; speed: number; done: (walked: boolean) => void } | null = null;

export function setCompanionMotion(on: boolean) {
  enabled = on;
  if (!on) cancelWalk();
  if (!on && phase === "fly") finish(false);
}

export function companionMotionOn() {
  return enabled;
}

/** Called whenever the window switches between orb, chat and menu. */
export function setOrbMode(isOrb: boolean) {
  orbMode = isOrb;
  if (!isOrb) {
    cancelWalk();
    stop();
    if (phase === "cruise") cruise = null;
    phase = "rest";
    return;
  }
  // Coming back from chat or the menu: drop back onto the taskbar.
  if (enabled) void settle();
}

/**
 * Walk sideways along the floor by `distance` CSS px (negative = left), staying on the
 * current screen's work area. Resolves true when it got there, false if it was cancelled
 * (a drag, the chat opening, motion turned off) or could not move.
 */
export async function walkBy(distance: number): Promise<boolean> {
  if (latched || !enabled || !orbMode || phase !== "rest") return false;
  let b: Bounds;
  try {
    b = await invoke<Bounds>("orb_bounds");
  } catch {
    return false;
  }
  if (phase !== "rest" || !orbMode) return false;
  bounds = b;
  const s = b.scale;
  const z = companionZoom();
  const cx = b.x + CENTER_X * z * s;
  const cy = b.y + CENTER_Y * z * s;
  const area = areaAt(cx, cy) ?? nearestArea(cx, cy);
  if (!area) return false;
  const target = Math.max(area.x, Math.min(area.x + area.w - b.w, b.x + distance * s));
  if (Math.abs(target - b.x) < 8 * s) return false;
  return new Promise<boolean>((resolve) => {
    pos = { x: b.x, y: b.y };
    sent = { x: b.x, y: b.y };
    walk = { target, speed: 55 * s, done: resolve };
    phase = "walk";
    motionFx.moving = true;
    last = performance.now();
    cancelAnimationFrame(frame);
    frame = requestAnimationFrame(tick);
  });
}

/** Stop a walk where it is. */
export function cancelWalk() {
  if (phase === "walk") endWalk(false);
}

function endWalk(arrived: boolean) {
  const done = walk?.done;
  walk = null;
  finish(true);
  done?.(arrived);
}

function walkFrame(dt: number) {
  if (!walk) return endWalk(false);
  const step = walk.speed * dt;
  const left = walk.target - pos.x;
  pos.x += Math.abs(left) <= step ? left : Math.sign(left) * step;
  motionFx.vx = 0;
  motionFx.vy = 0;
  const x = Math.round(pos.x);
  if (x !== sent.x) {
    sent = { x, y: sent.y };
    moved = true;
    void invoke("orb_move", { x, y: Math.round(pos.y) }).catch(() => undefined);
  }
  if (Math.abs(walk.target - pos.x) < 0.5) endWalk(true);
}

/** Start a custom drag. Returns false when the native drag should be used instead. */
export function startDrag(): boolean {
  if (!orbMode) return false;
  cancelWalk();
  if (phase === "cruise") {
    cruise = null;
    finish(false);
  }
  stop();
  phase = "drag";
  motionFx.moving = true;
  samples = [];
  dragFrames = 0;
  latchHooks?.start();
  void (async () => {
    try {
      const [b, cursor] = await Promise.all([
        invoke<Bounds>("orb_bounds"),
        invoke<{ x: number; y: number }>("orb_cursor"),
      ]);
      if (phase !== "drag") return;
      bounds = b;
      pos = { x: b.x, y: b.y };
      grab = { x: cursor.x - b.x, y: cursor.y - b.y };
      last = performance.now();
      frame = requestAnimationFrame(tick);
    } catch {
      phase = "rest";
      motionFx.moving = false;
    }
  })();
  return true;
}

/** Let gravity bring the orb down onto the work-area bottom. */
export async function settle() {
  if (latched || !enabled || !orbMode || phase !== "rest") return;
  try {
    bounds = await invoke<Bounds>("orb_bounds");
  } catch {
    return;
  }
  pos = { x: bounds.x, y: bounds.y };
  vel = { x: 0, y: 0 };
  sent = { x: pos.x, y: pos.y };
  moved = false;
  startFlying();
}

function startFlying() {
  phase = "fly";
  motionFx.moving = true;
  restFrames = 0;
  last = performance.now();
  cancelAnimationFrame(frame);
  frame = requestAnimationFrame(tick);
}

function stop() {
  cancelAnimationFrame(frame);
  frame = 0;
}

function finish(save: boolean) {
  stop();
  phase = "rest";
  motionFx.moving = false;
  motionFx.vx = 0;
  motionFx.vy = 0;
  if (save && moved) void invoke("save_rest_x", { x: Math.round(pos.x) }).catch(() => undefined);
  moved = false;
  // A flying companion that was dragged or tossed picks its flight up again once it rests.
  if (flyerWanted === "busy" || (flyerWanted === "idle" && flyerHome)) {
    window.setTimeout(() => void setFlyerMode(flyerWanted), 0);
  }
}

function tick(now: number) {
  const dt = Math.min(0.05, Math.max(0.001, (now - last) / 1000));
  last = now;
  if (phase === "drag") dragFrame(now);
  else if (phase === "fly") flyFrame(dt);
  else if (phase === "walk") walkFrame(dt);
  else if (phase === "cruise") cruiseFrame(dt);
  if (phase !== "rest") frame = requestAnimationFrame(tick);
}

function dragFrame(now: number) {
  if (inFlight) return;
  inFlight = true;
  void invoke<DragStep>("orb_drag_step", { ox: Math.round(grab.x), oy: Math.round(grab.y) })
    .then((step) => {
      if (phase !== "drag") return;
      pos = { x: step.x, y: step.y };
      sent = { x: step.x, y: step.y };
      moved = true;
      samples.push({ t: now, x: step.x, y: step.y });
      while (samples.length > 2 && now - samples[0].t > 90) samples.shift();
      const s = bounds?.scale ?? 1;
      const v = velocity();
      motionFx.vx = v.x / s;
      motionFx.vy = v.y / s;
      dragFrames += 1;
      if (step.down && latchHooks && dragFrames % 6 === 0) latchHooks.hover();
      if (!step.down) release();
    })
    .catch(() => release())
    .finally(() => {
      inFlight = false;
    });
}

function velocity() {
  if (samples.length < 2) return { x: 0, y: 0 };
  const a = samples[0];
  const b = samples[samples.length - 1];
  const span = Math.max(0.016, (b.t - a.t) / 1000);
  return { x: (b.x - a.x) / span, y: (b.y - a.y) / span };
}

function release() {
  const s = bounds?.scale ?? 1;
  const v = velocity();
  // A drag that stopped before letting go should not fly off.
  const lastSample = samples[samples.length - 1];
  const stale = lastSample ? performance.now() - lastSample.t > 120 : true;
  const max = 6500 * s;
  const speed = Math.hypot(v.x, v.y);
  const k = speed > max ? max / speed : 1;
  vel = stale ? { x: 0, y: 0 } : { x: v.x * k, y: v.y * k };
  if (latchHooks) {
    // Ask whether the drop lands next to a window before tossing.
    const hooks = latchHooks;
    stop();
    phase = "rest";
    motionFx.moving = false;
    void hooks
      .drop()
      .catch(() => false)
      .then((stuck) => {
        if (stuck) {
          motionFx.kick += 0.9;
          finish(false);
        } else if (enabled && phase === "rest") {
          startFlying();
        } else {
          finish(false);
        }
      });
    return;
  }
  if (!enabled) {
    finish(false);
    return;
  }
  startFlying();
}

function areaAt(x: number, y: number): Area | null {
  for (const a of bounds?.areas ?? []) {
    if (x >= a.x && x < a.x + a.w && y >= a.y && y < a.y + a.h) return a;
  }
  return null;
}

function nearestArea(x: number, y: number): Area | null {
  let best: Area | null = null;
  let bestD = Infinity;
  for (const a of bounds?.areas ?? []) {
    const dx = Math.max(a.x - x, 0, x - (a.x + a.w));
    const dy = Math.max(a.y - y, 0, y - (a.y + a.h));
    const d = dx * dx + dy * dy;
    if (d < bestD) {
      bestD = d;
      best = a;
    }
  }
  return best;
}

function flyFrame(dt: number) {
  if (!bounds) return;
  const s = bounds.scale;
  const gravity = 2600 * s;
  // Two substeps keep fast tosses from tunnelling past an edge.
  const steps = dt > 1 / 90 ? 2 : 1;
  const h = dt / steps;
  let onFloor = false;
  for (let i = 0; i < steps; i++) {
    vel.y += gravity * h;
    const air = Math.exp(-0.35 * h);
    vel.x *= air;
    vel.y *= air;
    pos.x += vel.x * h;
    pos.y += vel.y * h;
    onFloor = collide(s) || onFloor;
    if (onFloor) vel.x *= Math.exp(-3.2 * h);
  }
  motionFx.vx = vel.x / s;
  motionFx.vy = vel.y / s;

  const x = Math.round(pos.x);
  const y = Math.round(pos.y);
  if (x !== sent.x || y !== sent.y) {
    sent = { x, y };
    moved = true;
    void invoke("orb_move", { x, y }).catch(() => undefined);
  }

  if (onFloor && Math.abs(vel.x) < 18 * s && vel.y === 0) {
    restFrames += 1;
    if (restFrames > 3) finish(true);
  } else {
    restFrames = 0;
  }
}

/** Keep the orb inside the work areas. Returns true when it is resting on a floor. */
function collide(s: number): boolean {
  const z = companionZoom();
  const cx = pos.x + CENTER_X * z * s;
  const cy = pos.y + CENTER_Y * z * s;
  const area = areaAt(cx, cy) ?? nearestArea(cx, cy);
  if (!area) return false;
  const r = RADIUS * z * s;
  const left = cx - r;
  const right = cx + r;
  const top = cy - r;
  const bottom = pos.y + companionBottom(s);
  const floor = area.y + area.h;
  let resting = false;

  // Side walls, unless another screen continues past that edge.
  if (left < area.x && !areaAt(area.x - 1, cy)) {
    pos.x += area.x - left;
    if (vel.x < 0) {
      impact(-vel.x, s, "wall");
      vel.x = -vel.x * 0.6;
    }
  } else if (right > area.x + area.w && !areaAt(area.x + area.w + 1, cy)) {
    pos.x -= right - (area.x + area.w);
    if (vel.x > 0) {
      impact(vel.x, s, "wall");
      vel.x = -vel.x * 0.6;
    }
  }
  if (top < area.y && !areaAt(cx, area.y - 1)) {
    pos.y += area.y - top;
    if (vel.y < 0) {
      impact(-vel.y, s, "wall");
      vel.y = -vel.y * 0.5;
    }
  }
  // Floor: the foot rests SEAT_GAP above the work-area bottom (the top of the taskbar).
  const seat = floor - SEAT_GAP * s;
  if (bottom >= seat - 0.5 && !areaAt(cx, floor + 1)) {
    pos.y -= bottom - seat;
    if (vel.y > 0) {
      const hit = vel.y;
      vel.y = -hit * 0.42;
      if (Math.abs(vel.y) < 170 * s) vel.y = 0;
      impact(hit, s, "floor");
    }
    resting = vel.y === 0;
  }
  return resting;
}

function impact(speed: number, s: number, kind: "floor" | "wall") {
  const amount = Math.min(1, speed / (2400 * s));
  if (amount < 0.04) return;
  // Floor hits squash wide; wall hits squash tall.
  motionFx.kick += kind === "floor" ? amount : -amount;
}

// ---------------------------------------------------------------------------
// Flying companions (Jetpack Guy): while Sidekix is busy he cruises back and forth across the
// current monitor's work area on smooth eased legs, turning around at the edges, and when
// Sidekix is done he flies home to where he started and settles on the taskbar there.
// Uses the same requestAnimationFrame loop and `orb_move` as drag and toss, and only while
// he is actually flying.

/** Cruise speed in CSS px/s, and the height of the arc of each leg (CSS px). */
const CRUISE_SPEED = 520;
const CRUISE_ARC = 70;
/** How much higher he flies than his resting spot while working (CSS px). */
const CRUISE_LIFT = 90;
const LEG_MIN_S = 1.1;
const LEG_MAX_S = 3.6;

type CruiseMode = "cruise" | "home";

interface Cruise {
  mode: CruiseMode;
  area: Area;
  s: number;
  /** Window positions: leg start and end, and the resting home spot. */
  from: { x: number; y: number };
  to: { x: number; y: number };
  home: { x: number; y: number };
  t: number;
  duration: number;
  arc: number;
  lift: number;
}

let cruise: Cruise | null = null;
let flyerFacing: "left" | "right" = "right";
const facingListeners = new Set<(facing: "left" | "right") => void>();

/** Direction the flyer is heading, so he can be drawn facing that way. */
export function onFlyerFacing(listener: (facing: "left" | "right") => void) {
  facingListeners.add(listener);
  return () => {
    facingListeners.delete(listener);
  };
}

function setFacing(next: "left" | "right") {
  if (next === flyerFacing) return;
  flyerFacing = next;
  facingListeners.forEach((listener) => listener(next));
}

function easeInOut(t: number) {
  return t < 0.5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2;
}

/** The window x range that keeps the whole window on the work area. */
function xRange(c: { area: Area }, b: Bounds) {
  const min = c.area.x;
  const max = c.area.x + c.area.w - b.w;
  return { min, max: Math.max(min, max) };
}

/** Pick the next cruise target: a point well away from here, alternating sides. */
function nextCruiseTarget(c: Cruise, b: Bounds) {
  const { min, max } = xRange(c, b);
  const span = max - min;
  const here = pos.x;
  // Prefer the side with more room, so legs are long and read as a flight across the screen.
  const goRight = max - here > here - min ? true : here - min > span * 0.55 ? false : Math.random() < 0.5;
  const reach = span * (0.45 + Math.random() * 0.5);
  const target = goRight ? Math.min(max, here + reach) : Math.max(min, here - reach);
  return { x: target, y: c.home.y - c.lift * c.s };
}

function startLeg(c: Cruise, to: { x: number; y: number }, b: Bounds) {
  c.from = { x: pos.x, y: pos.y };
  c.to = to;
  const dist = Math.hypot(to.x - pos.x, to.y - pos.y) / b.scale;
  c.duration = Math.min(LEG_MAX_S, Math.max(LEG_MIN_S, dist / CRUISE_SPEED));
  c.t = 0;
  c.arc = Math.min(CRUISE_ARC, dist * 0.12) * b.scale;
  if (Math.abs(to.x - pos.x) > 4 * b.scale) setFacing(to.x < pos.x ? "left" : "right");
}

let flyerWanted: "off" | "idle" | "busy" = "off";
/** The resting spot a flying companion left; kept while he is away from it (even across a drag). */
let flyerHome: { x: number; y: number } | null = null;

function busyElsewhere() {
  return phase === "drag" || phase === "fly" || phase === "walk";
}

function beginCruiseLoop() {
  motionFx.moving = true;
  last = performance.now();
  cancelAnimationFrame(frame);
  frame = requestAnimationFrame(tick);
}

/**
 * Flying companion control.
 * - "busy": cruise back and forth across the current monitor's work area.
 * - "idle": if he is away from his resting spot, fly home and settle; otherwise do nothing.
 * - "off": stop flying where he is (another companion is selected, or motion is off).
 */
export async function setFlyerMode(want: "off" | "idle" | "busy") {
  flyerWanted = want;
  if (latched && want !== "off") return;
  if (want === "off") {
    if (phase === "cruise") {
      cruise = null;
      finish(false);
    }
    return;
  }
  if (!enabled || !orbMode || busyElsewhere()) return;
  if (want === "idle" && phase !== "cruise" && !flyerHome) return;
  let b: Bounds;
  try {
    b = await invoke<Bounds>("orb_bounds");
  } catch {
    return;
  }
  if (flyerWanted !== want || !enabled || !orbMode || busyElsewhere()) return;
  bounds = b;
  const s = b.scale;

  if (phase === "cruise" && cruise) {
    if (want === "busy" && cruise.mode === "home") {
      cruise.mode = "cruise";
      startLeg(cruise, nextCruiseTarget(cruise, b), b);
    } else if (want === "idle" && cruise.mode === "cruise") {
      cruise.mode = "home";
      startLeg(cruise, { ...cruise.home }, b);
    }
    return;
  }
  if (phase !== "rest") return;

  pos = { x: b.x, y: b.y };
  sent = { x: b.x, y: b.y };
  if (want === "idle") {
    // Dropped somewhere else (a drag) while away: glide home.
    const home = flyerHome;
    if (!home || Math.hypot(home.x - pos.x, home.y - pos.y) < 2 * s) {
      flyerHome = null;
      return;
    }
  }
  const z = companionZoom();
  const area = areaAt(b.x + CENTER_X * z * s, b.y + CENTER_Y * z * s) ?? nearestArea(b.x + CENTER_X * z * s, b.y + CENTER_Y * z * s);
  if (!area) return;
  const home = flyerHome ?? { ...pos };
  flyerHome = { ...home };
  cruise = {
    mode: want === "idle" ? "home" : "cruise",
    area,
    s,
    from: { ...pos },
    to: { ...pos },
    home: { ...home },
    t: 0,
    duration: 1,
    arc: 0,
    lift: CRUISE_LIFT,
  };
  phase = "cruise";
  startLeg(cruise, cruise.mode === "home" ? { ...home } : nextCruiseTarget(cruise, b), b);
  beginCruiseLoop();
}

function cruiseFrame(dt: number) {
  const c = cruise;
  const b = bounds;
  if (!c || !b) return finish(false);
  c.t += dt;
  const u = Math.min(1, c.t / c.duration);
  const e = easeInOut(u);
  pos.x = c.from.x + (c.to.x - c.from.x) * e;
  pos.y = c.from.y + (c.to.y - c.from.y) * e - c.arc * Math.sin(Math.PI * u);
  // Keep the window inside the work area (top and sides).
  const { min, max } = xRange(c, b);
  pos.x = Math.max(min, Math.min(max, pos.x));
  pos.y = Math.max(c.area.y, Math.min(c.home.y, pos.y));
  const x = Math.round(pos.x);
  const y = Math.round(pos.y);
  if (x !== sent.x || y !== sent.y) {
    sent = { x, y };
    void invoke("orb_move", { x, y }).catch(() => undefined);
  }
  if (u < 1) return;
  if (c.mode === "home") {
    pos = { ...c.home };
    void invoke("orb_move", { x: Math.round(pos.x), y: Math.round(pos.y) }).catch(() => undefined);
    cruise = null;
    flyerHome = null;
    setFacing("right");
    finish(false);
    return;
  }
  startLeg(c, nextCruiseTarget(c, b), b);
}
