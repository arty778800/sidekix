// Studio-grade WebGL 3D renderer for the 8 Grok Bot 3D Studio mods.
// Transparent WebGL canvas (alpha: true, premultipliedAlpha: false), zero external deps,
// safe on macOS WKWebView and Windows WebView2.
// Supports any custom base color (u_baseColor + u_isLight) and is driven in live mode
// by @bible-strong/avatar-core (GrokBot3DFigure).

export const GROKBOT_MODS = [
  "default",
  "neon",
  "glass",
  "hologram",
  "disco",
  "toon",
  "particles",
  "planet",
  "ghost",
] as const;

export type GrokBotMod = (typeof GROKBOT_MODS)[number];
export type GrokBot3DMod = Exclude<GrokBotMod, "default">;

export const DEFAULT_GROKBOT_MOD: GrokBotMod = "default";
export const DEFAULT_GROKBOT_COLOR = "#141519";

export const GROKBOT_COLOR_PRESETS: readonly { name: string; hex: string }[] = [
  { name: "Black", hex: "#141519" },
  { name: "White", hex: "#F5F7FA" },
  { name: "Electric Blue", hex: "#2563EB" },
  { name: "Coral", hex: "#F97316" },
  { name: "Purple", hex: "#7C3AED" },
  { name: "Emerald", hex: "#10B981" },
  { name: "Crimson", hex: "#E11D48" },
  { name: "Gold", hex: "#EAB308" },
  { name: "Cyan", hex: "#06B6D4" },
  { name: "Rose", hex: "#EC4899" },
];

export const HIDDEN_GROKBOT_IDS = new Set([
  "grok-white",
  "grok-green",
  "grok-orange",
  "grok-pink",
  "grok-blue",
  "grok-purple",
]);

