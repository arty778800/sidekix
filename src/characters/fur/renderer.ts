// Sidekix's own companion renderer (v0.8.32): WebGL2 shell-texture fur for the companions, with feelings,
// gestures, the thinking fur ball, and mood colour (tip hue shifts, listening/talking rim glow,
// a colour swirl while balled up). Same controller shape FluffyFigure has always driven.
// v0.8.35: material styles. "fur" (Tama) is the 56-shell path, unchanged; "gel" (Ditto) and "bot" (Droid)
// draw the bare surface once with SKIN_FS (one draw call, no shells).
// v0.9.0: "spirit" (Art, the flagship default): SKIN_FS style 3, plus a floating gold halo ring (RING_*),
// an orbiting 4-point star spark and a soft starlight bloom (SPARK_*); balled up, the halo becomes a tilted planetary ring.
import { CHARACTER_IDS, characterDef, type CharacterDef } from "./characters";
import { buildMesh, type FurMesh } from "./mesh";
import { chain, clamp, identity, invert, lookAt, mix, perspective, rotationX, rotationY, rotationZ, scaling, smoothstep, transformPoint, translation, type Mat4, type Vec3 } from "./math";

// v0.9.6, after visi (github.com/joshkim456/visi, MIT): blink lids, eye-led gaze and voice smoothing.
/** How long the lids are told to stay shut for one blink, and how fast they close and open (per second). */
const BLINK_SHUT_S = 0.11;
const LID_SHUT_RATE = 30;
const LID_OPEN_RATE = 12;
/** The eyes close this share of the gap to their target each second (exponential, frame-rate independent). */
const EYE_RATE = 12;
/** The head's spring: angular frequency (2 pi x 1.7 Hz) and damping (just under critical, no wobble). */
const HEAD_W = 2 * Math.PI * 1.7;
const HEAD_DAMPING = 0.9;
/** The voice follower: quick enough for syllables, damped so it doesn't flicker. */
const VOICE_W = 2 * Math.PI * 6;
const VOICE_DAMPING = 0.8;
/** Springs step at most this long. */
const SPRING_STEP = 1 / 120;
import { GESTURES, MOODS, MOOD_NAMES, POSE_KEYS, REST, type Fx, type Pose } from "./moods";
import { COVER_FS, COVER_VS, FACE_FS, FACE_VS, FUR_FS, FUR_VS, RING_FS, RING_VS, SKIN_FS, SKIN_VS, SPARK_FS, SPARK_VS } from "./shaders";
import type { FluffyController, FluffyHooks, FluffyOptions, GlowKind } from "./types";

const LAYERS = 56;
const FUR_LEN = 0.085;
const DENSITY = 64;
const THICK = 0.9;
const FOV = (28 * Math.PI) / 180;

const rgb = (hex: string): Vec3 => {
  const h = hex.replace("#", "");
  return [parseInt(h.slice(0, 2), 16) / 255, parseInt(h.slice(2, 4), 16) / 255, parseInt(h.slice(4, 6), 16) / 255];
};

const GLOW: Record<GlowKind, Vec3> = { listening: [0.35, 0.85, 1], talking: [1, 0.72, 0.32] };
/** Droid's LED face colour at rest (#53f2ff); feelings shift it. */
const LED: Vec3 = [0.325, 0.949, 1];
/** Art: champagne gold (#e8c27a), the spark (#ffd36b), the core (#ffcf5c) and the mouth (#2a0f22). */
const ART_GOLD: Vec3 = [0.91, 0.761, 0.478];
const ART_SPARK: Vec3 = [1, 0.827, 0.42];
const ART_CORE: Vec3 = [1, 0.812, 0.361];
const ART_MOUTH: Vec3 = [0.165, 0.059, 0.133];
const RING_SEG = 128;
const RING_SIDES = 12;
const DEG = Math.PI / 180;

/** Column-major mat3 for Rz(az) * Rx(ax), and the same rotation applied to a point. */
function tiltRows(ax: number, az: number): number[][] {
  const cx = Math.cos(ax), sx = Math.sin(ax), cz = Math.cos(az), sz = Math.sin(az);
  return [[cz, -sz * cx, sz * sx], [sz, cz * cx, -cz * sx], [0, sx, cx]];
}
function tiltMat3(R: number[][]) {
  return new Float32Array([R[0][0], R[1][0], R[2][0], R[0][1], R[1][1], R[2][1], R[0][2], R[1][2], R[2][2]]);
}
function tiltApply(R: number[][], v: Vec3): Vec3 {
  return [0, 1, 2].map((i) => R[i][0] * v[0] + R[i][1] * v[1] + R[i][2] * v[2]) as Vec3;
}

interface Particle {
  kind: Fx;
  x: number;
  y: number;
  vx: number;
  vy: number;
  age: number;
  life: number;
  s: number;
}

function compile(gl: WebGL2RenderingContext, vs: string, fs: string) {
  const make = (type: number, src: string) => {
    const s = gl.createShader(type)!;
    gl.shaderSource(s, src);
    gl.compileShader(s);
    if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error(`fur shader: ${gl.getShaderInfoLog(s)}`);
    return s;
  };
  const p = gl.createProgram()!;
  gl.attachShader(p, make(gl.VERTEX_SHADER, vs));
  gl.attachShader(p, make(gl.FRAGMENT_SHADER, fs));
  gl.linkProgram(p);
  if (!gl.getProgramParameter(p, gl.LINK_STATUS)) throw new Error(`fur program: ${gl.getProgramInfoLog(p)}`);
  const cache = new Map<string, WebGLUniformLocation | null>();
  const u = (name: string) => {
    if (!cache.has(name)) cache.set(name, gl.getUniformLocation(p, name));
    return cache.get(name)!;
  };
  return { p, u };
}

