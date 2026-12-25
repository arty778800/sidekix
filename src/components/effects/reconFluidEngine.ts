/**
 * ReconFluidEngine v4 — Real-time WebGL2 Eulerian Stable Fluids (Navier-Stokes)
 * volumetric fire aura for Sidekix Grok Bot.
 *
 * Zero-dependency TypeScript module.
 * - 160x160 RGBA16F Navier-Stokes solver (curl, vorticity confinement, buoyancy,
 *   free-slip circular obstacle, Jacobi pressure projection, MacCormack scalar advection,
 *   combustion/cooling, smooth radial/elliptical boundary sponge, Dual-Kawase bloom).
 * - Strict premultiplied alpha invariant (rgb <= a) for macOS WKWebView transparency
 *   on both light and dark wallpapers, with guaranteed 0.0 alpha >= 0.08 UV inside all edges.
 * - Aerodynamic trailing-hemisphere injection for sleek comet ribbons on fast drags (up to 2000+ px/s).
 * - Configurable 3D midnight-navy sphere shading + electric sky-blue Fresnel rim + dynamic warm bounce light
 *   via frontCanvas ("full" | "rim-only" | "off").
 * - Runtime feature detection: RGBA16F linear -> RGBA16F manual bilinear -> RGBA32F -> Canvas2D fallback.
 */

export type FlamePalette = "recon" | "solar" | "plasma";
export type FlameMood =
  | "idle"
  | "listening"
  | "thinking"
  | "talking"
  | "error"
  | "happy"
  | "sleeping";
export type SphereOverlayMode = "full" | "rim-only" | "off";

export interface FluidSimParams {
  simResolution: number;
  pressureIters: number;
  pressureDecay: number;
  vorticity: number;
  buoyancy: number;
  smokeWeight: number;
  turbulence: number;
  turbScale: number;
  velDissipation: number;
  fuelInj: number;
  tempInj: number;
  smokeInj: number;
  coronaFuel: number;
  coronaTemp: number;
  jetSpeed: number;
  gust: number;
  vortexSeed: number;
  dragCoupling: number;
  burnRate: number;
  ignition: number;
  heatRelease: number;
  sootYield: number;
  cooling: number;
  fuelDecay: number;
  smokeDecay: number;
  macCormack: number;
  emissionExposure: number;
  detail: number;
  opacityK: number;
  alphaGain: number;
  smokeAlphaMax: number;
  coronaAlpha: number;
  haze: number;
  bloomIntensity: number;
  bloomAlpha: number;
  warmupSteps: number;
}

export interface ReconFluidOptions {
  canvas: HTMLCanvasElement;
  /** Optional front canvas (above sphere, below eyes for "full" or above eyes for "rim-only") */
  frontCanvas?: HTMLCanvasElement | null;
  /** Sphere overlay shading mode on frontCanvas. Default "off" (v4: OG matte-black sphere stays untouched) */
  sphereOverlayMode?: SphereOverlayMode;
  /**
   * v4: opt-in switch for the frontCanvas sphere overlay. Default false.
   * The overlay is painted only when enableFrontCanvas === true AND sphereOverlayMode !== "off".
   */
  enableFrontCanvas?: boolean;
  /** Sphere center X in normalized CSS canvas coords (0..1, left to right). Default 0.5 */
  centerX?: number;
  /** Sphere center Y in normalized CSS canvas coords (0..1, top to bottom). Default 0.5 */
  centerY?: number;
  /** Sphere radius in normalized canvas width (e.g. 48/320 = 0.15). Default 0.15 */
  radius?: number;
  simResolution?: number;
  palette?: FlamePalette;
  mood?: FlameMood;
  intensity?: number;
  warmupSteps?: number;
  maxDpr?: number;
  autoStart?: boolean;
  preserveDrawingBuffer?: boolean;
  params?: Partial<FluidSimParams>;
}

export interface FluidDiagnostics {
  backend: "webgl2-half" | "webgl2-float" | "webgl2-nearest" | "fallback";
  simResolution: number;
  linearFilter: boolean;
  frameCount: number;
}

export const DEFAULT_FLUID_PARAMS: FluidSimParams = {
  simResolution: 160,
  pressureIters: 18,
  pressureDecay: 0.8,
  vorticity: 26.0,
  buoyancy: 0.55,
  smokeWeight: 0.04,
  turbulence: 0.74,
  turbScale: 2.35,
  velDissipation: 0.48,
  fuelInj: 3.10,
  tempInj: 3.30,
  smokeInj: 0.55,
  coronaFuel: 0.16,
  coronaTemp: 0.07,
  jetSpeed: 0.62,
  gust: 0.30,
  vortexSeed: 1.05,
  dragCoupling: 0.50,
  burnRate: 1.85,
  ignition: 0.24,
  heatRelease: 0.78,
  sootYield: 0.45,
  cooling: 3.15,
  fuelDecay: 2.05,
  smokeDecay: 1.60,
  macCormack: 0.74,
  emissionExposure: 0.76,
  detail: 0.55,
  opacityK: 0.96,
  alphaGain: 0.97,
  smokeAlphaMax: 0.10,
  coronaAlpha: 0.86,
  haze: 0.10,
  bloomIntensity: 0.55,
  bloomAlpha: 0.42,
  warmupSteps: 105,
};

const PALETTE_INDEX: Record<FlamePalette, number> = {
  recon: 0,
  solar: 1,
  plasma: 2,
};

interface FBO {
  tex: WebGLTexture;
  fbo: WebGLFramebuffer;
  width: number;
  height: number;
}

interface DoubleFBO {
  read: FBO;
  write: FBO;
  swap(): void;
}

interface ProgramInfo {
  program: WebGLProgram;
  uniforms: Record<string, WebGLUniformLocation | null>;
}

const VERT_SRC = `#version 300 es
precision highp float;
const vec2 POS[3] = vec2[3](
  vec2(-1.0, -1.0),
  vec2( 3.0, -1.0),
  vec2(-1.0,  3.0)
);
out vec2 vUv;
void main() {
  vec2 p = POS[gl_VertexID];
  vUv = p * 0.5 + 0.5;
  gl_Position = vec4(p, 0.0, 1.0);
}
`;

function makeFragHeader(manualBilinear: boolean): string {
  return `#version 300 es
precision highp float;
precision highp sampler2D;
in vec2 vUv;
out vec4 o;
uniform vec2 uCenter;
uniform float uRs;
uniform float uH;

float sphereSdf(vec2 uv) {
  return length(uv - uCenter) - (uRs * 0.95);
}

// Smooth radial/elliptical distance mask centered on uCenter.
// Guarantees exact 0.0 well inside all 4 canvas borders (margin >= 0.08 UV)
// with zero straight lines or rectangular box edges!
float radialBoundaryMask(vec2 uv, float innerFrac, float margin) {
  vec2 d = uv - uCenter;
  float rx = (d.x >= 0.0 ? (1.0 - uCenter.x) : uCenter.x) - margin;
  float ry = (d.y >= 0.0 ? (1.0 - uCenter.y) : uCenter.y) - margin;
  float nd = length(vec2(d.x / max(rx, 0.05), d.y / max(ry, 0.05)));
  return 1.0 - smoothstep(innerFrac, 1.0, nd);
}

${
  manualBilinear
    ? `vec4 T(sampler2D s, vec2 uv) {
  vec2 sz = vec2(textureSize(s, 0));
  vec2 st = uv * sz - 0.5;
  vec2 i = floor(st);
  vec2 f = fract(st);
  vec2 base = (i + 0.5) / sz;
  vec2 stepUv = 1.0 / sz;
  vec4 a = texture(s, base);
  vec4 b = texture(s, base + vec2(stepUv.x, 0.0));
  vec4 c = texture(s, base + vec2(0.0, stepUv.y));
  vec4 d = texture(s, base + stepUv);
  return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}`
    : `#define T(s, uv) texture(s, uv)`
}

float hash21(vec2 p) {
  p = fract(p * vec2(123.34, 456.21));
  p += dot(p, p + 45.32);
  return fract(p.x * p.y);
}

float vnoise(vec2 p) {
  vec2 i = floor(p);
  vec2 f = fract(p);
  f = f * f * (3.0 - 2.0 * f);
  float a = hash21(i);
  float b = hash21(i + vec2(1.0, 0.0));
  float c = hash21(i + vec2(0.0, 1.0));
  float d = hash21(i + vec2(1.0, 1.0));
  return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}
`;
}

const FRAG_EMIT_VEL = `
uniform sampler2D uVelocity;
uniform vec2 uBodyVel;
uniform float uTime;
uniform float uDt;
uniform float uJetSpeed;
uniform float uGust;
uniform float uVortexSeed;
uniform float uDragCoupling;
uniform float uIntensity;