export function normalizeGrokBotColor(value: unknown): string {
  if (typeof value !== "string") return DEFAULT_GROKBOT_COLOR;
  const v = value.trim();
  if (/^#[0-9a-fA-F]{6}$/.test(v)) return v.toUpperCase();
  return DEFAULT_GROKBOT_COLOR;
}

export function parseHexRgb(hex: string): [number, number, number] {
  const clean = normalizeGrokBotColor(hex);
  const r = parseInt(clean.slice(1, 3), 16) / 255;
  const g = parseInt(clean.slice(3, 5), 16) / 255;
  const b = parseInt(clean.slice(5, 7), 16) / 255;
  return [r, g, b];
}

export function colorLuminance(hex: string): number {
  const [r, g, b] = parseHexRgb(hex);
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

export function isLightColor(hex: string): boolean {
  return colorLuminance(hex) > 0.58;
}

export const GROKBOT_MOD_META: Record<GrokBotMod, { label: string; hint: string }> = {
  default: { label: "Default", hint: "Classic Grok Bot" },
  neon: { label: "Neon", hint: "Glossy studio dome + razor neon rim" },
  glass: { label: "Glass", hint: "Blown crystal orb with dispersion" },
  hologram: { label: "Hologram", hint: "Volumetric cinema projection" },
  disco: { label: "Disco", hint: "Faceted mirror ball + star glints" },
  toon: { label: "Toon", hint: "Cel-shaded vinyl toy + ink outline" },
  particles: { label: "Particles", hint: "120-star 3D cosmic swirl" },
  planet: { label: "Planet", hint: "Gas giant, Saturn ring & moon" },
  ghost: { label: "Ghost", hint: "Solid sculpted pleated cloth" },
};

const MOD_INDEX: Record<GrokBot3DMod, number> = {
  neon: 1,
  glass: 2,
  hologram: 3,
  disco: 4,
  toon: 5,
  particles: 6,
  planet: 7,
  ghost: 8,
};

export function isGrokBotMod(value: unknown): value is GrokBotMod {
  return typeof value === "string" && (GROKBOT_MODS as readonly string[]).includes(value);
}

export function isModdableGrokBot(id: string): boolean {
  return id === "grok-bot" || HIDDEN_GROKBOT_IDS.has(id);
}

const VERT_SRC = [
  "attribute vec2 a_pos;",
  "varying vec2 v_uv;",
  "void main() {",
  "  v_uv = a_pos * 0.5 + 0.5;",
  "  gl_Position = vec4(a_pos, 0.0, 1.0);",
  "}",
].join("\n");

const FRAG_SRC = [
  "precision highp float;",
  "varying vec2 v_uv;",
  "uniform float u_time;",
  "uniform int u_mod;",
  "uniform vec3 u_baseColor;",
  "uniform float u_isLight;",
  "uniform vec2 u_offset;",
  "uniform vec2 u_scale;",
  "uniform vec3 u_rot;",
  "uniform float u_voice;",
  "uniform float u_error;",
  "uniform float u_drawEyes;",
  "const float PI = 3.14159265359;",
  "const float TAU = 6.28318530718;",
  "mat2 rot2(float a) { float c = cos(a); float s = sin(a); return mat2(c, -s, s, c); }",
  "float hash12(vec2 p) {",
  "  vec3 p3 = fract(vec3(p.xyx) * 0.1031);",
  "  p3 += dot(p3, p3.yzx + 33.33);",
  "  return fract((p3.x + p3.y) * p3.z);",
  "}",
  "float sdCapsule2D(vec2 p, vec2 a, vec2 b, float r) {",
  "  vec2 pa = p - a; vec2 ba = b - a;",
  "  float h = clamp(dot(pa, ba) / max(dot(ba, ba), 1e-5), 0.0, 1.0);",
  "  return length(pa - ba * h) - r;",
  "}",
  "float evalPreviewEyes(vec2 sp) {",
  "  if (u_drawEyes < 0.5 || length(sp) > 0.96) return 0.0;",
  "  float dL = sdCapsule2D(sp - vec2(-0.3105, 0.0583), vec2(0.0, -0.1560), vec2(0.0, 0.1560), 0.1252);",
  "  float dR = sdCapsule2D(sp - vec2(0.3105, 0.0583), vec2(0.0, -0.1560), vec2(0.0, 0.1560), 0.1252);",
  "  return 1.0 - smoothstep(-0.008, 0.014, min(dL, dR));",
  "}",
  "vec3 contrastEyeCol() {",
  "  return mix(vec3(0.98, 0.99, 1.0), vec3(0.06, 0.065, 0.085), u_isLight);",
  "}",
  "vec4 over(vec4 src, vec4 dst) {",
  "  float a = src.a + dst.a * (1.0 - src.a);",
  "  if (a < 1e-5) return vec4(0.0);",
  "  vec3 c = (src.rgb * src.a + dst.rgb * dst.a * (1.0 - src.a)) / a;",
  "  return vec4(c, a);",
  "}",
  "// 1. NEON: Ultra-glossy studio clearcoat orb tinted by u_baseColor + razor-tight dual-tone neon rim",
  "vec4 renderNeon(vec2 p, float R) {",
  "  float r = length(p);",
  "  float aa = 0.009;",
  "  float mask = 1.0 - smoothstep(R - aa, R + aa, r);",
  "  float angle = atan(p.y, p.x);",
  "  float gradT = 0.5 + 0.5 * sin(angle - u_time * 0.72 + 0.9);",
  "  vec3 magenta = vec3(1.0, 0.10, 0.76);",
  "  vec3 cyan = vec3(0.0, 0.96, 1.0);",
  "  vec3 rimHue = mix(cyan, magenta, gradT);",
  "  float edgeDist = abs(r - R);",
  "  float tightTube = exp(-pow(edgeDist / 0.013, 2.0)) * 0.98;",
  "  float microGlow = exp(-pow(edgeDist / 0.028, 2.0)) * 0.28 * smoothstep(R + 0.048, R, r);",
  "  vec4 outCol = vec4(rimHue * 1.18, clamp(tightTube + microGlow, 0.0, 0.96));",
  "  if (mask > 0.001) {",
  "    vec2 sp = p / max(R, 1e-4);",
  "    float z = sqrt(max(0.0, 1.0 - dot(sp, sp)));",
  "    vec3 N = normalize(vec3(sp, z));",
  "    vec3 V = vec3(0.0, 0.0, 1.0);",
  "    float fresnel = pow(1.0 - N.z, 3.4);",
  "    float sharpRim = pow(1.0 - N.z, 8.0);",
  "    vec3 L1 = normalize(vec3(-0.46, 0.70, 0.76));",
  "    vec3 L2 = normalize(vec3(0.60, -0.45, 0.65));",
  "    float diff = max(dot(N, L1), 0.0);",
  "    float spec1 = pow(max(dot(reflect(-L1, N), V), 0.0), 80.0);",
  "    float spec2 = pow(max(dot(reflect(-L2, N), V), 0.0), 32.0);",
  "    // Crisp curved overhead studio clearcoat strip",
  "    vec3 refl = reflect(-V, N);",
  "    vec2 sUv = (refl.xy - vec2(-0.34, 0.46)) * rot2(-0.38);",
  "    float strip = (1.0 - smoothstep(0.0, 0.03, length(max(abs(sUv) - vec2(0.18, 0.045), 0.0)) - 0.03)) * smoothstep(0.15, 0.45, N.z);",
  "    vec3 core = u_baseColor * (0.42 + 0.62 * diff) + vec3(0.02, 0.025, 0.04) * (1.0 - u_isLight);",
  "    vec3 col = core + vec3(1.0) * (spec1 * 0.85 + strip * mix(0.28, 0.55, u_isLight)) + rimHue * (spec2 * 0.25 + fresnel * 1.15 + sharpRim * 1.55);",
  "    col = mix(col, contrastEyeCol(), evalPreviewEyes(sp));",
  "    outCol = over(vec4(col, mask), outCol);",
  "  }",
  "  return outCol;",
  "}",
  "// 2. GLASS: Blown crystal orb — transparent tinted core, chromatic R/G/B Fresnel rim, sharp softbox & bottom caustic",
  "vec4 renderGlass(vec2 p, float R) {",
  "  float r = length(p);",
  "  float aa = 0.009;",
  "  float mask = 1.0 - smoothstep(R - aa, R + aa, r);",
  "  if (mask <= 0.001) return vec4(0.0);",
  "  vec2 sp = p / max(R, 1e-4);",
  "  float z = sqrt(max(0.0, 1.0 - dot(sp, sp)));",
  "  vec3 N = normalize(vec3(sp, z));",
  "  vec3 V = vec3(0.0, 0.0, 1.0);",
  "  float fRim = pow(1.0 - N.z, 3.6);",
  "  float fEdge = pow(1.0 - N.z, 8.5);",
  "  float tirRing = exp(-pow((N.z - 0.32) / 0.09, 2.0)) * 0.40;",
  "  // Vivid physical chromatic RGB edge dispersion",
  "  vec3 disp = vec3(pow(1.0 - N.z, 2.9), pow(1.0 - N.z, 3.8), pow(1.0 - N.z, 4.9));",
  "  vec3 glassTint = mix(u_baseColor, vec3(0.65, 0.88, 1.0), 0.42);",
  "  vec3 rimTint = mix(glassTint, vec3(1.0), 0.55) + disp * vec3(0.38, 0.14, 0.48);",
  "  vec3 Rvec = reflect(-V, N);",
  "  vec2 winUv = (Rvec.xy - vec2(-0.38, 0.45)) * rot2(-0.42);",
  "  vec2 qWin = abs(winUv) - vec2(0.19, 0.082);",
  "  float dWin = length(max(qWin, 0.0)) + min(max(qWin.x, qWin.y), 0.0) - 0.042;",
  "  float softbox1 = (1.0 - smoothstep(-0.012, 0.020, dWin)) * smoothstep(0.05, 0.35, N.z);",
  "  vec3 L2 = normalize(vec3(0.56, -0.50, 0.66));",
  "  float spec2 = pow(max(dot(reflect(-L2, N), V), 0.0), 110.0);",
  "  float caustic = smoothstep(0.28, 0.0, abs(length(sp - vec2(0.10, -0.48)) - 0.23)) * smoothstep(-0.18, -0.70, sp.y) * 0.55;",
  "  vec3 causticCol = mix(vec3(0.35, 0.80, 1.0), mix(u_baseColor, vec3(1.0, 0.90, 0.68), 0.55), 0.5);",
  "  vec3 col = glassTint * 0.72 * (1.0 - tirRing) + causticCol * caustic + rimTint * (fRim * 1.15 + fEdge * 1.0) + vec3(1.0) * (softbox1 * 0.96 + spec2 * 0.92);",
  "  float baseAlpha = mix(0.16, 0.24, u_isLight);",
  "  float glassAlpha = clamp(baseAlpha + fRim * 0.80 + fEdge * 0.20 + softbox1 * 0.86 + spec2 * 0.80 + caustic * 0.45 + tirRing * 0.24, 0.0, 0.98);",
  "  float eyeMask = evalPreviewEyes(sp);",
  "  col = mix(col, contrastEyeCol(), eyeMask);",
  "  glassAlpha = mix(glassAlpha, 0.98, eyeMask);",
  "  return vec4(col, glassAlpha * mask);",
  "}",
  "// 3. HOLOGRAM: Cinema volumetric projector with fine scanlines, edge micro-grid, RGB glitch & emitter cone",
  "vec4 renderHologram(vec2 p, float R) {",
  "  float glitchCycle = fract(u_time * 0.34);",
  "  float glitchOn = step(0.935, glitchCycle);",
  "  float slice = step(0.68, hash12(vec2(floor(p.y * 16.0), floor(u_time * 18.0))));",
  "  float glitchShift = glitchOn * slice * (hash12(vec2(floor(u_time * 24.0), 3.1)) - 0.5) * 0.06;",
  "  vec2 gp = p + vec2(glitchShift, 0.0);",
  "  vec3 holoBase = mix(vec3(0.08, 0.90, 1.0), mix(u_baseColor, vec3(0.35, 0.95, 1.0), 0.65), 0.55);",
  "  // Concentric emitter base ring + subtle upward projection cone",
  "  vec2 rp = (p - vec2(0.0, -R - 0.055)) * vec2(1.0, 4.2);",
  "  float emitRing = exp(-pow((length(rp) - 0.36) / 0.028, 2.0)) * 0.92 + exp(-pow((length(rp) - 0.18) / 0.025, 2.0)) * 0.45;",
  "  float cone = smoothstep(-R - 0.06, -R + 0.14, p.y) * (1.0 - smoothstep(-R + 0.14, 0.0, p.y)) * smoothstep(0.55, 0.12, abs(p.x)) * 0.16;",
  "  vec4 outCol = vec4(holoBase * 1.18, clamp((emitRing + cone) * (0.78 + 0.22 * sin(u_time * 5.0)), 0.0, 0.92));",
  "  float r = length(gp);",
  "  float aa = 0.009;",
  "  float mask = 1.0 - smoothstep(R - aa, R + aa, r);",
  "  if (mask > 0.001) {",
  "    vec2 sp = gp / max(R, 1e-4);",
  "    float z = sqrt(max(0.0, 1.0 - dot(sp, sp)));",
  "    vec3 N = normalize(vec3(sp, z));",
  "    float fresnel = pow(1.0 - N.z, 2.2);",
  "    float scan = 0.52 + 0.48 * smoothstep(-0.15, 0.45, sin(gp.y * 175.0 - u_time * 9.5));",
  "    float microGrid = 0.88 + 0.12 * sin(gp.x * 110.0) * sin(gp.y * 110.0);",
  "    float sweep = exp(-pow(fract(u_time * 0.40 - gp.y * 0.48) - 0.5, 2.0) / 0.006);",
  "    vec3 edgeCol = mix(holoBase, vec3(0.95, 1.0, 1.0), 0.48);",
  "    vec3 col = mix(holoBase * 0.58, edgeCol, fresnel) * scan * mix(1.0, microGrid, fresnel) + edgeCol * sweep * 0.78;",
  "    if (glitchOn * slice > 0.5) col += vec3(0.38, -0.08, 0.45);",
  "    float holoAlpha = clamp(mix(0.28, 0.94, fresnel) * (0.72 + 0.28 * scan) + sweep * 0.30, 0.0, 0.96);",
  "    float eyeMask = evalPreviewEyes(sp);",
  "    col = mix(col, mix(vec3(0.90, 1.0, 1.0), vec3(0.04, 0.24, 0.36), u_isLight), eyeMask);",
  "    holoAlpha = mix(holoAlpha, 0.98, eyeMask);",
  "    outCol = over(vec4(col, holoAlpha * mask), outCol);",
  "  }",
  "  return outCol;",
  "}",
  "// 4. DISCO: Studio mirror ball with beveled 20x12 square tiles & 4-point diamond star glints",
  "vec4 renderDisco(vec2 p, float R) {",
  "  float r = length(p);",
  "  float aa = 0.009;",
  "  float mask = 1.0 - smoothstep(R - aa, R + aa, r);",
  "  if (mask <= 0.001) return vec4(0.0);",
  "  vec2 sp = p / max(R, 1e-4);",
  "  float z = sqrt(max(0.0, 1.0 - dot(sp, sp)));",
  "  vec3 N = normalize(vec3(sp, z));",
  "  float spin = u_time * 0.52 + u_rot.y;",
  "  vec3 Nr = N;",
  "  Nr.xy = rot2(0.16) * Nr.xy;",
  "  Nr.xz = rot2(spin) * Nr.xz;",
  "  float lon = atan(Nr.x, Nr.z);",
  "  float lat = asin(clamp(Nr.y, -1.0, 1.0));",
  "  float cols = 20.0; float rows = 12.0;",
  "  float uTile = (lon / TAU + 0.5) * cols;",
  "  float vTile = (lat / PI + 0.5) * rows;",
  "  vec2 tileId = floor(vec2(uTile, vTile));",
  "  vec2 tileUv = fract(vec2(uTile, vTile));",
  "  float qLon = ((tileId.x + 0.5) / cols - 0.5) * TAU;",
  "  float qLat = ((tileId.y + 0.5) / rows - 0.5) * PI;",
  "  vec3 Nf = vec3(sin(qLon) * cos(qLat), sin(qLat), cos(qLon) * cos(qLat));",
  "  Nf.xz = rot2(-spin) * Nf.xz;",
  "  Nf.xy = rot2(-0.16) * Nf.xy;",
  "  Nf = normalize(Nf);",
  "  float grout = smoothstep(0.03, 0.12, tileUv.x) * smoothstep(0.97, 0.88, tileUv.x) * smoothstep(0.03, 0.13, tileUv.y) * smoothstep(0.97, 0.87, tileUv.y);",
  "  float rnd = hash12(tileId);",
  "  vec3 V = vec3(0.0, 0.0, 1.0);",
  "  vec3 L1 = normalize(vec3(cos(u_time * 0.82), 0.65, sin(u_time * 0.82) + 0.72));",
  "  vec3 L2 = normalize(vec3(-0.72, sin(u_time * 0.65) * 0.55, 0.76));",
  "  vec3 L3 = normalize(vec3(0.60, -0.52, 0.78));",
  "  vec3 L4 = normalize(vec3(-0.36, 0.74, 0.82));",
  "  float s1 = pow(max(dot(reflect(-L1, Nf), V), 0.0), 18.0);",
  "  float s2 = pow(max(dot(reflect(-L2, Nf), V), 0.0), 16.0);",
  "  float s3 = pow(max(dot(reflect(-L3, Nf), V), 0.0), 14.0);",
  "  float s4 = pow(max(dot(reflect(-L4, Nf), V), 0.0), 28.0);",
  "  vec3 baseMirror = mix(vec3(0.14, 0.16, 0.22), mix(u_baseColor, vec3(0.76, 0.80, 0.86), 0.55), 0.65) * (0.66 + 0.34 * rnd);",
  "  vec3 glint = s1 * vec3(1.0, 0.20, 0.86) * 1.45 + s2 * vec3(0.10, 0.96, 1.0) * 1.38 + s3 * vec3(1.0, 0.84, 0.26) * 1.25 + s4 * vec3(1.0) * 1.40;",
  "  // 4-point diamond star sparkle on peak mirror facets",
  "  float peak = max(max(s1, s2), max(s3, s4));",
  "  vec2 tc = tileUv - 0.5;",
  "  float star4 = exp(-abs(tc.x) * 18.0) * exp(-abs(tc.y) * 4.0) + exp(-abs(tc.y) * 18.0) * exp(-abs(tc.x) * 4.0);",
  "  float sparkle = pow(peak, 2.2) * (0.75 + 0.85 * star4);",
  "  vec3 col = baseMirror * (0.48 + 0.52 * max(Nf.z, 0.0)) + glint + vec3(1.0) * sparkle;",
  "  col *= mix(0.16, 1.0, grout);",
  "  col += vec3(0.78, 0.88, 1.0) * pow(1.0 - N.z, 4.0) * 0.40;",
  "  col = mix(col, contrastEyeCol(), evalPreviewEyes(sp));",
  "  return vec4(col, mask);",
  "}",
  "// 5. TOON: Museum-grade 3-step cel-shaded vinyl toy with crisp ink outline & anime specular",
  "vec4 renderToon(vec2 p, float R) {",
  "  float r = length(p);",
  "  float aa = 0.009;",
  "  float outlineW = 0.038;",
  "  float outerMask = 1.0 - smoothstep(R + outlineW - aa, R + outlineW + aa, r);",
  "  if (outerMask <= 0.001) return vec4(0.0);",
  "  float innerMask = 1.0 - smoothstep(R - aa, R + aa, r);",
  "  float lum = dot(u_baseColor, vec3(0.2126, 0.7152, 0.0722));",
  "  // Crisp chalk-silver ink on very dark bases so outline pops on dark wallpapers; pure black ink otherwise",
  "  vec3 inkCol = lum < 0.14 ? vec3(0.92, 0.94, 0.98) : vec3(0.055, 0.06, 0.075);",
  "  vec3 col = inkCol;",
  "  if (innerMask > 0.001) {",
  "    vec2 sp = p / max(R, 1e-4);",
  "    float z = sqrt(max(0.0, 1.0 - dot(sp, sp)));",
  "    vec3 N = normalize(vec3(sp, z));",
  "    vec3 L = normalize(vec3(-0.46, 0.58, 0.72));",
  "    float ndl = dot(N, L);",
  "    float band1 = smoothstep(0.14, 0.17, ndl);",
  "    float band2 = smoothstep(0.60, 0.63, ndl);",
  "    vec3 shadowC = mix(u_baseColor * 0.62, vec3(0.08, 0.10, 0.18), 0.18);",
  "    vec3 midC = mix(u_baseColor, u_baseColor * 1.08 + vec3(0.04), lum < 0.14 ? 0.85 : 0.15);",
  "    vec3 hiC = mix(midC, vec3(1.0), lum < 0.14 ? 0.16 : 0.24);",
  "    vec3 body = mix(shadowC, mix(midC, hiC, band2), band1);",
  "    // Clean shadow-side rim sliver",
  "    float rimSliver = smoothstep(0.72, 0.77, 1.0 - N.z) * smoothstep(0.0, -0.45, sp.y) * 0.42;",
  "    body = mix(body, mix(midC, vec3(0.85, 0.92, 1.0), 0.55), rimSliver);",
  "    // Sharp tilted comic specular pill + tiny companion dot",
  "    vec2 hp = rot2(0.56) * (sp - vec2(-0.41, 0.42));",
  "    float specPill = 1.0 - smoothstep(0.048, 0.062, sdCapsule2D(hp, vec2(-0.075, 0.0), vec2(0.075, 0.0), 0.01));",
  "    float specDot = 1.0 - smoothstep(0.032, 0.044, length(sp - vec2(-0.22, 0.56)));",
  "    body = mix(body, vec3(1.0), max(specPill, specDot) * (lum < 0.14 ? 0.62 : 0.92));",
  "    body = mix(body, contrastEyeCol(), evalPreviewEyes(sp));",
  "    col = mix(inkCol, body, innerMask);",
  "  }",
  "  return vec4(col, outerMask);",
  "}",
  "// 6. PARTICLES: 120-star 3D swirling cosmic particle orb harmonized with u_baseColor",
  "vec4 renderParticles(vec2 p, float R) {",
  "  float r = length(p);",
  "  vec4 outCol = vec4(0.0);",
  "  float coreR = R * 0.88;",
  "  float coreMask = 1.0 - smoothstep(coreR - 0.03, coreR + 0.03, r);",
  "  if (coreMask > 0.001) {",
  "    vec2 sp = p / max(coreR, 1e-4);",
  "    float z = sqrt(max(0.0, 1.0 - dot(sp, sp)));",
  "    vec3 coreCol = mix(u_baseColor * 0.85, vec3(0.07, 0.06, 0.18), 0.35 * (1.0 - u_isLight));",
  "    outCol = vec4(coreCol, coreMask * mix(0.46, 0.58, u_isLight) * (0.48 + 0.52 * z));",
  "  }",
  "  vec3 accRgb = vec3(0.0);",
  "  float accA = 0.0;",
  "  const int COUNT = 120;",
  "  float golden = 2.39996323;",
  "  for (int i = 0; i < COUNT; i++) {",
  "    float fi = float(i);",
  "    float t = (fi + 0.5) / float(COUNT);",
  "    float y0 = 1.0 - 2.0 * t;",
  "    float rad = sqrt(max(0.0, 1.0 - y0 * y0));",
  "    float speed = 0.42 + 0.55 * fract(fi * 0.37);",
  "    float theta = golden * fi + u_time * speed * (mod(fi, 2.0) < 0.5 ? 1.0 : -0.75) + u_rot.y;",
  "    float shell = R * (0.76 + 0.26 * sin(u_time * 1.15 + fi * 1.7));",
  "    vec3 pos = vec3(cos(theta) * rad, y0, sin(theta) * rad) * shell;",
  "    pos.yz = rot2(0.24 * sin(u_time * 0.5) + u_rot.x * 0.5) * pos.yz;",
  "    float depth = smoothstep(-R, R, pos.z);",
  "    float d = length(p - pos.xy);",
  "    float starCore = exp(-pow(d / mix(0.009, 0.019, depth), 2.0));",
  "    float starHalo = exp(-pow(d / mix(0.020, 0.038, depth), 2.0)) * 0.52;",
  "    float huePick = fract(fi * 0.19 + u_time * 0.04);",
  "    vec3 accent = huePick < 0.33 ? vec3(0.14, 0.92, 1.0) : (huePick < 0.66 ? vec3(0.60, 0.34, 1.0) : vec3(1.0, 0.26, 0.84));",
  "    vec3 pCol = mix(accent, mix(u_baseColor, vec3(1.0), 0.35), 0.42);",
  "    float w = (starCore + starHalo) * mix(0.24, 1.0, depth);",
  "    accRgb += mix(pCol, vec3(1.0), starCore * 0.72) * w;",
  "    accA = max(accA, clamp(w * 0.95, 0.0, 1.0));",
  "  }",
  "  if (accA > 0.001) {",
  "    outCol = over(vec4(min(accRgb / max(accA, 0.35), vec3(1.25)), clamp(accA, 0.0, 1.0)), outCol);",
  "  }",
  "  if (r < coreR) {",
  "    float eyeMask = evalPreviewEyes(p / max(coreR, 1e-4));",
  "    if (eyeMask > 0.001) outCol = over(vec4(contrastEyeCol(), eyeMask), outCol);",
  "  }",
  "  return outCol;",
  "}",
  "// 7. PLANET: Miniature gas-giant Saturn with swirling bands, cast ring shadow & 3D orbiting moon",
  "vec4 renderPlanet(vec2 p, float R) {",
  "  float pR = R * 0.86;",
  "  float aa = 0.009;",
  "  vec3 ringN = normalize(vec3(-0.22, 0.88, 0.42));",
  "  float ringZ = -(p.x * ringN.x + p.y * ringN.y) / ringN.z;",
  "  float ringRad = length(vec3(p.x, p.y, ringZ));",
  "  float rIn = pR * 1.20; float rOut = pR * 1.76;",
  "  float ringMask = smoothstep(rIn - 0.018, rIn + 0.018, ringRad) * (1.0 - smoothstep(rOut - 0.018, rOut + 0.018, ringRad));",
  "  float ringBands = 0.64 + 0.36 * sin(ringRad * 58.0 - u_time * 1.1);",
  "  float cassini = 1.0 - 0.84 * exp(-pow((ringRad - pR * 1.50) / 0.020, 2.0));",
  "  float tRing = (ringRad - rIn) / max(rOut - rIn, 1e-4);",
  "  vec3 ringA = mix(vec3(0.30, 0.86, 1.0), mix(u_baseColor, vec3(1.0, 0.92, 0.80), 0.6), 0.55);",
  "  vec3 ringB = mix(vec3(0.72, 0.56, 1.0), vec3(0.84, 0.90, 1.0), u_isLight);",
  "  vec4 ringRgba = vec4(mix(ringA, ringB, tRing) * ringBands * cassini, ringMask * 0.92);",
  "  float moonAng = u_time * 1.22;",
  "  vec3 moonCenter = vec3(cos(moonAng) * pR * 1.56, sin(moonAng) * pR * 0.48 + 0.12, sin(moonAng) * pR * 1.12);",
  "  moonCenter.xy = rot2(0.24) * moonCenter.xy;",
  "  float moonR = pR * 0.18;",
  "  float moonMask = 1.0 - smoothstep(moonR - aa, moonR + aa, length(p - moonCenter.xy));",
  "  vec4 moonRgba = vec4(0.0);",
  "  if (moonMask > 0.001) {",
  "    vec2 mp = (p - moonCenter.xy) / moonR;",
  "    vec3 mN = normalize(vec3(mp, sqrt(max(0.0, 1.0 - dot(mp, mp)))));",
  "    float mDiff = max(dot(mN, normalize(vec3(-0.5, 0.6, 0.7))), 0.10);",
  "    vec3 mCol = mix(vec3(0.76, 0.94, 1.0), vec3(1.0, 0.86, 0.56), u_isLight) * (0.34 + 0.82 * mDiff);",
  "    moonRgba = vec4(mCol, moonMask);",
  "  }",
  "  float sphereMask = 1.0 - smoothstep(pR - aa, pR + aa, length(p));",
  "  vec4 sphereRgba = vec4(0.0);",
  "  if (sphereMask > 0.001) {",
  "    vec2 sp = p / max(pR, 1e-4);",
  "    float z = sqrt(max(0.0, 1.0 - dot(sp, sp)));",
  "    vec3 N = normalize(vec3(sp, z));",
  "    vec3 L = normalize(vec3(-0.5, 0.65, 0.75));",
  "    float diff = max(dot(N, L), 0.0);",
  "    float fresnel = pow(1.0 - N.z, 3.0);",
  "    vec3 P3 = vec3(p, z * pR);",
  "    float tShadow = -dot(P3, ringN) / max(dot(L, ringN), 0.1);",
  "    vec3 shadowHit = P3 + L * tShadow;",
  "    float sRad = length(shadowHit);",
  "    float ringShadow = (tShadow > 0.0 && sRad > rIn && sRad < rOut) ? 0.54 : 1.0;",
  "    float swirl = sin(sp.x * 4.5 + u_time * 0.35 + u_rot.y) * 0.55 + cos(sp.y * 8.0) * 0.25;",
  "    float band = 0.5 + 0.5 * sin((sp.y * 1.2 + sp.x * 0.20) * 14.5 + swirl);",
  "    float polar = smoothstep(0.45, 0.98, abs(sp.y));",
  "    vec3 pLo = mix(u_baseColor * 0.72, vec3(0.08, 0.10, 0.20), 0.28 * (1.0 - u_isLight));",
  "    vec3 pHi = mix(u_baseColor * 1.15 + vec3(0.08), vec3(0.96, 0.88, 0.76), 0.35 * u_isLight);",
  "    vec3 baseP = mix(pLo, pHi, band * 0.75) * (1.0 - polar * 0.22);",
  "    vec3 atmo = mix(vec3(0.32, 0.86, 1.0), mix(u_baseColor, vec3(1.0), 0.55), 0.55);",
  "    vec3 col = baseP * (0.34 + 0.72 * diff * ringShadow) + atmo * fresnel * 0.68;",
  "    col = mix(col, contrastEyeCol(), evalPreviewEyes(sp));",
  "    sphereRgba = vec4(col, sphereMask);",
  "  }",
  "  vec4 outCol = vec4(0.0);",
  "  if (ringZ < 0.0) outCol = over(ringRgba, outCol);",
  "  if (moonCenter.z < 0.0) outCol = over(moonRgba, outCol);",
  "  outCol = over(sphereRgba, outCol);",
  "  if (ringZ >= 0.0) outCol = over(ringRgba, outCol);",
  "  if (moonCenter.z >= 0.0) outCol = over(moonRgba, outCol);",
  "  return outCol;",
  "}",
  "// 8. GHOST: Solid, plush sculpted 3D pleated cloth sheet (alpha ~0.92-0.98) with 3-point studio lighting",
  "vec4 renderGhost(vec2 p, float R) {",
  "  float gR = R * 0.98;",
  "  float aa = 0.010;",
  "  float sway = sin(u_time * 2.1 + p.y * 1.9) * 0.022 * smoothstep(0.1, -gR, p.y);",
  "  vec2 gp = p + vec2(sway, 0.0);",
  "  float domeY = gp.y - 0.06;",
  "  float widthAtY = gR * 0.94 * (1.0 + 0.14 * smoothstep(0.06, -gR, gp.y));",
  "  float dTop = length(vec2(gp.x, max(domeY, 0.0))) - gR * 0.94;",
  "  float dSides = abs(gp.x) - widthAtY;",
  "  float wave = 0.062 * sin(gp.x * 14.5 + u_time * 3.0) + 0.020 * cos(gp.x * 23.0 - u_time * 2.0);",
  "  float bottomY = -gR * 0.90 + wave;",
  "  float dBody = (domeY > 0.0) ? dTop : max(dSides, bottomY - gp.y);",
  "  float mask = 1.0 - smoothstep(-aa, aa, dBody);",
  "  if (mask <= 0.001) return vec4(0.0);",
  "  float nx = clamp(gp.x / max(widthAtY, 1e-4), -1.0, 1.0);",
  "  float ny = clamp((gp.y - 0.04) / gR, -1.0, 1.0);",
  "  // Deep sculptural cloth pleats with ambient occlusion in fold valleys",
  "  float pleatAmp = smoothstep(0.14, -gR * 0.85, gp.y);",
  "  float pleatPhase = gp.x * 14.5 + u_time * 3.0;",
  "  float pleat = 0.34 * cos(pleatPhase) * pleatAmp;",
  "  float valleyAO = mix(1.0, 0.78 + 0.22 * (0.5 + 0.5 * sin(pleatPhase)), pleatAmp);",
  "  float nz = sqrt(max(0.06, 1.0 - nx * nx * 0.84 - max(ny, 0.0) * max(ny, 0.0) * 0.65));",
  "  vec3 N = normalize(vec3(nx + pleat, ny * 0.68, nz));",
  "  vec3 Lkey = normalize(vec3(-0.46, 0.70, 0.76));",
  "  vec3 Lfill = normalize(vec3(0.65, 0.15, 0.60));",
  "  float keyDiff = max(dot(N, Lkey), 0.0);",
  "  float fillDiff = max(dot(N, Lfill), 0.0);",
  "  float fresnel = pow(1.0 - N.z, 2.5);",
  "  float spec = pow(max(dot(reflect(-Lkey, N), vec3(0.0, 0.0, 1.0)), 0.0), 32.0) * 0.26;",
  "  // Rich plush cloth palette adapted to u_baseColor (high readability on both dark and light colors)",
  "  vec3 clothLo = mix(u_baseColor * 0.58, vec3(0.10, 0.12, 0.20), 0.30 * (1.0 - u_isLight));",
  "  vec3 clothHi = mix(u_baseColor * 1.12 + vec3(0.08), vec3(1.0), 0.22);",
  "  vec3 col = mix(clothLo, clothHi, 0.30 + 0.70 * keyDiff) * valleyAO;",
  "  col += mix(vec3(0.32, 0.45, 0.72), vec3(0.85, 0.90, 1.0), u_isLight) * fillDiff * 0.18;",
  "  col += mix(vec3(0.55, 0.76, 1.0), vec3(1.0), u_isLight) * (fresnel * 0.45 + spec);",
  "  // Subtle warm/cool subsurface rim along the very bottom hem edge",
  "  float hemEdge = 1.0 - smoothstep(bottomY, bottomY + 0.14, gp.y);",
  "  col += mix(u_baseColor, vec3(0.75, 0.88, 1.0), 0.45) * hemEdge * 0.18;",
  "  // Solid, tangible cloth opacity (~0.94-0.98 across body, ~0.88 at very bottom hem tips)",
  "  float ghostAlpha = mix(0.88, 0.975, smoothstep(bottomY - 0.01, bottomY + 0.20, gp.y));",
  "  vec2 ep = (gp - vec2(0.0, 0.06)) / (gR * 0.94);",
  "  if (length(ep) < 0.96) {",
  "    float eyeMask = evalPreviewEyes(ep);",
  "    col = mix(col, contrastEyeCol(), eyeMask);",
  "    ghostAlpha = mix(ghostAlpha, 0.99, eyeMask);",
  "  }",
  "  return vec4(col, ghostAlpha * mask);",
  "}",
  "void main() {",
  "  vec2 p = v_uv * 2.0 - 1.0;",
  "  p.y += 0.04;",
  "  p -= u_offset;",
  "  p /= max(u_scale, vec2(0.35));",
  "  float R = 0.6154;",
  "  vec4 res = vec4(0.0);",
  "  if (u_mod == 1) res = renderNeon(p, R);",
  "  else if (u_mod == 2) res = renderGlass(p, R);",
  "  else if (u_mod == 3) res = renderHologram(p, R);",
  "  else if (u_mod == 4) res = renderDisco(p, R);",
  "  else if (u_mod == 5) res = renderToon(p, R);",
  "  else if (u_mod == 6) res = renderParticles(p, R);",
  "  else if (u_mod == 7) res = renderPlanet(p, R);",
  "  else if (u_mod == 8) res = renderGhost(p, R);",
  "  if (u_error > 0.01 && res.a > 0.01) {",
  "    res.rgb = mix(res.rgb, vec3(1.0, 0.28, 0.30), u_error * 0.42);",
  "  }",
  "  gl_FragColor = clamp(res, 0.0, 1.0);",
  "}",
].join("\n");

function compileShader(gl: WebGLRenderingContext, type: number, src: string): WebGLShader {
  const s = gl.createShader(type);
  if (!s) throw new Error("Failed to create WebGL shader");
  gl.shaderSource(s, src);
  gl.compileShader(s);
  if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) {
    const log = gl.getShaderInfoLog(s) || "Unknown shader error";
    gl.deleteShader(s);
    throw new Error(log);
  }
  return s;
}

export interface GrokBot3DFrame {
  time: number;
  mod: GrokBot3DMod;
  baseColor: string;
  offsetX: number;
  offsetY: number;
  scaleX: number;
  scaleY: number;
  rotX: number;
  rotY: number;
  rotZ: number;
  voice: number;
  error: number;
  drawEyes: boolean;
}

export class GrokBot3DRenderer {
  private gl: WebGLRenderingContext | null = null;
  private program: WebGLProgram | null = null;
  private buffer: WebGLBuffer | null = null;
  private locs: Record<string, WebGLUniformLocation | null> = {};
  private posLoc = -1;

  constructor(private canvas: HTMLCanvasElement) {
    const gl = canvas.getContext("webgl", {
      alpha: true,
      premultipliedAlpha: false,
      antialias: true,
      depth: false,
      stencil: false,
      preserveDrawingBuffer: true,
    });
    if (!gl) return;
    try {
      const vs = compileShader(gl, gl.VERTEX_SHADER, VERT_SRC);
      const fs = compileShader(gl, gl.FRAGMENT_SHADER, FRAG_SRC);
      const prog = gl.createProgram();
      if (!prog) throw new Error("Failed to create WebGL program");
      gl.attachShader(prog, vs);
      gl.attachShader(prog, fs);
      gl.linkProgram(prog);
      gl.deleteShader(vs);
      gl.deleteShader(fs);
      if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) {
        const log = gl.getProgramInfoLog(prog) || "Program link failed";
        gl.deleteProgram(prog);
        throw new Error(log);
      }
      const buf = gl.createBuffer();
      if (!buf) throw new Error("Failed to create vertex buffer");
      gl.bindBuffer(gl.ARRAY_BUFFER, buf);
      gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), gl.STATIC_DRAW);

      this.gl = gl;
      this.program = prog;
      this.buffer = buf;
      this.posLoc = gl.getAttribLocation(prog, "a_pos");
      for (const name of [
        "u_time",
        "u_mod",
        "u_baseColor",
        "u_isLight",
        "u_offset",
        "u_scale",
        "u_rot",
        "u_voice",
        "u_error",
        "u_drawEyes",
      ]) {
        this.locs[name] = gl.getUniformLocation(prog, name);
      }
    } catch (err) {
      console.error("[GrokBot3D] WebGL init error:", err);
      this.dispose();
    }
  }

  get ok(): boolean {
    return this.gl !== null && this.program !== null;
  }

  resize(cssSize: number, maxDpr = 2) {
    const gl = this.gl;
    if (!gl) return;
    const dpr = Math.min(maxDpr, Math.max(1, window.devicePixelRatio || 1));
    const px = Math.max(1, Math.round(cssSize * dpr));
    if (this.canvas.width !== px || this.canvas.height !== px) {
      this.canvas.width = px;
      this.canvas.height = px;
    }
    gl.viewport(0, 0, px, px);
  }

  draw(frame: GrokBot3DFrame) {
    const gl = this.gl;
    const prog = this.program;
    if (!gl || !prog || !this.buffer) return;

    const [r, g, b] = parseHexRgb(frame.baseColor);
    const light = isLightColor(frame.baseColor) ? 1.0 : 0.0;

    gl.clearColor(0, 0, 0, 0);
    gl.clear(gl.COLOR_BUFFER_BIT);
    gl.useProgram(prog);

    gl.bindBuffer(gl.ARRAY_BUFFER, this.buffer);
    gl.enableVertexAttribArray(this.posLoc);
    gl.vertexAttribPointer(this.posLoc, 2, gl.FLOAT, false, 0, 0);

    gl.uniform1f(this.locs.u_time, frame.time);
    gl.uniform1i(this.locs.u_mod, MOD_INDEX[frame.mod]);
    gl.uniform3f(this.locs.u_baseColor, r, g, b);
    gl.uniform1f(this.locs.u_isLight, light);
    gl.uniform2f(this.locs.u_offset, frame.offsetX, frame.offsetY);
    gl.uniform2f(this.locs.u_scale, frame.scaleX, frame.scaleY);
    gl.uniform3f(this.locs.u_rot, frame.rotX, frame.rotY, frame.rotZ);
    gl.uniform1f(this.locs.u_voice, frame.voice);
    gl.uniform1f(this.locs.u_error, frame.error);
    gl.uniform1f(this.locs.u_drawEyes, frame.drawEyes ? 1.0 : 0.0);

    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
  }

  dispose() {
    const gl = this.gl;
    if (gl) {
      if (this.buffer) gl.deleteBuffer(this.buffer);
      if (this.program) gl.deleteProgram(this.program);
      gl.getExtension("WEBGL_lose_context")?.loseContext();
    }
    this.gl = null;
    this.program = null;
    this.buffer = null;
    this.locs = {};
  }
}