export function createFluffy(host: HTMLElement, options: FluffyOptions = {}, hooks: FluffyHooks = {}): FluffyController {
  if (getComputedStyle(host).position === "static") host.style.position = "relative";
  const box = document.createElement("div");
  box.style.cssText = "position:absolute;inset:0;overflow:visible;pointer-events:none";
  const layer = (z: number) => {
    const c = document.createElement("canvas");
    c.style.cssText = `position:absolute;left:0;top:0;width:100%;height:100%;display:block;z-index:${z}`;
    box.appendChild(c);
    return c;
  };
  const shadowCanvas = layer(0);
  const canvas = layer(1);
  const fxCanvas = layer(2);
  host.appendChild(box);
  const gl = canvas.getContext("webgl2", { antialias: true, alpha: true, premultipliedAlpha: true, preserveDrawingBuffer: false });
  const sctx = shadowCanvas.getContext("2d");
  const fctx = fxCanvas.getContext("2d");
  const state: { mood: { name: string; t: number; fired: number } | null; [key: string]: unknown } = { mood: null };
  let values: Record<string, unknown> = { ...options };

  if (!gl || !sctx || !fctx) {
    box.remove();
    const noop = () => undefined;
    return {
      ok: false, ready: Promise.resolve(), canvas, character: "", set: noop, values: () => values, express: noop, ball: noop, glow: noop,
      hop: noop, wave: noop, spin: noop, poke: noop, choose: noop, zoom: 1, stills: () => Promise.resolve({}), dispose: () => undefined,
      debug: { state, freeze: noop, advance: noop, finger: noop, pokeAt: () => false, frame: () => ({}) },
    };
  }

  const fur = compile(gl, FUR_VS, FUR_FS);
  const face = compile(gl, FACE_VS, FACE_FS);
  const cover = compile(gl, COVER_VS, COVER_FS);
  const skin = compile(gl, SKIN_VS, SKIN_FS);
  const ring = compile(gl, RING_VS, RING_FS);
  const spark = compile(gl, SPARK_VS, SPARK_FS);
  // the halo torus: a (u around the ring, v around the tube) grid
  const ringVao = gl.createVertexArray()!;
  gl.bindVertexArray(ringVao);
  const ringUv: number[] = [];
  for (let i = 0; i <= RING_SEG; i++) for (let j = 0; j <= RING_SIDES; j++) ringUv.push(i / RING_SEG, j / RING_SIDES);
  const ringIdx: number[] = [];
  for (let i = 0; i < RING_SEG; i++)
    for (let j = 0; j < RING_SIDES; j++) {
      const a = i * (RING_SIDES + 1) + j;
      const b = a + RING_SIDES + 1;
      ringIdx.push(a, b, a + 1, a + 1, b, b + 1);
    }
  const ringVb = gl.createBuffer();
  gl.bindBuffer(gl.ARRAY_BUFFER, ringVb);
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(ringUv), gl.STATIC_DRAW);
  gl.enableVertexAttribArray(0);
  gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
  const ringIb = gl.createBuffer();
  gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, ringIb);
  gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, new Uint16Array(ringIdx), gl.STATIC_DRAW);
  gl.bindVertexArray(null);
  const ringCount = ringIdx.length;
  const quadVao = gl.createVertexArray()!;
  gl.bindVertexArray(quadVao);
  const qb = gl.createBuffer();
  gl.bindBuffer(gl.ARRAY_BUFFER, qb);
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), gl.STATIC_DRAW);
  gl.enableVertexAttribArray(0);
  gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
  gl.bindVertexArray(null);

  let id = CHARACTER_IDS.includes(String(options.character)) ? String(options.character) : "tama";
  let def: CharacterDef = characterDef(id);
  let mesh: FurMesh = buildMesh(def);
  let vao: WebGLVertexArrayObject | null = null;
  let buffers: WebGLBuffer[] = [];
  let count = 0;
  const upload = () => {
    buffers.forEach((b) => gl.deleteBuffer(b));
    if (vao) gl.deleteVertexArray(vao);
    vao = gl.createVertexArray();
    gl.bindVertexArray(vao);
    buffers = [];
    const attr = (loc: number, data: Float32Array, size: number) => {
      const b = gl.createBuffer()!;
      buffers.push(b);
      gl.bindBuffer(gl.ARRAY_BUFFER, b);
      gl.bufferData(gl.ARRAY_BUFFER, data, gl.STATIC_DRAW);
      gl.enableVertexAttribArray(loc);
      gl.vertexAttribPointer(loc, size, gl.FLOAT, false, 0, 0);
    };
    attr(0, mesh.pos, 3);
    attr(1, mesh.nor, 3);
    attr(2, mesh.wts, 4);
    attr(3, mesh.occ, 1);
    const ib = gl.createBuffer()!;
    buffers.push(ib);
    gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, ib);
    gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, mesh.idx, gl.STATIC_DRAW);
    gl.bindVertexArray(null);
    count = mesh.idx.length;
  };
  upload();

  // ---- animation state ----
  let time = 0;
  let pose: Pose = { ...REST };
  let fadeFrom: Pose | null = null;
  let fade = 0;
  const gestures: { kind: string; t: number }[] = [];
  let blinkIn = 2 + Math.random() * 3;
  let blinkT = -1;
  /** 1 open, 0 shut. v0.9.6 (after visi): the lids come down faster than they go up. */
  let lid = 1;
  const look = { x: 0, y: 0, tx: 0, ty: 0, next: 1.5 };
  /** v0.9.6 (after visi): the eyes lead and the head follows on a damped spring, so it arrives last. */
  const head = { x: 0, y: 0, vx: 0, vy: 0 };
  /** v0.9.6: the spoken reply's loudness (null: not talking) and a follower that smooths it. */
  let voiceTarget: number | null = null;
  const voice = { value: 0, speed: 0 };
  const finger = { nx: 0, ny: 0, inside: false, k: 0, p: [0, 0, 0] as Vec3, hit: false };
  let poke = { p: [0, 0, 0] as Vec3, age: -1 };
  let ballTarget = 0;
  let ball = 0;
  let roll = 0;
  let drop = hooks.drop === false ? 1 : 0;
  const tint = { c: [1, 1, 1] as Vec3, a: 0 };
  let glowKind: GlowKind | null = null;
  const glow = { c: [0.35, 0.85, 1] as Vec3, a: 0 };
  const particles: Particle[] = [];
  let zoom = 1;
  let frozen = false;
  let raf = 0;
  let last = 0;
  let disposed = false;
  let fxDirty = false;
  let VP: Mat4 = identity();
  let M: Mat4 = identity();
  let eye: Vec3 = [0, 0, 5];

  const setMood = (name: string | null) => hooks.onMood?.(name);

  const express = (name: string) => {
    if (!MOODS[name]) return;
    if (state.mood) {
      fadeFrom = { ...pose };
      fade = 1;
    }
    state.mood = { name, t: 0, fired: 0 };
    setMood(name);
  };

  const spawn = (kind: Fx) => {
    const head = transformPoint(VP, transformPoint(M, [0, Math.min(mesh.top, 1.1) + 0.1, 0]));
    const eyeL = mesh.features.find((f) => f.kind === "eye");
    const tearAt = eyeL ? transformPoint(VP, transformPoint(M, eyeL.c)) : head;
    const sx = (x: number) => (x * 0.5 + 0.5) * fxCanvas.width;
    const sy = (y: number) => (0.5 - y * 0.5) * fxCanvas.height;
    const W = fxCanvas.width;
    const n = kind === "sparkle" ? 4 : 1;
    for (let i = 0; i < n; i++) {
      const base = kind === "tear" ? tearAt : head;
      const side = Math.random() < 0.5 ? -1 : 1;
      particles.push({
        kind,
        x: sx(base[0]) + (kind === "tear" ? 0 : side * W * (0.12 + Math.random() * 0.18)),
        y: sy(base[1]) + (kind === "tear" ? W * 0.02 : Math.random() * W * 0.08),
        vx: kind === "zzz" ? W * 0.05 : (Math.random() - 0.5) * W * 0.06,
        vy: kind === "tear" ? W * 0.25 : -W * (0.06 + Math.random() * 0.06),
        age: 0,
        life: kind === "sparkle" ? 0.9 : kind === "tear" ? 1.1 : 1.6,
        s: W * (kind === "sparkle" ? 0.03 + Math.random() * 0.02 : 0.07),
      });
    }
    fxDirty = true;
  };

  /** Model-space point under a canvas position (-1..1), or null. */
  const pick = (nx: number, ny: number): Vec3 | null => {
    const inv = invert(chain(VP, M));
    const a = transformPoint(inv, [nx, ny, -1]);
    const b = transformPoint(inv, [nx, ny, 1]);
    const d: Vec3 = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    const L = Math.hypot(d[0], d[1], d[2]);
    d[0] /= L;
    d[1] /= L;
    d[2] /= L;
    let t = 0;
    for (let i = 0; i < 96 && t < L; i++) {
      const p: Vec3 = [a[0] + d[0] * t, a[1] + d[1] * t, a[2] + d[2] * t];
      const f = mesh.field(p[0], p[1], p[2]);
      if (f < 0.003) return p;
      t += Math.max(f * 0.8, 0.01);
    }
    return null;
  };

  const update = (dt: number) => {
    time += dt;
    // idle life: blinking and looking around
    blinkIn -= dt;
    if (blinkIn <= 0 && blinkT < 0) {
      blinkT = 0;
      blinkIn = 2.2 + Math.random() * 3.6;
    }
    if (blinkT >= 0) {
      blinkT += dt;
      if (blinkT > BLINK_SHUT_S) blinkT = -1;
    }
    look.next -= dt;
    if (look.next <= 0) {
      const tx = (Math.random() - 0.5) * 0.7;
      const ty = (Math.random() - 0.5) * 0.4;
      // A big change of gaze often comes with a blink.
      if (blinkT < 0 && Math.hypot(tx - look.tx, ty - look.ty) > 0.35 && Math.random() < 0.45) {
        blinkT = 0;
        blinkIn = Math.max(blinkIn, 1.4);
      }
      look.tx = tx;
      look.ty = ty;
      look.next = 1.8 + Math.random() * 2.6;
    }
    const ftx = finger.inside ? clamp(finger.nx * 1.1, -1, 1) : look.tx;
    const fty = finger.inside ? clamp(finger.ny * 0.9, -1, 1) : look.ty;
    const lk = 1 - Math.exp(-dt * EYE_RATE);
    look.x += (ftx - look.x) * lk;
    look.y += (fty - look.y) * lk;
    // The head chases the same point on a spring of its own, in small equal steps so it is steady at any frame rate.
    const steps = Math.max(1, Math.ceil(dt / SPRING_STEP));
    for (let i = 0; i < steps; i++) {
      const h = dt / steps;
      head.vx = (head.vx + HEAD_W * HEAD_W * (ftx - head.x) * h) / (1 + 2 * HEAD_DAMPING * HEAD_W * h);
      head.vy = (head.vy + HEAD_W * HEAD_W * (fty - head.y) * h) / (1 + 2 * HEAD_DAMPING * HEAD_W * h);
      head.x += head.vx * h;
      head.y += head.vy * h;
      const to = voiceTarget ?? 0;
      voice.speed = (voice.speed + VOICE_W * VOICE_W * (to - voice.value) * h) / (1 + 2 * VOICE_DAMPING * VOICE_W * h);
      voice.value += voice.speed * h;
    }
    lid += ((blinkT >= 0 ? 0 : 1) - lid) * (1 - Math.exp(-dt * (blinkT >= 0 ? LID_SHUT_RATE : LID_OPEN_RATE)));
    finger.k += ((finger.inside && finger.hit ? 1 : 0) - finger.k) * (1 - Math.exp(-dt * 10));

    // pose: rest -> feeling -> crossfade -> gestures
    const p: Pose = { ...REST, lookX: look.x, lookY: look.y };
    const m = state.mood;
    let moodAmt = 0;
    let mouth = 0;
    if (m) {
      const def = MOODS[m.name];
      m.t += dt;
      while (m.fired < def.fx.length && def.fx[m.fired][0] <= m.t) spawn(def.fx[m.fired++][1]);
      if (m.t >= def.dur) {
        state.mood = null;
        setMood(null);
      } else {
        const env = smoothstep(0, 0.25, m.t) * (1 - smoothstep(def.dur - 0.5, def.dur, m.t));
        const mp = def.pose(m.t);
        for (const k of POSE_KEYS) if (mp[k] !== undefined) p[k] = mix(p[k], mp[k]!, env);
        if (env > 0.4) mouth = def.mouth(m.t);
        moodAmt = env;
        tintTarget = def.tint;
      }
    }
    if (fadeFrom && fade > 0) {
      fade = Math.max(0, fade - dt / 0.35);
      for (const k of POSE_KEYS) p[k] = mix(p[k], fadeFrom[k], fade);
    }
    for (let i = gestures.length - 1; i >= 0; i--) {
      const g = gestures[i];
      g.t += dt;
      const def = GESTURES[g.kind];
      if (g.t >= def.dur) {
        gestures.splice(i, 1);
        continue;
      }
      const add = def.add(g.t);
      for (const k of POSE_KEYS) if (add[k] !== undefined) p[k] = k === "eyeCurve" ? Math.max(p[k], add[k]!) : p[k] + add[k]!;
    }
    // Voice: the mouth opens and the body bobs a little with each word.
    const v = Math.max(0, voice.value);
    if (v > 0.001) {
      p.mouthH += 0.065 * v;
      p.mouthW += 0.015 * v;
      p.dy += 0.022 * v;
    }
    if (lid < 0.999 && p.eyeCurve < 0.5) p.eyeTop = mix(p.eyeBottom, p.eyeTop, lid);
    p.eyeTop = Math.max(p.eyeTop, p.eyeBottom);
    pose = p;
    curMouth = mouth;

    // colour: the tips follow the feeling over about half a second
    const tk = 1 - Math.exp(-dt / 0.16);
    const tc = moodAmt > 0 ? tintTarget : tint.c;
    for (let i = 0; i < 3; i++) tint.c[i] += (tc[i] - tint.c[i]) * tk;
    tint.a += (moodAmt - tint.a) * tk;
    if (glowKind) glow.c = glow.c.map((c, i) => c + (GLOW[glowKind!][i] - c) * tk) as Vec3;
    glow.a += ((glowKind ? 1 : 0) - glow.a) * (1 - Math.exp(-dt / 0.2));

    // ball and the drop-in
    ball += (ballTarget - ball) * (1 - Math.exp(-dt * 3.2));
    if (Math.abs(ballTarget - ball) < 0.002) ball = ballTarget;
    roll += dt * 1.3 * ball;
    if (drop < 1) drop = Math.min(1, drop + dt / 0.9);
    if (poke.age >= 0) {
      poke.age += dt;
      if (poke.age > 2) poke.age = -1;
    }
    for (let i = particles.length - 1; i >= 0; i--) {
      const q = particles[i];
      q.age += dt;
      q.x += q.vx * dt;
      q.y += q.vy * dt;
      if (q.age >= q.life) particles.splice(i, 1);
    }
  };
  let tintTarget: Vec3 = [1, 1, 1];
  let curMouth = 0;

  const resize = () => {
    const r = host.getBoundingClientRect();
    const ratio = Math.max(2, Math.min(3, hooks.maxDpr ?? window.devicePixelRatio ?? 1));
    const w = Math.max(2, Math.round(r.width * ratio));
    const h = Math.max(2, Math.round(r.height * ratio));
    for (const c of [canvas, shadowCanvas, fxCanvas])
      if (c.width !== w || c.height !== h) {
        c.width = w;
        c.height = h;
      }
  };

  const draw = () => {
    resize();
    const W = canvas.width;
    const H = canvas.height;
    const aspect = W / H;
    const frameCy = (mesh.floor + mesh.top) / 2 + 0.07;
    const frameR = Math.sqrt(mesh.area / Math.PI);
    const halfW = mesh.side + 0.22;
    const dist = Math.max(1.86 * frameR * Math.max(1, 0.93 / aspect), (halfW * 1.12) / aspect) / Math.tan(FOV / 2) / zoom;
    eye = [0, frameCy + dist * 0.12, dist];
    VP = chain(perspective(FOV, aspect, 0.1, 80), lookAt(eye, [0, frameCy, 0], [0, 1, 0]));

    const p = pose;
    const breathe = 1 + 0.012 * Math.sin(time * 2.1);
    const sy = (1 - p.squash) * breathe;
    const sxz = 1 / Math.sqrt(Math.max(0.3, sy));
    const dropY = drop < 1 ? (1 - drop) ** 2 * 2.2 - 0.06 * Math.sin(drop * Math.PI) * (drop > 0.7 ? 1 : 0) : 0;
    const shake = p.shake * (Math.sin(time * 53) + Math.sin(time * 37 + 1)) * 0.5;
    const sway = 0.08 * Math.sin(time * 0.9) * ball;
    const F = mesh.floor;
    const style = def.style ?? "fur";
    const hover = style === "bot" ? 0.035 * Math.sin(time * 1.8) * (1 - ball) : style === "spirit" ? 0.025 * Math.sin(time * 1.5) * (1 - ball) : 0;
    M = chain(
      translation(shake + sway, F + p.dy + dropY + hover, 0),
      // The head's share of the look comes from the slower spring; a feeling's own look stays as it was.
      rotationY(p.yaw + (p.lookX - look.x + head.x) * 0.12),
      rotationX(p.pitch - (p.lookY - look.y + head.y) * 0.08),
      rotationZ(p.roll),
      scaling(sxz, sy, sxz),
      translation(0, -F, 0),
    );
    if (finger.inside) {
      const hit = pick(finger.nx, finger.ny);
      finger.hit = !!hit;
      if (hit) finger.p = hit;
    }

    gl.viewport(0, 0, W, H);
    gl.clearColor(0, 0, 0, 0);
    gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
    gl.enable(gl.DEPTH_TEST);
    gl.depthFunc(gl.LEQUAL);
    gl.enable(gl.CULL_FACE);
    gl.disable(gl.BLEND);
    gl.depthMask(true);

    const ballR = mesh.ballR * (1 + 0.04 * Math.sin(time * 3.3) * ball);
    const ballO: Vec3 = [mesh.ballC[0], F + ballR, mesh.ballC[2]];
    const c = def.colors;
    const pulse = glowKind === "talking" ? 0.6 + 0.4 * Math.sin(time * 9) * Math.sin(time * 3.7) : 0.55 + 0.45 * Math.sin(time * 3.9);
    // LED colour (Droid): follows the feeling, pulses while listening or talking
    const ledK = 1 + 0.35 * glow.a * pulse;
    const led: Vec3 = [0, 1, 2].map((i) => mix(LED[i], tint.c[i], tint.a * 0.85) * ledK) as Vec3;
    // Art's starlight core: a slow shimmer, driven by the voice pulse while talking, a slow 0.6 Hz breathe while thinking (balled up)
    let coreI = 0.85 + 0.15 * Math.sin(time * 1.6);
    if (glowKind === "talking") coreI = mix(coreI, 0.9 + 0.55 * pulse, glow.a);
    else if (glowKind === "listening") coreI = mix(coreI, 1 + 0.12 * pulse, glow.a);
    coreI = mix(coreI, 1 + 0.25 * Math.sin(time * Math.PI * 2 * 0.6), ball);
    // wings: a gentle idle flutter on top of the feeling's ear pose
    const flutter = style === "spirit" ? 0.05 * Math.sin(time * 2.6) * (1 - ball) : 0;
    if (style === "fur") {
    const { u } = fur;
    gl.useProgram(fur.p);
    gl.uniformMatrix4fv(u("uVP"), false, VP);
    gl.uniformMatrix4fv(u("uModel"), false, M);
    gl.uniform1f(u("uLayers"), LAYERS);
    gl.uniform1f(u("uLen"), FUR_LEN * p.furLen * (1 - 0.15 * ball));
    gl.uniform1f(u("uGrav"), p.furGrav * (1 - ball));
    gl.uniform1f(u("uMess"), p.furMess);
    gl.uniform1f(u("uTime"), time);
    gl.uniform4f(u("uArm"), p.armL + 0.04 * Math.sin(time * 2.1), p.armR + 0.04 * Math.sin(time * 2.1), p.earOut, p.earBack);
    gl.uniform3fv(u("uArmPivot"), def.arms?.pivot ?? [0, 0, 0]);
    gl.uniform3fv(u("uEarPivot"), def.ears?.pivot ?? [0, 0, 0]);
    gl.uniform4f(u("uBall"), ball, ballR, roll, 0);
    gl.uniform3fv(u("uBallC"), mesh.ballC);
    gl.uniform3fv(u("uBallO"), ballO);
    gl.uniform4f(u("uFinger"), finger.p[0], finger.p[1], finger.p[2], finger.k * (1 - ball));
    gl.uniform4f(u("uPoke"), poke.p[0], poke.p[1], poke.p[2], poke.age);
    const faceFur = new Float32Array(16);
    mesh.features.slice(0, 4).forEach((f, i) => {
      const r = f.kind === "eye" ? Math.max(def.eye.rx, def.eye.ry) * 1.7 : f.kind === "mouth" ? 0.12 : f.kind === "nose" ? 0.1 : 0;
      faceFur.set([f.c[0], f.c[1], f.c[2], r], i * 4);
    });
    gl.uniform4fv(u("uFace[0]"), faceFur);
    gl.uniform1f(u("uDensity"), DENSITY);
    gl.uniform1f(u("uThick"), THICK);
    gl.uniform1f(u("uSwirl"), smoothstep(0.55, 1, ball));
    gl.uniform1f(u("uBlush"), p.blush);
    gl.uniform3fv(u("uCol"), rgb(c.fur));
    gl.uniform3fv(u("uTip"), rgb(c.tips));
    gl.uniform3fv(u("uBlushCol"), rgb(c.blush));
    gl.uniform3fv(u("uPatchCol"), rgb(c.patch ?? c.tips));
    gl.uniform3fv(u("uMuzzle"), mesh.muzzle);
    gl.uniform3fv(u("uCheekL"), mesh.cheeks[0]);
    gl.uniform3fv(u("uCheekR"), mesh.cheeks[1]);
    gl.uniform3fv(u("uEye"), eye);
    gl.uniform1i(u("uPatch"), def.patch);
    gl.uniform4f(u("uMood"), tint.c[0], tint.c[1], tint.c[2], tint.a);
    gl.uniform4f(u("uGlow"), glow.c[0], glow.c[1], glow.c[2], glow.a * pulse * 0.9);
    // Soft strand edges: alpha-to-coverage with colour only, then alpha 1 on every covered sample,
    // so the transparent canvas stays correctly premultiplied.
    gl.bindVertexArray(vao);
    gl.enable(gl.SAMPLE_ALPHA_TO_COVERAGE);
    gl.colorMask(true, true, true, false);
    gl.drawElementsInstanced(gl.TRIANGLES, count, gl.UNSIGNED_INT, 0, LAYERS);
    gl.disable(gl.SAMPLE_ALPHA_TO_COVERAGE);
    gl.colorMask(false, false, false, true);
    gl.depthFunc(gl.GREATER);
    gl.depthMask(false);
    gl.disable(gl.CULL_FACE);
    gl.useProgram(cover.p);
    gl.bindVertexArray(quadVao);
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
    gl.colorMask(true, true, true, true);
    gl.depthFunc(gl.LEQUAL);
    gl.depthMask(true);
    } else {
      // gel / bot: the bare surface once, one draw call
      const su = skin.u;
      gl.useProgram(skin.p);
      gl.uniformMatrix4fv(su("uVP"), false, VP);
      gl.uniformMatrix4fv(su("uModel"), false, M);
      gl.uniform1f(su("uTime"), time);
      gl.uniform1f(su("uWobble"), style === "gel" ? (0.012 + 0.01 * glow.a) * (1 - 0.5 * ball) : 0);
      gl.uniform4f(su("uArm"), p.armL + 0.04 * Math.sin(time * 2.1), p.armR + 0.04 * Math.sin(time * 2.1), p.earOut + flutter, p.earBack);
      gl.uniform3fv(su("uArmPivot"), def.arms?.pivot ?? [0, 0, 0]);
      gl.uniform3fv(su("uEarPivot"), def.ears?.pivot ?? [0, 0, 0]);
      gl.uniform4f(su("uBall"), ball, ballR, roll, 0);
      gl.uniform3fv(su("uBallC"), mesh.ballC);
      gl.uniform3fv(su("uBallO"), ballO);
      gl.uniform4f(su("uPoke"), poke.p[0], poke.p[1], poke.p[2], poke.age);
      gl.uniform1i(su("uStyle"), style === "gel" ? 1 : style === "spirit" ? 3 : 2);
      gl.uniform4f(su("uCore"), coreI, 0, 0, 0);
      gl.uniform1f(su("uBallR"), ballR);
      gl.uniform1f(su("uBlush"), p.blush);
      gl.uniform1f(su("uBallAmt"), ball);
      gl.uniform2f(su("uSpan"), mesh.floor, mesh.top);
      gl.uniform3fv(su("uEye"), eye);
      gl.uniform3fv(su("uCheekL"), mesh.cheeks[0]);
      gl.uniform3fv(su("uCheekR"), mesh.cheeks[1]);
      const eyes = mesh.features.filter((f) => f.kind === "eye");
      const mouthF = mesh.features.find((f) => f.kind === "mouth");
      gl.uniform3fv(su("uFaceL"), eyes[0]?.c ?? [0, -9, 0]);
      gl.uniform3fv(su("uFaceR"), eyes[1]?.c ?? [0, -9, 0]);
      gl.uniform3fv(su("uMouth"), mouthF?.c ?? [0, -9, 0]);
      gl.uniform3fv(su("uLed"), led);
      gl.uniform4f(su("uMood"), tint.c[0], tint.c[1], tint.c[2], tint.a);
      gl.uniform4f(su("uGlow"), glow.c[0], glow.c[1], glow.c[2], glow.a * pulse * 0.9);
      gl.bindVertexArray(vao);
      gl.drawElements(gl.TRIANGLES, count, gl.UNSIGNED_INT, 0);
      if (style === "spirit") drawSpirit(ballR, ballO, coreI);
    }

    // face
    const faceAlpha = 1 - smoothstep(0.1, 0.5, ball);
    if (faceAlpha > 0.01) {
      gl.useProgram(face.p);
      gl.disable(gl.CULL_FACE);
      gl.enable(gl.BLEND);
      gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
      gl.depthMask(false);
      gl.bindVertexArray(quadVao);
      const fu = face.u;
      gl.uniformMatrix4fv(fu("uVP"), false, VP);
      gl.uniformMatrix4fv(fu("uModel"), false, M);
      gl.uniform4f(fu("uBall"), ball, ballR, roll, 0);
      gl.uniform3fv(fu("uBallC"), mesh.ballC);
      gl.uniform3fv(fu("uBallO"), ballO);
      gl.uniform1f(fu("uAlpha"), faceAlpha);
      gl.uniform1f(fu("uLed"), style === "bot" ? 1 : 0);
      gl.uniform1f(fu("uSpirit"), style === "spirit" ? 1 : 0);
      // fur lifts the face over the coat; gel and bot sit it just above the surface
      const len = style === "fur" ? FUR_LEN * p.furLen : 0.012;
      for (const f of mesh.features) {
        const r: Vec3 = f.kind === "whiskers" ? [f.r[0] * f.side, f.r[1] * f.side, f.r[2] * f.side] : f.r;
        gl.uniform3fv(fu("uC"), f.c);
        gl.uniform3fv(fu("uR"), r);
        gl.uniform3fv(fu("uU"), f.u);
        gl.uniform3fv(fu("uN"), f.n);
        let size: [number, number] = [0.16, 0.12];
        let kind = 1;
        let color = style === "bot" ? led : rgb(c.eyes);
        if (f.kind === "eye") {
          kind = 0;
          const s = 1.12 * p.eyeScale;
          size = [def.eye.rx * s, def.eye.ry * s];
          gl.uniform4f(fu("uP0"), p.eyeTop, p.eyeBottom, p.eyeSlant * (f.side > 0 ? 1 : -1), p.eyeCurve);
          gl.uniform4f(fu("uP1"), p.lookX, p.lookY, 0, 0);
          gl.uniform1f(fu("uLift"), len * 0.55);
        } else if (f.kind === "mouth") {
          if (style === "spirit") color = ART_MOUTH;
          gl.uniform4f(fu("uP0"), curMouth, p.mouthW, p.mouthH, 0);
          gl.uniform1f(fu("uLift"), len * 0.55);
        } else if (f.kind === "nose") {
          kind = 2;
          const n = def.nose!.r;
          size = [n[0] * 1.1, n[1] * 1.1];
          color = rgb(c.nose ?? c.eyes);
          gl.uniform1f(fu("uLift"), len * 0.7);
        } else {
          kind = 3;
          size = [0.24, 0.1];
          color = rgb(c.whiskers ?? c.eyes);
          gl.uniform1f(fu("uLift"), len * 1.05);
        }
        gl.uniform1i(fu("uKind"), kind);
        gl.uniform2f(fu("uSize"), size[0], size[1]);
        gl.uniform3fv(fu("uColor"), color);
        gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
      }
      gl.depthMask(true);
    }
    gl.bindVertexArray(null);
    drawShadow();
    drawFx();
  };

  /** Art's halo ring (planetary ring when balled up), the orbiting star spark and the starlight bloom. */
  const drawSpirit = (ballR: number, ballO: Vec3, coreI: number) => {
    const w = smoothstep(0, 1, ball);
    const bob = 0.02 * Math.sin(time * 1.4) * (1 - w);
    const center: Vec3 = [mix(0, ballO[0], w), mix(1.15 + bob, ballO[1], w), mix(0.02, ballO[2], w)];
    const R = mix(0.32, ballR + 0.2, w);
    const rows = tiltRows(mix(18, 16, w) * DEG, mix(-10, -16, w) * DEG);
    gl.disable(gl.CULL_FACE);
    gl.useProgram(ring.p);
    gl.uniformMatrix4fv(ring.u("uVP"), false, VP);
    gl.uniformMatrix4fv(ring.u("uModel"), false, M);
    gl.uniformMatrix3fv(ring.u("uTilt"), false, tiltMat3(rows));
    gl.uniform3fv(ring.u("uC"), center);
    gl.uniform1f(ring.u("uR"), R);
    gl.uniform1f(ring.u("uTube"), mix(0.015, 0.008, w));
    gl.uniform3fv(ring.u("uEye"), eye);
    gl.uniform3fv(ring.u("uColor"), ART_GOLD);
    gl.uniform1f(ring.u("uEmit"), mix(0.06, 0.3, w) + 0.08 * glow.a);
    gl.bindVertexArray(ringVao);
    gl.drawElements(gl.TRIANGLES, ringCount, gl.UNSIGNED_SHORT, 0);
    // camera right / up for the sprites
    const f = [0, (eye[1] - (mesh.floor + mesh.top) / 2 - 0.07), eye[2]];
    const fl = Math.hypot(f[1], f[2]) || 1;
    const camR: Vec3 = [1, 0, 0];
    const camU: Vec3 = [0, f[2] / fl, -f[1] / fl];
    gl.enable(gl.BLEND);
    gl.blendFuncSeparate(gl.ONE, gl.ONE, gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
    gl.depthMask(false);
    gl.useProgram(spark.p);
    gl.bindVertexArray(quadVao);
    gl.uniformMatrix4fv(spark.u("uVP"), false, VP);
    gl.uniformMatrix4fv(spark.u("uModel"), false, M);
    gl.uniform3fv(spark.u("uCamR"), camR);
    gl.uniform3fv(spark.u("uCamU"), camU);
    // starlight bloom in front of the chest core (the front of the orb when balled up)
    const coreAt: Vec3 = [mix(0, ballO[0], w), mix(-0.34, ballO[1], w), mix(0.8, ballO[2] + ballR + 0.03, w)];
    const coreCol = [0, 1, 2].map((i) => mix(ART_CORE[i], tint.c[i], 0.5 * tint.a)) as Vec3;
    gl.uniform3fv(spark.u("uC"), coreAt);
    gl.uniform1f(spark.u("uSize"), 0.34);
    gl.uniform3fv(spark.u("uColor"), coreCol);
    gl.uniform1f(spark.u("uAlpha"), 0.22 * coreI);
    gl.uniform1f(spark.u("uSpin"), 0);
    gl.uniform1f(spark.u("uShape"), 0);
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
    // the orbiting 4-point star spark: 0.9 rad/s around the ring, bobbing and twinkling
    const ang = time * 0.9;
    const local = tiltApply(rows, [Math.cos(ang) * R, 0.02 * Math.sin(time * 2.3), Math.sin(ang) * R]);
    const sparkAt: Vec3 = [center[0] + local[0], center[1] + local[1], center[2] + local[2]];
    const twinkle = 1 + 0.12 * Math.sin(time * 5.3);
    gl.uniform3fv(spark.u("uC"), sparkAt);
    gl.uniform1f(spark.u("uSize"), mix(0.165, 0.19, w) * twinkle);
    gl.uniform3fv(spark.u("uColor"), ART_SPARK);
    gl.uniform1f(spark.u("uAlpha"), 1);
    gl.uniform1f(spark.u("uSpin"), time * 0.8);
    gl.uniform1f(spark.u("uShape"), 1);
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
    gl.disable(gl.BLEND);
    gl.depthMask(true);
    gl.enable(gl.CULL_FACE);
  };

  const drawShadow = () => {
    const W = shadowCanvas.width;
    sctx.clearRect(0, 0, W, shadowCanvas.height);
    const lift = Math.max(0, pose.dy + (drop < 1 ? (1 - drop) ** 2 * 2.2 : 0));
    const a = transformPoint(VP, [0, mesh.floor, 0]);
    const b = transformPoint(VP, [mesh.side * 0.8, mesh.floor, 0]);
    const cx = (a[0] * 0.5 + 0.5) * W;
    const cy = (0.5 - a[1] * 0.5) * shadowCanvas.height;
    const rx = Math.abs(b[0] - a[0]) * 0.5 * W * (1 - 0.3 * Math.min(1, lift));
    if (rx < 1) return;
    const g = sctx.createRadialGradient(cx, cy, 0, cx, cy, rx);
    const k = 0.22 * (1 - 0.6 * Math.min(1, lift * 2));
    g.addColorStop(0, `rgba(0,0,0,${k})`);
    g.addColorStop(1, "rgba(0,0,0,0)");
    sctx.save();
    sctx.translate(cx, cy);
    sctx.scale(1, 0.22);
    sctx.translate(-cx, -cy);
    sctx.fillStyle = g;
    sctx.beginPath();
    sctx.arc(cx, cy, rx, 0, Math.PI * 2);
    sctx.fill();
    if ((def.style ?? "fur") === "bot" && ball < 0.5) {
      // Droid's hover ring: a soft cyan underglow that brightens while listening or talking
      const ga = (0.32 + 0.25 * glow.a) * (1 - 2 * ball);
      const rg = sctx.createRadialGradient(cx, cy, rx * 0.25, cx, cy, rx * 0.75);
      rg.addColorStop(0, "rgba(83,242,255,0)");
      rg.addColorStop(0.55, "rgba(83,242,255," + ga.toFixed(3) + ")");
      rg.addColorStop(1, "rgba(83,242,255,0)");
      sctx.fillStyle = rg;
      sctx.beginPath();
      sctx.arc(cx, cy, rx * 0.75, 0, Math.PI * 2);
      sctx.fill();
    }
    if ((def.style ?? "fur") === "spirit" && ball < 0.5) {
      // Art floats: a faint warm starlight pool under it
      const ga = (0.18 + 0.2 * glow.a) * (1 - 2 * ball);
      const rg = sctx.createRadialGradient(cx, cy, 0, cx, cy, rx * 0.7);
      rg.addColorStop(0, "rgba(255,207,92," + ga.toFixed(3) + ")");
      rg.addColorStop(1, "rgba(255,207,92,0)");
      sctx.fillStyle = rg;
      sctx.beginPath();
      sctx.arc(cx, cy, rx * 0.7, 0, Math.PI * 2);
      sctx.fill();
    }
    sctx.restore();
  };

  const drawFx = () => {
    if (!particles.length && !fxDirty) return;
    fctx.clearRect(0, 0, fxCanvas.width, fxCanvas.height);
    fxDirty = particles.length > 0;
    for (const q of particles) {
      const life = q.age / q.life;
      const a = Math.min(1, q.age / 0.15) * (1 - smoothstep(0.6, 1, life));
      fctx.globalAlpha = a;
      fctx.save();
      fctx.translate(q.x, q.y);
      const s = q.s * (q.kind === "sparkle" ? Math.sin(Math.min(1, life) * Math.PI) : 1);
      if (q.kind === "sparkle") {
        fctx.fillStyle = "#fff6c8";
        fctx.beginPath();
        for (let i = 0; i < 8; i++) {
          const r = i % 2 ? s * 0.28 : s;
          const ang = (i * Math.PI) / 4;
          fctx.lineTo(Math.cos(ang) * r, Math.sin(ang) * r);
        }
        fctx.fill();
      } else if (q.kind === "heart") {
        fctx.fillStyle = "#ff5a8a";
        fctx.scale(s / 20, s / 20);
        fctx.beginPath();
        fctx.moveTo(0, 6);
        fctx.bezierCurveTo(-12, -2, -8, -14, 0, -7);
        fctx.bezierCurveTo(8, -14, 12, -2, 0, 6);
        fctx.fill();
      } else if (q.kind === "tear") {
        fctx.fillStyle = "#7cc4ff";
        fctx.beginPath();
        fctx.moveTo(0, -s * 0.35);
        fctx.quadraticCurveTo(s * 0.25, 0, 0, s * 0.18);
        fctx.quadraticCurveTo(-s * 0.25, 0, 0, -s * 0.35);
        fctx.fill();
      } else if (q.kind === "anger") {
        fctx.strokeStyle = "#ff3b30";
        fctx.lineWidth = s * 0.14;
        fctx.lineCap = "round";
        for (const r of [0, Math.PI / 2, Math.PI, (3 * Math.PI) / 2]) {
          fctx.save();
          fctx.rotate(r);
          fctx.beginPath();
          fctx.moveTo(s * 0.12, s * 0.45);
          fctx.quadraticCurveTo(s * 0.12, s * 0.12, s * 0.45, s * 0.12);
          fctx.stroke();
          fctx.restore();
        }
      } else {
        const text = q.kind === "bang" ? "!" : q.kind === "zzz" ? "z" : "?";
        fctx.fillStyle = q.kind === "zzz" ? "#b9b2ff" : q.kind === "bang" ? "#ffd23f" : "#7fe3ff";
        fctx.font = `800 ${Math.round(s)}px system-ui, sans-serif`;
        fctx.textAlign = "center";
        fctx.textBaseline = "middle";
        fctx.fillText(text, 0, 0);
      }
      fctx.restore();
    }
    fctx.globalAlpha = 1;
  };

  const loop = (now: number) => {
    raf = 0;
    if (disposed || frozen) return;
    const dt = last ? Math.min(0.05, (now - last) / 1000) : 1 / 60;
    last = now;
    update(dt);
    draw();
    raf = requestAnimationFrame(loop);
  };
  const start = () => {
    if (!raf && !frozen && !disposed) {
      last = 0;
      raf = requestAnimationFrame(loop);
    }
  };
  start();

  const gesture = (kind: string) => {
    gestures.push({ kind, t: 0 });
  };

  const controller: FluffyController = {
    ok: true,
    ready: Promise.resolve(),
    canvas,
    get character() {
      return id;
    },
    set(v) {
      values = { ...values, ...v };
    },
    values: () => values,
    express,
    ball(on) {
      ballTarget = on ? 1 : 0;
    },
    glow(kind) {
      glowKind = kind;
    },
    voice(level) {
      voiceTarget = level === null ? null : clamp(level, 0, 1);
    },
    hop: () => gesture("hop"),
    wave: () => gesture("wave"),
    spin: () => gesture("spin"),
    poke: () => gesture("poke"),
    choose(next) {
      if (!CHARACTER_IDS.includes(next) || next === id) return;
      id = next;
      def = characterDef(id);
      mesh = buildMesh(def);
      upload();
      hooks.onCharacter?.(id);
    },
    get zoom() {
      return zoom;
    },
    set zoom(z: number) {
      zoom = Math.max(0.2, z);
    },
    stills: () => Promise.resolve({}),
    dispose() {
      disposed = true;
      if (raf) cancelAnimationFrame(raf);
      buffers.forEach((b) => gl.deleteBuffer(b));
      if (vao) gl.deleteVertexArray(vao);
      gl.deleteProgram(fur.p);
      gl.deleteProgram(face.p);
      gl.deleteProgram(cover.p);
      gl.deleteProgram(skin.p);
      gl.deleteProgram(ring.p);
      gl.deleteProgram(spark.p);
      gl.deleteBuffer(ringVb);
      gl.deleteBuffer(ringIb);
      gl.deleteVertexArray(ringVao);
      box.remove();
    },
    debug: {
      state,
      freeze(on) {
        frozen = on;
        if (!on) start();
        else if (raf) {
          cancelAnimationFrame(raf);
          raf = 0;
        }
      },
      advance(seconds) {
        update(seconds);
        draw();
      },
      finger(nx, ny, inside) {
        finger.nx = nx;
        finger.ny = ny;
        finger.inside = inside;
      },
      pokeAt(nx, ny) {
        const hit = pick(nx, ny);
        if (!hit) return false;
        poke = { p: hit, age: 0 };
        gesture("poke");
        return true;
      },
      frame: () => ({ floor: mesh.floor, top: mesh.top, side: mesh.side, area: mesh.area, ballR: mesh.ballR }),
    },
  };
  return controller;
}

export const FLUFFY_CHARACTERS = CHARACTER_IDS;
export const FLUFFY_MOODS = MOOD_NAMES;