void main() {
  vec2 v = T(uVelocity, vUv).xy;
  vec2 up = vec2(0.0, 1.0);
  float spRaw = length(uBodyVel);
  // Smooth hyperbolic soft-clamp so 2000 px/s drags stay sleek & aerodynamic, never slamming into walls
  float sp = tanh(spRaw * 0.65) * 1.45;
  vec2 back = spRaw > 0.02 ? (-uBodyVel / spRaw) : up;
  float k = smoothstep(0.04, 0.58, spRaw);
  vec2 dir = normalize(mix(up, normalize(back + vec2(0.0, 0.14)), k));
  vec2 tang = vec2(-dir.y, dir.x);

  vec2 rel = vUv - uCenter;
  float rLen = length(rel);
  vec2 rNorm = rel / max(rLen, 1e-5);
  float sd = sphereSdf(vUv);

  float g1 = sin(uTime * 2.05) + 0.48 * sin(uTime * 3.45 + 1.1);
  float g2 = cos(uTime * 1.42 + 0.6);

  float axial = dot(rel, dir);
  float lateral = dot(rel, tang);
  float rearDot = dot(rNorm, dir);

  // Tighten jet onto trailing hemisphere during motion so leading edge stays razor-clean
  float rearStart = mix(-0.36, -0.18, k);
  float rearEnd = mix(0.30, 0.46, k);
  float rearArc = smoothstep(rearStart, rearEnd, rearDot);
  float emitShell = exp(-pow(max(sd - uRs * 0.20, 0.0) / (uRs * mix(0.80, 0.72, k)), 2.0)) * step(-uH, sd);

  float speedMult = 1.0 + min(sp * 0.62, 0.82);
  vec2 clampedBodyVel = spRaw > 1e-4 ? (uBodyVel / spRaw) * sp : vec2(0.0);
  vec2 jet = dir * (uJetSpeed * speedMult)
           + tang * (uGust * mix(1.0, 0.65, k) * (g1 * 0.85 + 0.40 * g2))
           + clampedBodyVel * (-uDragCoupling * 0.34);

  // Narrower lateral fan during fast drag for sleek comet ribbons
  float fan = clamp(lateral / (uRs * mix(0.95, 0.72, k)), -1.0, 1.0) * mix(0.46, 0.28, k);
  jet += tang * fan * uJetSpeed * (0.85 + 0.35 * sin(uTime * 2.4 + axial / uRs * 2.0));

  v += jet * emitShell * rearArc * uDt * 3.0 * uIntensity;

  // Crisp Karman-like ribbon curl in the trailing wake
  float wakeWidth = mix(1.42, 1.24, k);
  float wakeZone = smoothstep(uRs * 0.28, uRs * 1.05, axial)
                 * exp(-pow(lateral / (uRs * wakeWidth), 2.0))
                 * exp(-max(axial - uRs * 1.45, 0.0) / (uRs * 1.85));
  float wave1 = sin(axial / uRs * 2.9 - uTime * 3.9);
  float wave2 = cos(lateral / uRs * 2.5 + uTime * 2.3);
  v += tang * (wave1 * uVortexSeed) * wakeZone * uDt * 3.5 * uIntensity;
  v += dir * (wave2 * uVortexSeed * 0.44) * wakeZone * uDt * 2.5 * uIntensity;

  // Smooth aerodynamic wrap around sphere shoulders into the trailing wake
  float wrapZone = exp(-pow((rLen - uRs * 1.12) / (uRs * 0.26), 2.0));
  vec2 wrapDir = dir - rNorm * dot(dir, rNorm);
  v += wrapDir * (0.58 + sp * 0.62) * wrapZone * uDt * 2.3 * uIntensity;

  if (sd < 0.0) v = vec2(0.0);
  o = vec4(v, 0.0, 1.0);
}
`;

const FRAG_EMIT_SCALARS = `
uniform sampler2D uScalars;
uniform vec2 uBodyVel;
uniform float uTime;
uniform float uDt;
uniform float uFuelInj;
uniform float uTempInj;
uniform float uSmokeInj;
uniform float uCoronaFuel;
uniform float uCoronaTemp;
uniform float uIntensity;

void main() {
  vec4 s = T(uScalars, vUv);
  vec2 up = vec2(0.0, 1.0);
  float spRaw = length(uBodyVel);
  float sp = tanh(spRaw * 0.65) * 1.45;
  vec2 back = spRaw > 0.02 ? (-uBodyVel / spRaw) : up;
  float k = smoothstep(0.04, 0.58, spRaw);
  vec2 dir = normalize(mix(up, normalize(back + vec2(0.0, 0.14)), k));
  vec2 tang = vec2(-dir.y, dir.x);

  vec2 rel = vUv - uCenter;
  float rLen = length(rel);
  vec2 rNorm = rel / max(rLen, 1e-5);
  float sd = sphereSdf(vUv);

  float g1 = sin(uTime * 2.05) + 0.45 * sin(uTime * 3.35 + 1.1);
  float g2 = sin(uTime * 2.75 - 0.8);
  float pulse = 0.88 + 0.12 * sin(uTime * 3.6 + 0.4);

  float rearDot = dot(rNorm, dir);
  // Aerodynamic trailing-hemisphere bias when moving: ZERO fog spewed ahead of the sphere!
  float rearBroad = smoothstep(mix(-0.36, -0.18, k), mix(0.32, 0.48, k), rearDot);
  float rearHot   = smoothstep(mix(-0.08,  0.02, k), mix(0.55, 0.66, k), rearDot);

  // v4: crown-hugging emission. At idle the source is a band sitting right on the
  // upper arc (~10 o'clock -> 2 o'clock); under drag it stretches into the trailing wake.
  float lobeSpread = mix(0.62, 0.50, k);
  float lobeRad = uRs * mix(0.40, 0.50, k);
  float lobeDist = uRs * mix(0.98, 1.08, k);
  vec2 E1 = uCenter + dir * lobeDist + tang * (uRs * (lobeSpread + 0.10 * g1));
  vec2 E2 = uCenter + dir * lobeDist - tang * (uRs * (lobeSpread - 0.10 * g1));
  vec2 E3 = uCenter + dir * (uRs * 1.00) + tang * (uRs * (0.16 * g2));

  float inv2s = 1.0 / (2.0 * lobeRad * lobeRad);
  float lobe1 = exp(-dot(vUv - E1, vUv - E1) * inv2s);
  float lobe2 = exp(-dot(vUv - E2, vUv - E2) * inv2s);
  float lobe3 = exp(-dot(vUv - E3, vUv - E3) / (2.0 * (uRs * 0.34) * (uRs * 0.34)));
  float lobes = max(max(lobe1, lobe2) * 0.85, lobe3) ;

  // Thin radial shell hugging the silhouette (thicker downstream when dragging)
  float shellW = uRs * mix(0.30, 0.44, k);
  float arcShell = exp(-pow(max(sd - uRs * 0.02, 0.0) / shellW, 2.0)) * step(-uH, sd);
  // Idle crown arc: concentrated around the top, fading toward 9/3 o'clock
  float crownArc = smoothstep(mix(0.02, -0.30, k), mix(0.62, 0.40, k), rearDot);
  float rim = exp(-pow(max(sd - uRs * 0.04, 0.0) / (uRs * 0.18), 2.0)) * step(-uH, sd);
  // Suppress leading-edge fluid smoke when moving so only crisp icy-blue Fresnel corona kisses the front
  float rimSmokeMask = mix(0.35, 0.04, k) * smoothstep(-0.28, 0.30, rearDot);

  float hotSrc = (arcShell * crownArc * 1.05 + lobes * rearBroad * mix(0.55, 0.72, k)) * pulse * uIntensity;
  float smokeSrc = (arcShell * rearBroad * 0.55 + lobes * rearBroad * 0.45) * pulse * uIntensity;
  // Soft-capped speed gain so violent 2000 px/s drags never over-pack fog
  float speedGain = 1.0 + min(sp * 0.24, 0.30);

  s.r += (uFuelInj * hotSrc * speedGain + uCoronaFuel * rim * rimSmokeMask * uIntensity) * uDt;
  s.g += (uTempInj * hotSrc * speedGain + uCoronaTemp * rim * rimSmokeMask * uIntensity) * uDt;
  s.b += (uSmokeInj * smokeSrc * speedGain + 0.40 * uSmokeInj * rim * rimSmokeMask * uIntensity) * uDt;

  if (sd < -uH) s.rgb = vec3(0.0);
  // Soft-clamp scalars cleanly so smoke never saturates into milky fog walls
  o = vec4(
    clamp(s.r, 0.0, 2.5),
    clamp(s.g, 0.0, 2.6),
    clamp(s.b, 0.0, 1.85),
    clamp(s.a, 0.0, 1.0)
  );
}
`;

const FRAG_CURL = `
uniform sampler2D uVelocity;
void main() {
  float L = T(uVelocity, vUv - vec2(uH, 0.0)).y;
  float R = T(uVelocity, vUv + vec2(uH, 0.0)).y;
  float B = T(uVelocity, vUv - vec2(0.0, uH)).x;
  float Tt = T(uVelocity, vUv + vec2(0.0, uH)).x;
  float w = 0.5 * ((R - L) - (Tt - B));
  o = vec4(w, 0.0, 0.0, 1.0);
}
`;

const FRAG_VORTICITY = `
uniform sampler2D uVelocity;
uniform sampler2D uCurl;
uniform sampler2D uScalars;
uniform vec2 uBodyVel;
uniform float uTime;
uniform float uDt;
uniform float uVorticity;
uniform float uBuoyancy;
uniform float uSmokeWeight;
uniform float uTurbulence;
uniform float uTurbScale;
uniform float uVelDissipation;