const snapshotCache = new Map<string, string | null>();
const MAX_SNAPSHOT_CACHE = 72;
let sharedSnapCanvas: HTMLCanvasElement | null = null;
let sharedSnapRenderer: GrokBot3DRenderer | null = null;

/** Renders a crisp static PNG preview using ONE shared offscreen WebGL context (never thrashes WebGL contexts on macOS WKWebView). */
export function renderGrokBot3DSnapshot(mod: GrokBot3DMod, baseColor: string, size = 128): string | null {
  const cleanColor = normalizeGrokBotColor(baseColor);
  const key = mod + ":" + cleanColor + ":" + size;
  if (snapshotCache.has(key)) return snapshotCache.get(key) ?? null;
  try {
    if (!sharedSnapCanvas || !sharedSnapRenderer || !sharedSnapRenderer.ok) {
      sharedSnapCanvas = document.createElement("canvas");
      sharedSnapCanvas.width = size;
      sharedSnapCanvas.height = size;
      sharedSnapRenderer = new GrokBot3DRenderer(sharedSnapCanvas);
    }
    if (!sharedSnapRenderer.ok) {
      snapshotCache.set(key, null);
      return null;
    }
    sharedSnapRenderer.resize(size, 1);
    sharedSnapRenderer.draw({
      time: 1.6,
      mod,
      baseColor: cleanColor,
      offsetX: 0,
      offsetY: 0,
      scaleX: 1,
      scaleY: 1,
      rotX: 0,
      rotY: 0,
      rotZ: 0,
      voice: 0,
      error: 0,
      drawEyes: true,
    });
    const url = sharedSnapCanvas.toDataURL("image/png");
    if (snapshotCache.size >= MAX_SNAPSHOT_CACHE) {
      const oldest = snapshotCache.keys().next().value;
      if (oldest !== undefined) snapshotCache.delete(oldest);
    }
    snapshotCache.set(key, url);
    return url;
  } catch {
    snapshotCache.set(key, null);
    return null;
  }
}