void main() {
  float L = T(uCurl, vUv - vec2(uH, 0.0)).x;
  float R = T(uCurl, vUv + vec2(uH, 0.0)).x;
  float B = T(uCurl, vUv - vec2(0.0, uH)).x;
  float Tt = T(uCurl, vUv + vec2(0.0, uH)).x;
  float C = T(uCurl, vUv).x;

  vec2 N = 0.5 * vec2(abs(Tt) - abs(B), abs(R) - abs(L));
  N /= (length(N) + 1e-5);
  vec2 force = vec2(N.x * C, -N.y * C) * uVorticity;

  vec4 sc = T(uScalars, vUv);
  float temp = sc.g;
  float smoke = sc.b;

  float spRaw = length(uBodyVel);
  vec2 up = vec2(0.0, 1.0);
  vec2 back = spRaw > 0.02 ? (-uBodyVel / spRaw) : up;
  float k = smoothstep(0.05, 0.65, spRaw);
  vec2 buoyDir = normalize(mix(up, normalize(back * 0.90 + up * 0.18), k));

  force += buoyDir * (uBuoyancy * temp) - up * (uSmokeWeight * smoke * (1.0 - 0.65 * k));

  // Silky curling turbulence
  vec2 p = vUv * uTurbScale + vec2(-uTime * 0.20, -uTime * 0.28);
  vec2 turb = vec2(
    sin(p.y * 6.28318 + 1.45 * sin(p.x * 3.2 + uTime * 0.95)),
    cos(p.x * 6.28318 + 1.25 * sin(p.y * 3.0 - uTime * 0.80))
  );
  force += turb * uTurbulence * smoothstep(0.03, 0.36, smoke + temp);

  vec2 v = T(uVelocity, vUv).xy + force * uDt;
  v *= exp(-uVelDissipation * uDt);

  // Smooth radial outer boundary sponge on velocity so fast drags never slam into walls
  float velSponge = radialBoundaryMask(vUv, 0.78, 0.05);
  v *= mix(0.35, 1.0, velSponge);

  v = clamp(v, vec2(-1.85), vec2(1.85));
  if (sphereSdf(vUv) < 0.0) v = vec2(0.0);
  o = vec4(v, 0.0, 1.0);
}
`;

const FRAG_DIVERGENCE = `
uniform sampler2D uVelocity;
void main() {
  vec2 L = T(uVelocity, vUv - vec2(uH, 0.0)).xy;
  vec2 R = T(uVelocity, vUv + vec2(uH, 0.0)).xy;
  vec2 B = T(uVelocity, vUv - vec2(0.0, uH)).xy;
  vec2 Tt = T(uVelocity, vUv + vec2(0.0, uH)).xy;

  if (sphereSdf(vUv - vec2(uH, 0.0)) < 0.0) L = vec2(0.0);
  if (sphereSdf(vUv + vec2(uH, 0.0)) < 0.0) R = vec2(0.0);
  if (sphereSdf(vUv - vec2(0.0, uH)) < 0.0) B = vec2(0.0);
  if (sphereSdf(vUv + vec2(0.0, uH)) < 0.0) Tt = vec2(0.0);

  float div = 0.5 * ((R.x - L.x) + (Tt.y - B.y));
  o = vec4(div, 0.0, 0.0, 1.0);
}
`;

const FRAG_PRESSURE_DECAY = `
uniform sampler2D uPressure;
uniform float uDecay;
void main() {
  o = vec4(T(uPressure, vUv).x * uDecay, 0.0, 0.0, 1.0);
}
`;

const FRAG_JACOBI = `
uniform sampler2D uPressure;
uniform sampler2D uDivergence;
void main() {
  float pc = T(uPressure, vUv).x;
  float L = T(uPressure, vUv - vec2(uH, 0.0)).x;
  float R = T(uPressure, vUv + vec2(uH, 0.0)).x;
  float B = T(uPressure, vUv - vec2(0.0, uH)).x;
  float Tt = T(uPressure, vUv + vec2(0.0, uH)).x;

  if (sphereSdf(vUv - vec2(uH, 0.0)) < 0.0) L = pc;
  if (sphereSdf(vUv + vec2(uH, 0.0)) < 0.0) R = pc;
  if (sphereSdf(vUv - vec2(0.0, uH)) < 0.0) B = pc;
  if (sphereSdf(vUv + vec2(0.0, uH)) < 0.0) Tt = pc;

  // Open outflow at outer domain border (p = 0 at border so fluid exits freely)
  if (vUv.x < uH * 1.5 || vUv.x > 1.0 - uH * 1.5 || vUv.y < uH * 1.5 || vUv.y > 1.0 - uH * 1.5) {
    o = vec4(0.0, 0.0, 0.0, 1.0);
    return;
  }

  float div = T(uDivergence, vUv).x;
  o = vec4((L + R + B + Tt - div) * 0.25, 0.0, 0.0, 1.0);
}
`;

const FRAG_GRADIENT = `
uniform sampler2D uPressure;
uniform sampler2D uVelocity;
void main() {
  float pc = T(uPressure, vUv).x;
  float L = T(uPressure, vUv - vec2(uH, 0.0)).x;
  float R = T(uPressure, vUv + vec2(uH, 0.0)).x;
  float B = T(uPressure, vUv - vec2(0.0, uH)).x;
  float Tt = T(uPressure, vUv + vec2(0.0, uH)).x;

  if (sphereSdf(vUv - vec2(uH, 0.0)) < 0.0) L = pc;
  if (sphereSdf(vUv + vec2(uH, 0.0)) < 0.0) R = pc;
  if (sphereSdf(vUv - vec2(0.0, uH)) < 0.0) B = pc;
  if (sphereSdf(vUv + vec2(0.0, uH)) < 0.0) Tt = pc;

  vec2 v = T(uVelocity, vUv).xy - 0.5 * vec2(R - L, Tt - B);
  float sd = sphereSdf(vUv);
  if (sd < 0.0) {
    v = vec2(0.0);
  } else if (sd < uH * 1.8) {
    vec2 n = normalize(vUv - uCenter + 1e-5);
    float vn = dot(v, n);
    if (vn < 0.0) v -= n * vn;
  }
  o = vec4(v, 0.0, 1.0);
}
`;

const FRAG_ADVECT_VEL = `
uniform sampler2D uVelocity;
uniform float uDt;
void main() {
  vec2 v = T(uVelocity, vUv).xy;
  vec2 coord = vUv - uDt * v;
  if (sphereSdf(coord) < 0.0) {
    vec2 n = normalize(coord - uCenter + 1e-5);
    coord = uCenter + n * (uRs * 0.95 + 0.35 * uH);
  }
  if (coord.x < uH || coord.x > 1.0 - uH || coord.y < uH || coord.y > 1.0 - uH) {
    o = vec4(0.0, 0.0, 0.0, 1.0);
    return;
  }
  vec2 res = T(uVelocity, coord).xy;
  if (sphereSdf(vUv) < 0.0) res = vec2(0.0);
  o = vec4(res, 0.0, 1.0);
}
`;

const FRAG_ADVECT_SCALAR_STEP = `
uniform sampler2D uVelocity;
uniform sampler2D uSource;
uniform float uDt;
void main() {
  vec2 v = T(uVelocity, vUv).xy;
  vec2 c = vUv - uDt * v;
  if (sphereSdf(c) < 0.0) {
    vec2 n = normalize(c - uCenter + 1e-5);
    c = uCenter + n * (uRs * 0.95 + 0.35 * uH);
  }
  if (c.x < uH || c.x > 1.0 - uH || c.y < uH || c.y > 1.0 - uH) {
    o = vec4(0.0);
    return;
  }
  o = T(uSource, c);
}
`;

const FRAG_MACCORMACK_CORRECT = `
uniform sampler2D uVelocity;
uniform sampler2D uOrig;
uniform sampler2D uFwd;
uniform sampler2D uBack;
uniform float uDt;
uniform float uMacCormack;

void main() {
  vec4 fwd = T(uFwd, vUv);
  if (uMacCormack < 0.05) {
    o = max(fwd, 0.0);
    return;
  }
  vec2 v = T(uVelocity, vUv).xy;
  vec2 cf = vUv - uDt * v;
  vec4 prev = T(uOrig, vUv);
  vec4 back = T(uBack, vUv);
  vec4 r = fwd + 0.5 * uMacCormack * (prev - back);

  vec2 g = cf / uH - 0.5;
  vec2 i = floor(g);
  vec2 base = (i + 0.5) * uH;
  vec4 s00 = T(uOrig, base);
  vec4 s10 = T(uOrig, base + vec2(uH, 0.0));
  vec4 s01 = T(uOrig, base + vec2(0.0, uH));
  vec4 s11 = T(uOrig, base + vec2(uH, uH));
  vec4 mn = min(min(s00, s10), min(s01, s11));
  vec4 mx = max(max(s00, s10), max(s01, s11));
  r = clamp(r, mn, mx);

  if (sphereSdf(cf) < uH * 1.5 || any(lessThan(cf, vec2(uH * 2.0))) || any(greaterThan(cf, vec2(1.0 - uH * 2.0)))) {
    r = fwd;
  }
  o = max(r, 0.0);
}
`;

const FRAG_COMBUSTION = `
uniform sampler2D uScalars;
uniform float uDt;
uniform float uBurnRate;
uniform float uIgnition;
uniform float uHeatRelease;
uniform float uSootYield;
uniform float uCooling;
uniform float uFuelDecay;
uniform float uSmokeDecay;

void main() {
  vec4 s = T(uScalars, vUv);
  float F = s.r;
  float Tm = s.g;
  float S = s.b;

  float ign = smoothstep(uIgnition * 0.5, uIgnition, Tm + F * 0.5);
  float burn = min(F, uBurnRate * F * (ign + 0.32) * uDt);
  F -= burn;
  Tm += burn * uHeatRelease;
  S += burn * uSootYield;

  // Radial distance cooling & dissipation so plume naturally tapers at 2.3-2.8R and dissolves smoothly
  float distR = length(vUv - uCenter) / max(uRs, 1e-4);
  float farCool = 1.0 + smoothstep(1.30, 2.15, distR) * 3.4;
  float farSmoke = 1.0 + smoothstep(1.70, 2.70, distR) * 3.4;

  Tm *= exp(-uCooling * farCool * uDt);
  F  *= exp(-uFuelDecay * farCool * uDt);
  S  *= exp(-uSmokeDecay * farSmoke * uDt);

  // Smooth radial/elliptical outer boundary sponge (zero square wall pile-up!)
  float sponge = radialBoundaryMask(vUv, 0.75, 0.07);
  float spongeDecay = exp(-uDt * 11.0 * (1.0 - sponge)) * mix(0.28, 1.0, sponge);
  vec4 res = vec4(F, Tm, S, s.a) * spongeDecay;

  if (sphereSdf(vUv) < -uH) res.rgb = vec3(0.0);
  o = res;
}
`;

const FRAG_DISPLAY = `
uniform sampler2D uScalars;
uniform float uTime;
uniform int uPalette;
uniform float uEmissionExposure;
uniform float uDetail;
uniform float uOpacityK;
uniform float uAlphaGain;
uniform float uSmokeAlphaMax;
uniform float uCoronaAlpha;
uniform float uHaze;
uniform float uIntensity;

vec3 reconRamp(float x) {
  // v4 OG Grok Bot crown ramp:
  // deep cobalt/sapphire glow -> electric indigo-violet -> hot coral-magenta -> blazing orange-amber
  // -> incandescent gold -> cream-yellow -> pure white-hot core.
  vec3 c0 = vec3(0.118, 0.361, 1.000); // deep cobalt/sapphire #1E5CFF
  vec3 c1 = vec3(0.384, 0.275, 1.000); // electric indigo-violet #6246FF
  vec3 c2 = vec3(1.000, 0.310, 0.471); // hot coral-magenta #FF4F78
  vec3 c3 = vec3(1.000, 0.549, 0.196); // blazing orange-amber #FF8C32
  vec3 c4 = vec3(1.000, 0.835, 0.416); // incandescent gold #FFD56A
  vec3 c5 = vec3(1.000, 0.961, 0.784); // cream-yellow #FFF5C8
  vec3 c6 = vec3(1.000, 1.000, 1.000); // pure white-hot core #FFFFFF
  vec3 c = mix(c0, c1, smoothstep(0.00, 0.16, x));
  c = mix(c, c2, smoothstep(0.12, 0.30, x));
  c = mix(c, c3, smoothstep(0.26, 0.46, x));
  c = mix(c, c4, smoothstep(0.44, 0.64, x));
  c = mix(c, c5, smoothstep(0.66, 0.84, x));
  c = mix(c, c6, smoothstep(0.84, 0.98, x));
  return c;
}

vec3 solarRamp(float x) {
  vec3 c0 = vec3(0.55, 0.16, 0.10);
  vec3 c1 = vec3(0.86, 0.30, 0.12);
  vec3 c2 = vec3(1.00, 0.48, 0.16);
  vec3 c3 = vec3(1.00, 0.68, 0.26);
  vec3 c4 = vec3(1.00, 0.84, 0.46);
  vec3 c5 = vec3(1.00, 0.95, 0.76);
  vec3 c6 = vec3(1.00, 1.00, 0.97);
  vec3 c = mix(c0, c1, smoothstep(0.00, 0.18, x));
  c = mix(c, c2, smoothstep(0.16, 0.36, x));
  c = mix(c, c3, smoothstep(0.34, 0.54, x));
  c = mix(c, c4, smoothstep(0.52, 0.70, x));
  c = mix(c, c5, smoothstep(0.68, 0.84, x));
  c = mix(c, c6, smoothstep(0.82, 0.96, x));
  return c;
}

vec3 plasmaRamp(float x) {
  vec3 c0 = vec3(0.16, 0.36, 1.00);
  vec3 c1 = vec3(0.30, 0.62, 1.00);
  vec3 c2 = vec3(0.56, 0.42, 1.00);
  vec3 c3 = vec3(0.88, 0.40, 0.96);
  vec3 c4 = vec3(1.00, 0.66, 0.92);
  vec3 c5 = vec3(1.00, 0.88, 0.98);
  vec3 c6 = vec3(1.00, 1.00, 1.00);
  vec3 c = mix(c0, c1, smoothstep(0.00, 0.18, x));
  c = mix(c, c2, smoothstep(0.16, 0.36, x));
  c = mix(c, c3, smoothstep(0.34, 0.54, x));
  c = mix(c, c4, smoothstep(0.52, 0.70, x));
  c = mix(c, c5, smoothstep(0.68, 0.84, x));
  c = mix(c, c6, smoothstep(0.82, 0.96, x));
  return c;
}

vec3 sampleRamp(float x) {
  if (uPalette == 1) return solarRamp(x);
  if (uPalette == 2) return plasmaRamp(x);
  return reconRamp(x);
}

vec3 coronaColor() {
  if (uPalette == 1) return vec3(1.00, 0.64, 0.30);
  if (uPalette == 2) return vec3(0.32, 0.82, 1.00);
  return vec3(0.20, 0.42, 1.00); // luminous cobalt/sapphire halo #3370FF
}

void main() {
  vec4 sRaw = T(uScalars, vUv);
  float rawMass = sRaw.g + sRaw.b;
  vec2 w = vec2(
    vnoise(vUv * 9.0 + vec2(uTime * 0.38, -uTime * 0.52)),
    vnoise(vUv * 9.0 + vec2(-uTime * 0.45, uTime * 0.34) + 17.3)
  ) - 0.5;
  vec2 uvS = clamp(vUv + w * uHaze * smoothstep(0.02, 0.40, rawMass) * uH * 3.2, vec2(0.0), vec2(1.0));

  vec4 s = T(uScalars, uvS);
  float F = s.r;
  float Tm = s.g;
  float S = s.b;

  // v4: crisp lick structure — higher-frequency modulation carves tongues without blur
  float n1 = vnoise(vUv * 11.0 + vec2(0.0, -uTime * 0.55));
  float n2 = vnoise(vUv * 23.0 + vec2(uTime * 0.30, -uTime * 0.95));
  float lick = 0.62 + 0.70 * (0.62 * n1 + 0.38 * n2);
  float ribbon = mix(1.0, lick, uDetail);

  float heat = clamp(Tm * uEmissionExposure, 0.0, 2.0);
  float fireMass = (Tm * 0.80 + F * 0.55) * ribbon;
  float smokeMass = (S * 0.92 + F * 0.12) * ribbon;
  // Heat coordinate: reaches 1.0 (white-hot) only in the hottest crown core
  float x = clamp(heat * 0.62 + (heat / (0.70 + smokeMass * 0.9)) * 0.18, 0.0, 1.0);

  vec2 rel = vUv - uCenter;
  float sd = length(rel) - uRs;
  float ang = atan(rel.y, rel.x);
  // tongues: angular + radial noise breaks the crown into separate licks
  float tongueN = vnoise(vec2(ang * 3.2, (length(rel) / uRs) * 2.2 - uTime * 0.9));
  float tongueN2 = vnoise(vec2(ang * 6.5 + 4.0, (length(rel) / uRs) * 3.4 - uTime * 1.4));
  float tongue = 0.55 + 0.75 * (0.6 * tongueN + 0.4 * tongueN2);
  x *= mix(1.0, tongue, 0.72);
  x = clamp(x, 0.0, 1.0);
  // Persistent white-hot contact band right on the crown arc (OG Grok Bot look),
  // only where the flame is actually burning, so the core reaches #FFFFFF every frame.
  float upDot = rel.y / max(length(rel), 1e-5);
  float contact = exp(-pow(max(sd, 0.0) / (uRs * 0.20), 1.6));
  float burning = smoothstep(0.30, 0.62, x);
  x = max(x, contact * burning * smoothstep(-0.05, 0.55, upDot) * 1.0);
  x = clamp(x, 0.0, 1.0);
  float shimmer = (vnoise(vec2(ang * 2.4, uTime * 0.95)) - 0.5) * uRs * 0.025;

  // Tight luminous cobalt halo hugging the silhouette, slightly stronger on the lower half
  float lower = 0.5 - 0.5 * rel.y / max(length(rel), 1e-5); // 0 top .. 1 bottom (sim y up)
  float haloGain = mix(0.78, 1.12, lower);
  float coronaTight = exp(-pow(max(sd + shimmer, 0.0) / (uRs * 0.13), 1.55)) * smoothstep(-uRs * 0.035, uRs * 0.012, sd);
  float coronaHalo  = exp(-pow(max(sd + shimmer, 0.0) / (uRs * 0.34), 1.9)) * smoothstep(-uRs * 0.035, uRs * 0.015, sd) * 0.38;
  float corona = max(coronaTight, coronaHalo) * haloGain;

  vec3 col = sampleRamp(x);
  vec3 cCol = coronaColor();
  // Outer cool silhouette blends toward the cobalt halo where the flame is not hot
  float coronaMix = clamp(corona, 0.0, 1.0) * (1.0 - smoothstep(0.22, 0.62, x)) * 0.92;
  col = mix(col, cCol, coronaMix);

  // Opacity: hot fire is near-opaque and emissive; cool smoke is almost invisible (no milky haze)
  float warmMask = smoothstep(0.10, 0.45, x);
  float warmAlpha = (1.0 - exp(-uOpacityK * 1.9 * fireMass)) * uAlphaGain;
  float coolAlpha = (1.0 - exp(-uOpacityK * 1.08 * smokeMass)) * uSmokeAlphaMax;
  float a = mix(coolAlpha, max(coolAlpha, warmAlpha), warmMask);
  // white-hot core fully opaque
  a = mix(a, 1.0, smoothstep(0.86, 0.99, x) * smoothstep(0.45, 0.85, warmAlpha));
  a = clamp(a, 0.0, 1.0);
  float coronaA = clamp(corona, 0.0, 1.0) * uCoronaAlpha * (1.0 - 0.55 * smoothstep(0.25, 0.7, x));
  a = max(a, coronaA);

  // Smooth elliptical/radial edge fade: guaranteed exact 0.0 at >= 0.09 UV inside all 4 canvas edges!
  float radFade = radialBoundaryMask(vUv, 0.72, 0.09);
  a *= radFade;

  // Hide inside solid sphere
  a *= smoothstep(-uRs * 0.03, uRs * 0.012, sd);
  a = clamp(a * uIntensity, 0.0, 1.0);

  // Strict premultiplied invariant: rgb <= a
  vec3 rgb = col * a;
  o = vec4(clamp(rgb, vec3(0.0), vec3(a)), a);
}
`;

const FRAG_KAWASE_DOWN = `
uniform sampler2D uSource;
uniform vec2 uHalfPixel;
void main() {
  vec4 s = T(uSource, vUv) * 4.0;
  s += T(uSource, vUv - uHalfPixel);
  s += T(uSource, vUv + uHalfPixel);
  s += T(uSource, vUv + vec2(uHalfPixel.x, -uHalfPixel.y));
  s += T(uSource, vUv - vec2(uHalfPixel.x, -uHalfPixel.y));
  o = s / 8.0;
}
`;

const FRAG_KAWASE_UP = `
uniform sampler2D uSource;
uniform vec2 uHalfPixel;
void main() {
  vec2 hp = uHalfPixel;
  vec4 s = T(uSource, vUv + vec2(-hp.x * 2.0, 0.0));
  s += T(uSource, vUv + vec2(-hp.x,  hp.y)) * 2.0;
  s += T(uSource, vUv + vec2(0.0,    hp.y * 2.0));
  s += T(uSource, vUv + vec2( hp.x,  hp.y)) * 2.0;
  s += T(uSource, vUv + vec2( hp.x * 2.0, 0.0));
  s += T(uSource, vUv + vec2( hp.x, -hp.y)) * 2.0;
  s += T(uSource, vUv + vec2(0.0,   -hp.y * 2.0));
  s += T(uSource, vUv + vec2(-hp.x, -hp.y)) * 2.0;
  o = s / 12.0;
}
`;

const FRAG_COMPOSITE = `
uniform sampler2D uEmit;
uniform sampler2D uBloom;
uniform float uBloomIntensity;
uniform float uBloomAlpha;