export function hslToHex(h: number, s: number, l: number): string {
  const hue = ((h % 360) + 360) % 360;
  const sat = Math.max(0, Math.min(1, s / 100));
  const lig = Math.max(0, Math.min(1, l / 100));
  const c = (1 - Math.abs(2 * lig - 1)) * sat;
  const x = c * (1 - Math.abs(((hue / 60) % 2) - 1));
  const m = lig - c / 2;
  let r = 0, g = 0, b = 0;
  if (hue < 60) { r = c; g = x; }
  else if (hue < 120) { r = x; g = c; }
  else if (hue < 180) { g = c; b = x; }
  else if (hue < 240) { g = x; b = c; }
  else if (hue < 300) { r = x; b = c; }
  else { r = c; b = x; }
  const toHex = (v: number) => Math.round((v + m) * 255).toString(16).padStart(2, "0").toUpperCase();
  return "#" + toHex(r) + toHex(g) + toHex(b);
}

export function hexToHsl(hex: string): [number, number, number] {
  const [r, g, b] = parseHexRgb(hex);
  const max = Math.max(r, g, b);
  const min = Math.min(r, g, b);
  const l = (max + min) / 2;
  if (max === min) return [0, 0, Math.round(l * 100)];
  const d = max - min;
  const s = l > 0.5 ? d / (2 - max - min) : d / (max + min);
  let h = 0;
  if (max === r) h = ((g - b) / d + (g < b ? 6 : 0)) * 60;
  else if (max === g) h = ((b - r) / d + 2) * 60;
  else h = ((r - g) / d + 4) * 60;
  return [Math.round(h), Math.round(s * 100), Math.round(l * 100)];
}