void main() {
  vec4 e = T(uEmit, vUv);
  vec4 b = T(uBloom, vUv);

  float bMax = max(max(b.r, b.g), b.b);
  // v4: bloom adds a luminous glow around the fire, but never lifts empty background
  // into a milky veil, and never dims the white-hot core.
  float ba = clamp(bMax * uBloomAlpha, 0.0, 0.55) * (1.0 - e.a * 0.85);
  vec3 bTint = b.rgb / max(bMax, 1e-4);

  vec3 rgb = e.rgb + b.rgb * (uBloomIntensity * 0.45) * (1.0 - e.a * 0.6) + bTint * ba * uBloomIntensity * 0.20;
  float a = e.a + ba * uBloomIntensity * 0.55;

  a = clamp(a, 0.0, 1.0);
  rgb = clamp(rgb, vec3(0.0), vec3(a));
  // keep hot core white: if emission is near white and opaque, don't let bloom tint it
  rgb = mix(rgb, e.rgb, smoothstep(0.85, 0.98, e.a));

  // Final smooth radial/elliptical fade: guaranteed exact 0.0 at >= 0.08 UV inside all 4 canvas edges!
  float radFade = radialBoundaryMask(vUv, 0.76, 0.08);
  o = vec4(rgb, a) * radFade;
}
`;

export class ReconFluidEngine {
  private canvas: HTMLCanvasElement;
  private frontCanvas: HTMLCanvasElement | null;
  private frontCtx: CanvasRenderingContext2D | null = null;
  private sphereOverlayMode: SphereOverlayMode;
  private enableFrontCanvas: boolean;
  private gl: WebGL2RenderingContext | null = null;
  private fallbackCtx: CanvasRenderingContext2D | null = null;

  private params: FluidSimParams;
  private centerX: number;
  private centerY: number;
  private radius: number;
  private palette: FlamePalette;
  private mood: FlameMood;
  private voiceLevel = 0;
  private intensity: number;
  private maxDpr: number;
  private preserveDrawingBuffer: boolean;

  private targetVelX = 0;
  private targetVelY = 0;
  private velX = 0;
  private velY = 0;

  private simTime = 0;
  private frameCount = 0;
  private running = false;
  private destroyed = false;
  private rafId = 0;
  private lastRafMs = 0;
  private accumulator = 0;

  private backend: FluidDiagnostics["backend"] = "fallback";
  private linearFilter = false;
  private texInternalFormat = 0;
  private texType = 0;

  private vao: WebGLVertexArrayObject | null = null;
  private programs: Record<string, ProgramInfo> = {};
  private velocityFbo: DoubleFBO | null = null;
  private pressureFbo: DoubleFBO | null = null;
  private scalarsFbo: DoubleFBO | null = null;
  private divergenceFbo: FBO | null = null;
  private curlFbo: FBO | null = null;
  private tmpAFbo: FBO | null = null;
  private tmpBFbo: FBO | null = null;
  private emitFbo: FBO | null = null;
  private bloomDownFbos: FBO[] = [];
  private bloomUpFbos: FBO[] = [];
  private displayW = 0;
  private displayH = 0;

  private onContextLostBound: (e: Event) => void;
  private onContextRestoredBound: () => void;
  private onVisibilityChangeBound: () => void;

  constructor(opts: ReconFluidOptions) {
    this.canvas = opts.canvas;
    this.frontCanvas = opts.frontCanvas ?? null;
    this.sphereOverlayMode = opts.sphereOverlayMode ?? "off";
    this.enableFrontCanvas = opts.enableFrontCanvas ?? false;
    if (this.frontCanvas) {
      this.frontCtx = this.frontCanvas.getContext("2d");
    }

    this.params = {
      ...DEFAULT_FLUID_PARAMS,
      ...(opts.params ?? {}),
    };
    if (opts.simResolution) {
      this.params.simResolution = opts.simResolution;
    }
    if (opts.warmupSteps !== undefined) {
      this.params.warmupSteps = opts.warmupSteps;
    }

    this.centerX = opts.centerX ?? 0.5;
    this.centerY = opts.centerY ?? 0.5;
    this.radius = opts.radius ?? 0.15;
    this.palette = opts.palette ?? "recon";
    this.mood = opts.mood ?? "idle";
    this.intensity = opts.intensity ?? 1.0;
    this.maxDpr = opts.maxDpr ?? 2;
    this.preserveDrawingBuffer = opts.preserveDrawingBuffer ?? false;

    this.onContextLostBound = (e: Event) => {
      e.preventDefault();
      this.stop();
    };
    this.onContextRestoredBound = () => {
      if (!this.destroyed) {
        this.initGL();
        this.warmup(Math.min(60, this.params.warmupSteps));
        this.start();
      }
    };
    this.onVisibilityChangeBound = () => {
      if (typeof document === "undefined") return;
      if (document.hidden) {
        this.lastRafMs = 0;
      }
    };

    this.canvas.addEventListener("webglcontextlost", this.onContextLostBound, false);
    this.canvas.addEventListener("webglcontextrestored", this.onContextRestoredBound, false);
    if (typeof document !== "undefined") {
      document.addEventListener("visibilitychange", this.onVisibilityChangeBound, false);
    }

    this.resize();
    this.initGL();

    if (this.params.warmupSteps > 0) {
      this.warmup(this.params.warmupSteps);
    }
    this.render();

    if (opts.autoStart !== false) {
      this.start();
    }
  }

  private simCenterY(): number {
    return 1.0 - this.centerY;
  }

  public setGeometry(centerX: number, centerY: number, radius: number): void {
    this.centerX = centerX;
    this.centerY = centerY;
    this.radius = radius;
  }

  public setSphereOverlayMode(mode: SphereOverlayMode): void {
    this.sphereOverlayMode = mode;
    this.renderSphereOverlay();
  }

  public setVelocity(vxPx: number, vyPx: number, opts?: { immediate?: boolean }): void {
    const cssW = Math.max(this.canvas.clientWidth || 320, 64);
    const cssH = Math.max(this.canvas.clientHeight || 320, 64);
    // Smoothly soft-clamp extreme drag speeds (e.g. 2000 px/s -> ~2.4 UV/s)
    const rawX = vxPx / cssW;
    const rawY = -vyPx / cssH;
    const rawSp = Math.hypot(rawX, rawY);
    const maxSp = 2.6;
    const scale = rawSp > 1e-4 ? (Math.tanh(rawSp / maxSp) * maxSp) / rawSp : 1.0;
    const uvX = rawX * scale;
    const uvY = rawY * scale;
    this.targetVelX = uvX;
    this.targetVelY = uvY;
    if (opts?.immediate) {
      this.velX = uvX;
      this.velY = uvY;
    }
  }

  public setMood(mood: FlameMood): void {
    this.mood = mood;
  }

  public setVoiceLevel(level: number): void {
    this.voiceLevel = Math.max(0, Math.min(1, level));
  }

  public setPalette(palette: FlamePalette): void {
    this.palette = palette;
  }

  public setIntensity(intensity: number): void {
    this.intensity = Math.max(0, Math.min(1.5, intensity));
  }

  public setParams(partial: Partial<FluidSimParams>): void {
    Object.assign(this.params, partial);
  }

  public getDiagnostics(): FluidDiagnostics {
    return {
      backend: this.backend,
      simResolution: this.params.simResolution,
      linearFilter: this.linearFilter,
      frameCount: this.frameCount,
    };
  }

  public resize(cssWidth?: number, cssHeight?: number): void {
    const dpr = Math.min(
      typeof window !== "undefined" ? window.devicePixelRatio || 1 : 1,
      this.maxDpr
    );
    const w = Math.max(1, Math.round((cssWidth ?? (this.canvas.clientWidth || 320)) * dpr));
    const h = Math.max(1, Math.round((cssHeight ?? (this.canvas.clientHeight || 320)) * dpr));
    if (this.canvas.width !== w || this.canvas.height !== h) {
      this.canvas.width = w;
      this.canvas.height = h;
    }
    if (this.frontCanvas && (this.frontCanvas.width !== w || this.frontCanvas.height !== h)) {
      this.frontCanvas.width = w;
      this.frontCanvas.height = h;
    }
    if (this.gl && (this.displayW !== w || this.displayH !== h)) {
      this.allocateDisplayBuffers(w, h);
    }
  }

  private initGL(): void {
    const gl = this.canvas.getContext("webgl2", {
      alpha: true,
      premultipliedAlpha: true,
      antialias: false,
      depth: false,
      stencil: false,
      preserveDrawingBuffer: this.preserveDrawingBuffer,
      powerPreference: "high-performance",
    });

    if (!gl) {
      this.setupFallback();
      return;
    }

    this.gl = gl;
    gl.getExtension("EXT_color_buffer_float");
    gl.getExtension("EXT_color_buffer_half_float");
    gl.getExtension("OES_texture_half_float_linear");
    gl.getExtension("OES_texture_float_linear");

    const halfOk = this.probeRenderable(gl, gl.RGBA16F, gl.RGBA, gl.HALF_FLOAT);
    const floatOk = !halfOk && this.probeRenderable(gl, gl.RGBA32F, gl.RGBA, gl.FLOAT);

    if (!halfOk && !floatOk) {
      this.gl = null;
      this.setupFallback();
      return;
    }

    this.texInternalFormat = halfOk ? gl.RGBA16F : gl.RGBA32F;
    this.texType = halfOk ? gl.HALF_FLOAT : gl.FLOAT;
    this.linearFilter = this.probeLinearFiltering(gl, this.texInternalFormat, this.texType);
    this.backend = halfOk
      ? this.linearFilter
        ? "webgl2-half"
        : "webgl2-nearest"
      : "webgl2-float";

    this.vao = gl.createVertexArray();
    gl.bindVertexArray(this.vao);

    const header = makeFragHeader(!this.linearFilter);
    try {
      this.programs = {
        emitVel: this.createProgram(gl, VERT_SRC, header + FRAG_EMIT_VEL),
        emitScalars: this.createProgram(gl, VERT_SRC, header + FRAG_EMIT_SCALARS),
        curl: this.createProgram(gl, VERT_SRC, header + FRAG_CURL),
        vorticity: this.createProgram(gl, VERT_SRC, header + FRAG_VORTICITY),
        divergence: this.createProgram(gl, VERT_SRC, header + FRAG_DIVERGENCE),
        pressureDecay: this.createProgram(gl, VERT_SRC, header + FRAG_PRESSURE_DECAY),
        jacobi: this.createProgram(gl, VERT_SRC, header + FRAG_JACOBI),
        gradient: this.createProgram(gl, VERT_SRC, header + FRAG_GRADIENT),
        advectVel: this.createProgram(gl, VERT_SRC, header + FRAG_ADVECT_VEL),
        advectScalar: this.createProgram(gl, VERT_SRC, header + FRAG_ADVECT_SCALAR_STEP),
        macCormack: this.createProgram(gl, VERT_SRC, header + FRAG_MACCORMACK_CORRECT),
        combustion: this.createProgram(gl, VERT_SRC, header + FRAG_COMBUSTION),
        display: this.createProgram(gl, VERT_SRC, header + FRAG_DISPLAY),
        kawaseDown: this.createProgram(gl, VERT_SRC, header + FRAG_KAWASE_DOWN),
        kawaseUp: this.createProgram(gl, VERT_SRC, header + FRAG_KAWASE_UP),
        composite: this.createProgram(gl, VERT_SRC, header + FRAG_COMPOSITE),
      };
    } catch (err) {
      console.error("[ReconFluidEngine] shader compile failed, falling back:", err);
      this.gl = null;
      this.setupFallback();
      return;
    }

    const N = this.params.simResolution;
    this.velocityFbo = this.createDoubleFBO(N, N);
    this.pressureFbo = this.createDoubleFBO(N, N);
    this.scalarsFbo = this.createDoubleFBO(N, N);
    this.divergenceFbo = this.createFBO(N, N);
    this.curlFbo = this.createFBO(N, N);
    this.tmpAFbo = this.createFBO(N, N);
    this.tmpBFbo = this.createFBO(N, N);

    this.allocateDisplayBuffers(this.canvas.width, this.canvas.height);

    gl.disable(gl.BLEND);
    gl.disable(gl.DEPTH_TEST);
    gl.disable(gl.STENCIL_TEST);
    gl.clearColor(0, 0, 0, 0);
  }

  private setupFallback(): void {
    this.backend = "fallback";
    this.fallbackCtx = this.canvas.getContext("2d");
  }

  private probeRenderable(
    gl: WebGL2RenderingContext,
    internalFormat: number,
    format: number,
    type: number
  ): boolean {
    const tex = gl.createTexture();
    const fbo = gl.createFramebuffer();
    if (!tex || !fbo) return false;
    gl.bindTexture(gl.TEXTURE_2D, tex);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    gl.texImage2D(gl.TEXTURE_2D, 0, internalFormat, 4, 4, 0, format, type, null);
    gl.bindFramebuffer(gl.FRAMEBUFFER, fbo);
    gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, tex, 0);
    const status = gl.checkFramebufferStatus(gl.FRAMEBUFFER);
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    gl.deleteFramebuffer(fbo);
    gl.deleteTexture(tex);
    return status === gl.FRAMEBUFFER_COMPLETE;
  }

  private probeLinearFiltering(
    gl: WebGL2RenderingContext,
    internalFormat: number,
    type: number
  ): boolean {
    if (type === gl.HALF_FLOAT && !gl.getExtension("OES_texture_half_float_linear")) {
      return false;
    }
    if (type === gl.FLOAT && !gl.getExtension("OES_texture_float_linear")) {
      return false;
    }
    const tex = gl.createTexture();
    if (!tex) return false;
    gl.bindTexture(gl.TEXTURE_2D, tex);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    gl.texImage2D(gl.TEXTURE_2D, 0, internalFormat, 4, 4, 0, gl.RGBA, type, null);
    const err = gl.getError();
    gl.deleteTexture(tex);
    return err === gl.NO_ERROR;
  }

  private compileShader(gl: WebGL2RenderingContext, type: number, src: string): WebGLShader {
    const sh = gl.createShader(type)!;
    gl.shaderSource(sh, src);
    gl.compileShader(sh);
    if (!gl.getShaderParameter(sh, gl.COMPILE_STATUS)) {
      const log = gl.getShaderInfoLog(sh) || "unknown shader error";
      gl.deleteShader(sh);
      throw new Error(log);
    }
    return sh;
  }

  private createProgram(gl: WebGL2RenderingContext, vsSrc: string, fsSrc: string): ProgramInfo {
    const vs = this.compileShader(gl, gl.VERTEX_SHADER, vsSrc);
    const fs = this.compileShader(gl, gl.FRAGMENT_SHADER, fsSrc);
    const program = gl.createProgram()!;
    gl.attachShader(program, vs);
    gl.attachShader(program, fs);
    gl.linkProgram(program);
    gl.deleteShader(vs);
    gl.deleteShader(fs);
    if (!gl.getProgramParameter(program, gl.LINK_STATUS)) {
      const log = gl.getProgramInfoLog(program) || "unknown link error";
      gl.deleteProgram(program);
      throw new Error("Program link error: " + log);
    }
    const uniforms: Record<string, WebGLUniformLocation | null> = {};
    const count = gl.getProgramParameter(program, gl.ACTIVE_UNIFORMS);
    for (let i = 0; i < count; i++) {
      const info = gl.getActiveUniform(program, i);
      if (info) {
        uniforms[info.name] = gl.getUniformLocation(program, info.name);
      }
    }
    return { program, uniforms };
  }

  private createFBO(w: number, h: number): FBO {
    const gl = this.gl!;
    const tex = gl.createTexture()!;
    const filter = this.linearFilter ? gl.LINEAR : gl.NEAREST;
    gl.bindTexture(gl.TEXTURE_2D, tex);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, filter);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, filter);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    gl.texImage2D(gl.TEXTURE_2D, 0, this.texInternalFormat, w, h, 0, gl.RGBA, this.texType, null);

    const fbo = gl.createFramebuffer()!;
    gl.bindFramebuffer(gl.FRAMEBUFFER, fbo);
    gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, tex, 0);
    gl.viewport(0, 0, w, h);
    gl.clearColor(0, 0, 0, 0);
    gl.clear(gl.COLOR_BUFFER_BIT);
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    return { tex, fbo, width: w, height: h };
  }

  private createDoubleFBO(w: number, h: number): DoubleFBO {
    const obj: DoubleFBO = {
      read: this.createFBO(w, h),
      write: this.createFBO(w, h),
      swap() {
        const t = obj.read;
        obj.read = obj.write;
        obj.write = t;
      },
    };
    return obj;
  }

  private deleteFBO(f: FBO | null): void {
    if (!f || !this.gl) return;
    this.gl.deleteFramebuffer(f.fbo);
    this.gl.deleteTexture(f.tex);
  }

  private allocateDisplayBuffers(w: number, h: number): void {
    this.deleteFBO(this.emitFbo);
    for (const f of this.bloomDownFbos) this.deleteFBO(f);
    for (const f of this.bloomUpFbos) this.deleteFBO(f);
    this.bloomDownFbos = [];
    this.bloomUpFbos = [];

    this.displayW = w;
    this.displayH = h;
    this.emitFbo = this.createFBO(w, h);

    // 3-level Dual-Kawase bloom (tighter & crisper than 4-level so peach/coral eddies never turn muddy!)
    const levels = 3;
    let bw = w;
    let bh = h;
    for (let i = 0; i < levels; i++) {
      bw = Math.max(8, Math.floor(bw / 2));
      bh = Math.max(8, Math.floor(bh / 2));
      this.bloomDownFbos.push(this.createFBO(bw, bh));
    }
    for (let i = levels - 2; i >= 0; i--) {
      const ref = this.bloomDownFbos[i];
      this.bloomUpFbos.push(this.createFBO(ref.width, ref.height));
    }
    this.bloomUpFbos.push(this.createFBO(w, h));
  }

  private bindTex(unit: number, tex: WebGLTexture, loc: WebGLUniformLocation | null): void {
    const gl = this.gl!;
    gl.activeTexture(gl.TEXTURE0 + unit);
    gl.bindTexture(gl.TEXTURE_2D, tex);
    if (loc) gl.uniform1i(loc, unit);
  }

  private setCommonUniforms(pr: ProgramInfo): void {
    const gl = this.gl!;
    const N = this.params.simResolution;
    if (pr.uniforms.uCenter) gl.uniform2f(pr.uniforms.uCenter, this.centerX, this.simCenterY());
    if (pr.uniforms.uRs) gl.uniform1f(pr.uniforms.uRs, this.radius);
    if (pr.uniforms.uH) gl.uniform1f(pr.uniforms.uH, 1.0 / N);
  }

  private blit(target: FBO | null): void {
    const gl = this.gl!;
    if (target) {
      gl.bindFramebuffer(gl.FRAMEBUFFER, target.fbo);
      gl.viewport(0, 0, target.width, target.height);
    } else {
      gl.bindFramebuffer(gl.FRAMEBUFFER, null);
      gl.viewport(0, 0, gl.drawingBufferWidth, gl.drawingBufferHeight);
    }
    gl.drawArrays(gl.TRIANGLES, 0, 3);
  }

  private getMoodModifiers(): {
    intensityMul: number;
    buoyancyMul: number;
    turbMul: number;
    vortMul: number;
  } {
    const v = this.voiceLevel;
    switch (this.mood) {
      case "sleeping":
        return { intensityMul: 0.42, buoyancyMul: 0.65, turbMul: 0.5, vortMul: 0.65 };
      case "listening":
        return {
          intensityMul: 1.05 + v * 0.25,
          buoyancyMul: 1.05 + v * 0.2,
          turbMul: 1.0 + v * 0.2,
          vortMul: 1.08,
        };
      case "thinking":
        return { intensityMul: 1.08, buoyancyMul: 0.92, turbMul: 1.25, vortMul: 1.32 };
      case "talking":
        return {
          intensityMul: 1.12 + v * 0.32,
          buoyancyMul: 1.18 + v * 0.35,
          turbMul: 1.15 + v * 0.3,
          vortMul: 1.18,
        };
      case "happy":
        return { intensityMul: 1.15, buoyancyMul: 1.2, turbMul: 1.15, vortMul: 1.15 };
      case "error":
        return { intensityMul: 1.2, buoyancyMul: 1.15, turbMul: 1.45, vortMul: 1.4 };
      default:
        return {
          intensityMul: 1.0 + v * 0.25,
          buoyancyMul: 1.0 + v * 0.2,
          turbMul: 1.0 + v * 0.15,
          vortMul: 1.0,
        };
    }
  }

  public step(dt = 1 / 60): void {
    if (this.destroyed) return;
    const clampedDt = Math.min(Math.max(dt, 1 / 240), 1 / 30);
    this.simTime += clampedDt;
    this.frameCount++;

    const alpha = 1 - Math.exp(-12 * clampedDt);
    this.velX += (this.targetVelX - this.velX) * alpha;
    this.velY += (this.targetVelY - this.velY) * alpha;

    if (!this.gl || !this.velocityFbo || !this.scalarsFbo || !this.pressureFbo) {
      return;
    }

    const gl = this.gl;
    const p = this.params;
    const m = this.getMoodModifiers();
    const effInt = this.intensity * m.intensityMul;

    gl.bindVertexArray(this.vao);

    // 1. Emit velocity
    {
      const pr = this.programs.emitVel;
      gl.useProgram(pr.program);
      this.setCommonUniforms(pr);
      this.bindTex(0, this.velocityFbo.read.tex, pr.uniforms.uVelocity);
      gl.uniform2f(pr.uniforms.uBodyVel, this.velX, this.velY);
      gl.uniform1f(pr.uniforms.uTime, this.simTime);
      gl.uniform1f(pr.uniforms.uDt, clampedDt);
      gl.uniform1f(pr.uniforms.uJetSpeed, p.jetSpeed * m.buoyancyMul);
      gl.uniform1f(pr.uniforms.uGust, p.gust * m.turbMul);
      gl.uniform1f(pr.uniforms.uVortexSeed, p.vortexSeed * m.vortMul);
      gl.uniform1f(pr.uniforms.uDragCoupling, p.dragCoupling);
      gl.uniform1f(pr.uniforms.uIntensity, effInt);
      this.blit(this.velocityFbo.write);
      this.velocityFbo.swap();
    }

    // 2. Emit scalars (fuel, temp, smoke)
    {
      const pr = this.programs.emitScalars;
      gl.useProgram(pr.program);
      this.setCommonUniforms(pr);
      this.bindTex(0, this.scalarsFbo.read.tex, pr.uniforms.uScalars);
      gl.uniform2f(pr.uniforms.uBodyVel, this.velX, this.velY);
      gl.uniform1f(pr.uniforms.uTime, this.simTime);
      gl.uniform1f(pr.uniforms.uDt, clampedDt);
      gl.uniform1f(pr.uniforms.uFuelInj, p.fuelInj);
      gl.uniform1f(pr.uniforms.uTempInj, p.tempInj);
      gl.uniform1f(pr.uniforms.uSmokeInj, p.smokeInj);
      gl.uniform1f(pr.uniforms.uCoronaFuel, p.coronaFuel);
      gl.uniform1f(pr.uniforms.uCoronaTemp, p.coronaTemp);
      gl.uniform1f(pr.uniforms.uIntensity, effInt);
      this.blit(this.scalarsFbo.write);
      this.scalarsFbo.swap();
    }

    // 3. Curl
    {
      const pr = this.programs.curl;
      gl.useProgram(pr.program);
      this.setCommonUniforms(pr);
      this.bindTex(0, this.velocityFbo.read.tex, pr.uniforms.uVelocity);
      this.blit(this.curlFbo!);
    }

    // 4. Vorticity confinement + buoyancy + turbulence + radial velocity sponge
    {
      const pr = this.programs.vorticity;
      gl.useProgram(pr.program);
      this.setCommonUniforms(pr);
      this.bindTex(0, this.velocityFbo.read.tex, pr.uniforms.uVelocity);
      this.bindTex(1, this.curlFbo!.tex, pr.uniforms.uCurl);
      this.bindTex(2, this.scalarsFbo.read.tex, pr.uniforms.uScalars);
      gl.uniform2f(pr.uniforms.uBodyVel, this.velX, this.velY);
      gl.uniform1f(pr.uniforms.uTime, this.simTime);
      gl.uniform1f(pr.uniforms.uDt, clampedDt);
      gl.uniform1f(pr.uniforms.uVorticity, p.vorticity * m.vortMul);
      gl.uniform1f(pr.uniforms.uBuoyancy, p.buoyancy * m.buoyancyMul);
      gl.uniform1f(pr.uniforms.uSmokeWeight, p.smokeWeight);
      gl.uniform1f(pr.uniforms.uTurbulence, p.turbulence * m.turbMul);
      gl.uniform1f(pr.uniforms.uTurbScale, p.turbScale);
      gl.uniform1f(pr.uniforms.uVelDissipation, p.velDissipation);
      this.blit(this.velocityFbo.write);
      this.velocityFbo.swap();
    }

    // 5. Divergence
    {
      const pr = this.programs.divergence;
      gl.useProgram(pr.program);
      this.setCommonUniforms(pr);
      this.bindTex(0, this.velocityFbo.read.tex, pr.uniforms.uVelocity);
      this.blit(this.divergenceFbo!);
    }

    // 6. Pressure warm-start decay
    {
      const pr = this.programs.pressureDecay;
      gl.useProgram(pr.program);
      this.setCommonUniforms(pr);
      this.bindTex(0, this.pressureFbo.read.tex, pr.uniforms.uPressure);
      gl.uniform1f(pr.uniforms.uDecay, p.pressureDecay);
      this.blit(this.pressureFbo.write);
      this.pressureFbo.swap();
    }

    // 7. Jacobi pressure projection
    {
      const pr = this.programs.jacobi;
      gl.useProgram(pr.program);
      this.setCommonUniforms(pr);
      this.bindTex(1, this.divergenceFbo!.tex, pr.uniforms.uDivergence);
      for (let i = 0; i < p.pressureIters; i++) {
        this.bindTex(0, this.pressureFbo.read.tex, pr.uniforms.uPressure);
        this.blit(this.pressureFbo.write);
        this.pressureFbo.swap();
      }
    }

    // 8. Gradient subtraction + free-slip sphere projection
    {
      const pr = this.programs.gradient;
      gl.useProgram(pr.program);
      this.setCommonUniforms(pr);
      this.bindTex(0, this.pressureFbo.read.tex, pr.uniforms.uPressure);
      this.bindTex(1, this.velocityFbo.read.tex, pr.uniforms.uVelocity);
      this.blit(this.velocityFbo.write);
      this.velocityFbo.swap();
    }

    // 9. Advect velocity
    {
      const pr = this.programs.advectVel;
      gl.useProgram(pr.program);
      this.setCommonUniforms(pr);
      this.bindTex(0, this.velocityFbo.read.tex, pr.uniforms.uVelocity);
      gl.uniform1f(pr.uniforms.uDt, clampedDt);
      this.blit(this.velocityFbo.write);
      this.velocityFbo.swap();
    }

    // 10. MacCormack scalar advection
    {
      const prAdv = this.programs.advectScalar;
      gl.useProgram(prAdv.program);
      this.setCommonUniforms(prAdv);
      this.bindTex(0, this.velocityFbo.read.tex, prAdv.uniforms.uVelocity);
      this.bindTex(1, this.scalarsFbo.read.tex, prAdv.uniforms.uSource);
      gl.uniform1f(prAdv.uniforms.uDt, clampedDt);
      this.blit(this.tmpAFbo!);

      this.bindTex(1, this.tmpAFbo!.tex, prAdv.uniforms.uSource);
      gl.uniform1f(prAdv.uniforms.uDt, -clampedDt);
      this.blit(this.tmpBFbo!);

      const prMC = this.programs.macCormack;
      gl.useProgram(prMC.program);
      this.setCommonUniforms(prMC);
      this.bindTex(0, this.velocityFbo.read.tex, prMC.uniforms.uVelocity);
      this.bindTex(1, this.scalarsFbo.read.tex, prMC.uniforms.uOrig);
      this.bindTex(2, this.tmpAFbo!.tex, prMC.uniforms.uFwd);
      this.bindTex(3, this.tmpBFbo!.tex, prMC.uniforms.uBack);
      gl.uniform1f(prMC.uniforms.uDt, clampedDt);
      gl.uniform1f(prMC.uniforms.uMacCormack, p.macCormack);
      this.blit(this.scalarsFbo.write);
      this.scalarsFbo.swap();
    }

    // 11. Combustion + cooling + radial boundary sponge
    {
      const pr = this.programs.combustion;
      gl.useProgram(pr.program);
      this.setCommonUniforms(pr);
      this.bindTex(0, this.scalarsFbo.read.tex, pr.uniforms.uScalars);
      gl.uniform1f(pr.uniforms.uDt, clampedDt);
      gl.uniform1f(pr.uniforms.uBurnRate, p.burnRate);
      gl.uniform1f(pr.uniforms.uIgnition, p.ignition);
      gl.uniform1f(pr.uniforms.uHeatRelease, p.heatRelease);
      gl.uniform1f(pr.uniforms.uSootYield, p.sootYield);
      gl.uniform1f(pr.uniforms.uCooling, p.cooling);
      gl.uniform1f(pr.uniforms.uFuelDecay, p.fuelDecay);
      gl.uniform1f(pr.uniforms.uSmokeDecay, p.smokeDecay);
      this.blit(this.scalarsFbo.write);
      this.scalarsFbo.swap();
    }
  }

  public warmup(steps: number): void {
    for (let i = 0; i < steps; i++) {
      this.step(1 / 60);
    }
  }

  public render(): void {
    if (this.destroyed) return;
    if (!this.gl || !this.scalarsFbo || !this.emitFbo) {
      this.renderFallback();
      this.renderSphereOverlay();
      return;
    }

    const gl = this.gl;
    const p = this.params;
    const m = this.getMoodModifiers();
    const effInt = this.intensity * m.intensityMul;

    gl.bindVertexArray(this.vao);

    // 12. Volumetric emission pass
    {
      const pr = this.programs.display;
      gl.useProgram(pr.program);
      this.setCommonUniforms(pr);
      this.bindTex(0, this.scalarsFbo.read.tex, pr.uniforms.uScalars);
      gl.uniform1f(pr.uniforms.uTime, this.simTime);
      gl.uniform1i(pr.uniforms.uPalette, PALETTE_INDEX[this.palette]);
      gl.uniform1f(pr.uniforms.uEmissionExposure, p.emissionExposure);
      gl.uniform1f(pr.uniforms.uDetail, p.detail);
      gl.uniform1f(pr.uniforms.uOpacityK, p.opacityK);
      gl.uniform1f(pr.uniforms.uAlphaGain, p.alphaGain);
      gl.uniform1f(pr.uniforms.uSmokeAlphaMax, p.smokeAlphaMax);
      gl.uniform1f(pr.uniforms.uCoronaAlpha, p.coronaAlpha);
      gl.uniform1f(pr.uniforms.uHaze, p.haze);
      gl.uniform1f(pr.uniforms.uIntensity, effInt);
      this.blit(this.emitFbo);
    }

    // 13. Dual-Kawase bloom (3 down, 3 up)
    {
      const prDown = this.programs.kawaseDown;
      gl.useProgram(prDown.program);
      let src = this.emitFbo;
      for (let i = 0; i < this.bloomDownFbos.length; i++) {
        const dst = this.bloomDownFbos[i];
        this.bindTex(0, src.tex, prDown.uniforms.uSource);
        gl.uniform2f(prDown.uniforms.uHalfPixel, 0.5 / src.width, 0.5 / src.height);
        this.blit(dst);
        src = dst;
      }

      const prUp = this.programs.kawaseUp;
      gl.useProgram(prUp.program);
      for (let i = 0; i < this.bloomUpFbos.length; i++) {
        const dst = this.bloomUpFbos[i];
        this.bindTex(0, src.tex, prUp.uniforms.uSource);
        gl.uniform2f(prUp.uniforms.uHalfPixel, 0.5 / src.width, 0.5 / src.height);
        this.blit(dst);
        src = dst;
      }
    }

    // 14. Composite premultiplied to canvas with smooth radial fade
    {
      gl.bindFramebuffer(gl.FRAMEBUFFER, null);
      gl.viewport(0, 0, gl.drawingBufferWidth, gl.drawingBufferHeight);
      gl.clearColor(0, 0, 0, 0);
      gl.clear(gl.COLOR_BUFFER_BIT);

      const pr = this.programs.composite;
      gl.useProgram(pr.program);
      this.setCommonUniforms(pr);
      this.bindTex(0, this.emitFbo.tex, pr.uniforms.uEmit);
      this.bindTex(1, this.bloomUpFbos[this.bloomUpFbos.length - 1].tex, pr.uniforms.uBloom);
      gl.uniform1f(pr.uniforms.uBloomIntensity, p.bloomIntensity);
      gl.uniform1f(pr.uniforms.uBloomAlpha, p.bloomAlpha);
      gl.drawArrays(gl.TRIANGLES, 0, 3);
    }

    this.renderSphereOverlay();
  }

  /**
   * Renders the 3D midnight-navy sphere shading, tight electric sky-blue Fresnel rim,
   * and dynamic warm coral/pink bounce light onto frontCanvas (strictly clipped to r = R).
   * - "full": complete 3D navy volume + Fresnel rim + warm bounce (place frontCanvas UNDER white eyes!).
   * - "rim-only": edge-only transparent-center Fresnel rim + warm shoulder bounce (eye-safe even above eyes).
   * - "off": clears frontCanvas.
   * v4: disabled by default (enableFrontCanvas defaults to false, sphereOverlayMode defaults to "off"),
   * so 100% of the fire and cobalt halo render on the back canvas behind the untouched OG sphere.
   */
  public renderSphereOverlay(): void {
    const ctx = this.frontCtx;
    const fc = this.frontCanvas;
    if (!ctx || !fc) return;

    const w = fc.width;
    const h = fc.height;
    ctx.clearRect(0, 0, w, h);
    // v4: never paint over the OG matte-black Grok Bot unless explicitly opted in.
    if (!this.enableFrontCanvas || this.sphereOverlayMode === "off" || this.intensity <= 0.01) return;

    const cx = this.centerX * w;
    const cy = this.centerY * h;
    const r = this.radius * w;

    // Fire / trailing direction in screen space (y down)
    const sp = Math.hypot(this.velX, this.velY);
    let dx = 0;
    let dy = -1;
    if (sp > 0.02) {
      const bx = -this.velX / sp;
      const by = this.velY / sp;
      const k = Math.min(1, Math.max(0, (sp - 0.04) / 0.54));
      dx = bx * k;
      dy = -1 * (1 - k) + by * k;
      const len = Math.hypot(dx, dy) || 1;
      dx /= len;
      dy /= len;
    }

    ctx.save();
    ctx.beginPath();
    ctx.arc(cx, cy, r * 1.005, 0, Math.PI * 2);
    ctx.clip();

    // 1. Deep midnight-navy 3D sphere volume (in "full" mode)
    if (this.sphereOverlayMode === "full") {
      // Offset dark core slightly away from the fire direction for rich 3D curvature
      const coreX = cx - dx * r * 0.14;
      const coreY = cy - dy * r * 0.10;
      const gBody = ctx.createRadialGradient(coreX, coreY, r * 0.06, cx, cy, r * 1.02);
      if (this.palette === "solar") {
        gBody.addColorStop(0.0, "rgba(14, 10, 12, 0.94)");
        gBody.addColorStop(0.58, "rgba(28, 16, 16, 0.92)");
        gBody.addColorStop(0.86, "rgba(56, 28, 22, 0.88)");
        gBody.addColorStop(1.0, "rgba(92, 46, 28, 0.92)");
      } else if (this.palette === "plasma") {
        gBody.addColorStop(0.0, "rgba(5, 8, 24, 0.96)");
        gBody.addColorStop(0.56, "rgba(10, 18, 52, 0.94)");
        gBody.addColorStop(0.85, "rgba(22, 38, 96, 0.90)");
        gBody.addColorStop(1.0, "rgba(38, 72, 148, 0.94)");
      } else {
        // Shiv's signature deep midnight-navy (#030716 -> #07153d -> #0f296b)
        gBody.addColorStop(0.0, "rgba(3, 7, 22, 0.98)");
        gBody.addColorStop(0.56, "rgba(6, 16, 46, 0.97)");
        gBody.addColorStop(0.84, "rgba(11, 30, 78, 0.96)");
        gBody.addColorStop(0.96, "rgba(20, 50, 118, 0.95)");
        gBody.addColorStop(1.0, "rgba(42, 86, 168, 0.94)");
      }
      ctx.fillStyle = gBody;
      ctx.fillRect(cx - r * 1.05, cy - r * 1.05, r * 2.1, r * 2.1);
    }

    // 2. Tight luminous electric sky-blue Fresnel rim hugging the silhouette
    const rimRgb =
      this.palette === "solar"
        ? "255, 175, 92"
        : this.palette === "plasma"
          ? "96, 224, 255"
          : "118, 178, 255";
    const rimBrightRgb =
      this.palette === "solar"
        ? "255, 218, 150"
        : this.palette === "plasma"
          ? "180, 242, 255"
          : "168, 214, 255";

    const gBlue = ctx.createRadialGradient(cx, cy, r * 0.72, cx, cy, r * 1.01);
    gBlue.addColorStop(0.0, `rgba(${rimRgb}, 0)`);
    gBlue.addColorStop(0.64, `rgba(${rimRgb}, ${(0.06 * this.intensity).toFixed(3)})`);
    gBlue.addColorStop(0.90, `rgba(${rimRgb}, ${(0.22 * this.intensity).toFixed(3)})`);
    gBlue.addColorStop(1.0, `rgba(${rimBrightRgb}, ${(0.42 * this.intensity).toFixed(3)})`);
    ctx.fillStyle = gBlue;
    ctx.fillRect(cx - r * 1.05, cy - r * 1.05, r * 2.1, r * 2.1);

    // 3. Dynamic warm peach/coral/rose bounce light on the trailing shoulder facing the fire
    const warmInnerRgb =
      this.palette === "solar"
        ? "255, 214, 130"
        : this.palette === "plasma"
          ? "244, 138, 255"
          : "255, 156, 138";
    const warmMidRgb =
      this.palette === "solar"
        ? "255, 152, 72"
        : this.palette === "plasma"
          ? "198, 92, 246"
          : "232, 108, 138";

    const gWarm = ctx.createRadialGradient(
      cx + dx * r * 0.92,
      cy + dy * r * 0.92,
      r * 0.04,
      cx + dx * r * 0.62,
      cy + dy * r * 0.62,
      r * 0.88
    );
    gWarm.addColorStop(0.0, `rgba(${warmInnerRgb}, ${(0.62 * this.intensity).toFixed(3)})`);
    gWarm.addColorStop(0.42, `rgba(${warmMidRgb}, ${(0.28 * this.intensity).toFixed(3)})`);
    gWarm.addColorStop(0.78, `rgba(${warmMidRgb}, ${(0.06 * this.intensity).toFixed(3)})`);
    gWarm.addColorStop(1.0, `rgba(${warmMidRgb}, 0)`);
    ctx.fillStyle = gWarm;
    ctx.fillRect(cx - r * 1.05, cy - r * 1.05, r * 2.1, r * 2.1);

    ctx.restore();
  }

  private renderFallback(): void {
    const ctx = this.fallbackCtx;
    if (!ctx) return;
    const w = this.canvas.width;
    const h = this.canvas.height;
    ctx.clearRect(0, 0, w, h);
    if (this.intensity <= 0.01) return;

    const cx = this.centerX * w;
    const cy = this.centerY * h;
    const r = this.radius * w;

    const grad = ctx.createRadialGradient(cx, cy - r * 0.35, r * 0.5, cx, cy - r * 0.5, r * 2.1);
    grad.addColorStop(0, "rgba(255, 212, 199, 0.7)");
    grad.addColorStop(0.35, "rgba(244, 124, 136, 0.45)");
    grad.addColorStop(0.68, "rgba(128, 163, 224, 0.20)");
    grad.addColorStop(1, "rgba(128, 163, 224, 0)");
    ctx.fillStyle = grad;
    ctx.fillRect(0, 0, w, h);
  }

  public start(): void {
    if (this.running || this.destroyed) return;
    this.running = true;
    this.lastRafMs = 0;
    const tick = (now: number) => {
      if (!this.running || this.destroyed) return;
      if (this.lastRafMs === 0) {
        this.lastRafMs = now;
      }
      const dt = Math.min((now - this.lastRafMs) / 1000, 0.05);
      this.lastRafMs = now;

      this.accumulator += dt;
      const fixedDt = 1 / 60;
      let steps = 0;
      while (this.accumulator >= fixedDt && steps < 3) {
        this.step(fixedDt);
        this.accumulator -= fixedDt;
        steps++;
      }
      this.render();
      this.rafId = requestAnimationFrame(tick);
    };
    this.rafId = requestAnimationFrame(tick);
  }

  public stop(): void {
    this.running = false;
    if (this.rafId) {
      cancelAnimationFrame(this.rafId);
      this.rafId = 0;
    }
  }

  public destroy(): void {
    if (this.destroyed) return;
    this.stop();
    this.destroyed = true;

    this.canvas.removeEventListener("webglcontextlost", this.onContextLostBound, false);
    this.canvas.removeEventListener("webglcontextrestored", this.onContextRestoredBound, false);
    if (typeof document !== "undefined") {
      document.removeEventListener("visibilitychange", this.onVisibilityChangeBound, false);
    }

    if (this.gl) {
      const gl = this.gl;
      if (this.velocityFbo) {
        this.deleteFBO(this.velocityFbo.read);
        this.deleteFBO(this.velocityFbo.write);
      }
      if (this.pressureFbo) {
        this.deleteFBO(this.pressureFbo.read);
        this.deleteFBO(this.pressureFbo.write);
      }
      if (this.scalarsFbo) {
        this.deleteFBO(this.scalarsFbo.read);
        this.deleteFBO(this.scalarsFbo.write);
      }
      this.deleteFBO(this.divergenceFbo);
      this.deleteFBO(this.curlFbo);
      this.deleteFBO(this.tmpAFbo);
      this.deleteFBO(this.tmpBFbo);
      this.deleteFBO(this.emitFbo);
      for (const f of this.bloomDownFbos) this.deleteFBO(f);
      for (const f of this.bloomUpFbos) this.deleteFBO(f);
      for (const k of Object.keys(this.programs)) {
        gl.deleteProgram(this.programs[k].program);
      }
      if (this.vao) gl.deleteVertexArray(this.vao);
      this.gl = null;
    }
  }
}
