// Studio-grade WebGL 3D renderer for the 8 Grok Bot 3D Studio mods.
// Transparent WebGL canvas (alpha: true, premultipliedAlpha: false), zero external deps,
// safe on macOS WKWebView and Windows WebView2.
// Driven in live mode by @bible-strong/avatar-core (GrokBot3DFigure) so the 3D body
// inherits OG Grok Bot's exact squash, bounce, 3D head rotation, and whimsical spins.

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

export const GROKBOT_MOD_META: Record<GrokBotMod, { label: string; hint: string }> = {
  default: { label: "Default", hint: "Classic Grok Bot" },
  neon: { label: "Neon", hint: "Studio obsidian + razor neon rim" },
  glass: { label: "Glass", hint: "Clear crystal raytraced orb" },
  hologram: { label: "Hologram", hint: "Volumetric cyan scanlines" },
  disco: { label: "Disco", hint: "3D faceted mirror ball" },
  toon: { label: "Toon", hint: "Cel-shaded ink outline" },
  particles: { label: "Particles", hint: "Swirling 3D star cloud" },
  planet: { label: "Planet", hint: "Saturn ring, shadow & moon" },
  ghost: { label: "Ghost", hint: "3D pleated phantom cloth" },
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
  return id === "grok-bot" || id === "grok-white";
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
  "uniform float u_white;",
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
  "// Used only for static Settings preview thumbnails (u_drawEyes > 0.5).",
  "// Live mode draws the real @bible-strong/avatar-core SVG eyes on top.",
  "float evalPreviewEyes(vec2 sp) {",
  "  if (u_drawEyes < 0.5 || length(sp) > 0.96) return 0.0;",
  "  float dL = sdCapsule2D(sp - vec2(-0.3105, 0.0583), vec2(0.0, -0.1560), vec2(0.0, 0.1560), 0.1252);",
  "  float dR = sdCapsule2D(sp - vec2(0.3105, 0.0583), vec2(0.0, -0.1560), vec2(0.0, 0.1560), 0.1252);",
  "  return 1.0 - smoothstep(-0.008, 0.014, min(dL, dR));",
  "}",
  "vec4 over(vec4 src, vec4 dst) {",
  "  float a = src.a + dst.a * (1.0 - src.a);",
  "  if (a < 1e-5) return vec4(0.0);",
  "  vec3 c = (src.rgb * src.a + dst.rgb * dst.a * (1.0 - src.a)) / a;",
  "  return vec4(c, a);",
  "}",
  "// 1. NEON: Deep glossy obsidian/pearl 3D sphere + razor-sharp tight cyan-magenta Fresnel rim",

  "vec4 renderNeon(vec2 p, float R) {",
  "  float r = length(p);",
  "  float aa = 0.010;",
  "  float mask = 1.0 - smoothstep(R - aa, R + aa, r);",
  "  float angle = atan(p.y, p.x);",
  "  float gradT = 0.5 + 0.5 * sin(angle - u_time * 0.75 + 0.9);",
  "  vec3 magenta = vec3(1.0, 0.12, 0.76);",
  "  vec3 cyan = vec3(0.0, 0.96, 1.0);",
  "  vec3 rimHue = mix(cyan, magenta, gradT);",
  "  // Razor-thin tight neon LED tube right on the exact silhouette border (zero blurry cloud)",
  "  float edgeDist = abs(r - R);",
  "  float tightTube = exp(-pow(edgeDist / 0.015, 2.0)) * 0.95;",
  "  float microGlow = exp(-pow(edgeDist / 0.032, 2.0)) * 0.32 * smoothstep(R + 0.055, R, r);",
  "  vec4 outCol = vec4(rimHue * 1.15, clamp(tightTube + microGlow, 0.0, 0.95));",
  "  if (mask > 0.001) {",
  "    vec2 sp = p / max(R, 1e-4);",
  "    float z = sqrt(max(0.0, 1.0 - dot(sp, sp)));",
  "    vec3 N = normalize(vec3(sp, z));",
  "    vec3 V = vec3(0.0, 0.0, 1.0);",
  "    float fresnel = pow(1.0 - N.z, 3.6);",
  "    float sharpRim = pow(1.0 - N.z, 7.5);",
  "    vec3 L1 = normalize(vec3(-0.48, 0.68, 0.78));",
  "    float diff = max(dot(N, L1), 0.0);",
  "    float spec = pow(max(dot(reflect(-L1, N), V), 0.0), 64.0);",
  "    // Crisp curved top-left studio reflection strip on glossy obsidian dome",
  "    vec3 refl = reflect(-V, N);",
  "    float softbox = smoothstep(0.32, 0.24, length((refl.xy - vec2(-0.36, 0.44)) * vec2(1.0, 1.65))) * 0.22;",
  "    vec3 darkBody = vec3(0.025, 0.028, 0.045) * (0.45 + 0.55 * diff) + vec3(0.28, 0.32, 0.45) * (spec * 0.85 + softbox);",
  "    vec3 whiteBody = vec3(0.92, 0.935, 0.97) * (0.72 + 0.28 * diff) + vec3(1.0) * (spec * 0.6 + softbox * 0.8);",
  "    vec3 col = mix(darkBody, whiteBody, u_white);",
  "    // Tight neon rim light wrapping only the grazing 3D edge",
  "    col += rimHue * (fresnel * 1.15 + sharpRim * 1.45);",
  "    float eyeMask = evalPreviewEyes(sp);",
  "    col = mix(col, mix(vec3(0.98, 0.99, 1.0), vec3(0.055, 0.055, 0.06), u_white), eyeMask);",
  "    outCol = over(vec4(col, mask), outCol);",
  "  }",
  "  return outCol;",
  "}",
  "// 2. GLASS: True physical raytraced clear crystal orb (transparent center + sharp softboxes + chromatic Fresnel)",
  "vec4 renderGlass(vec2 p, float R) {",
  "  float r = length(p);",
  "  float aa = 0.010;",
  "  float mask = 1.0 - smoothstep(R - aa, R + aa, r);",
  "  if (mask <= 0.001) return vec4(0.0);",
  "  vec2 sp = p / max(R, 1e-4);",
  "  float z = sqrt(max(0.0, 1.0 - dot(sp, sp)));",
  "  vec3 N = normalize(vec3(sp, z));",
  "  vec3 V = vec3(0.0, 0.0, 1.0);",
  "  // Physical Schlick-like Fresnel: clear in center, mirror-bright at grazing edge",
  "  float fRim = pow(1.0 - N.z, 3.8);",
  "  float fEdge = pow(1.0 - N.z, 8.0);",
  "  // Subtle dark total-internal-reflection ring just inside the bright outer rim",
  "  float tirRing = exp(-pow((N.z - 0.34) / 0.11, 2.0)) * 0.35;",
  "  // Chromatic RGB dispersion along grazing edge",
  "  vec3 disp = vec3(pow(1.0 - N.z, 3.2), pow(1.0 - N.z, 4.0), pow(1.0 - N.z, 5.0));",
  "  vec3 rimTint = mix(vec3(0.68, 0.90, 1.0), vec3(1.0, 0.98, 0.96), u_white) + disp * vec3(0.32, 0.10, 0.42);",
  "  // Sharp curved studio softbox window reflection (upper-left) in reflection space",
  "  vec3 Rvec = reflect(-V, N);",
  "  vec2 winUv = (Rvec.xy - vec2(-0.38, 0.44)) * rot2(-0.42);",
  "  vec2 qWin = abs(winUv) - vec2(0.19, 0.085);",
  "  float dWin = length(max(qWin, 0.0)) + min(max(qWin.x, qWin.y), 0.0) - 0.045;",
  "  float softbox1 = (1.0 - smoothstep(-0.015, 0.025, dWin)) * smoothstep(0.0, 0.35, N.z);",
  "  // Sharp secondary pinpoint specular glint",
  "  vec3 L2 = normalize(vec3(0.55, -0.52, 0.65));",
  "  float spec2 = pow(max(dot(reflect(-L2, N), V), 0.0), 96.0);",
  "  // Crisp internal bottom refraction caustic crescent",
  "  float caustic = smoothstep(0.32, 0.0, abs(length(sp - vec2(0.12, -0.46)) - 0.24)) * smoothstep(-0.15, -0.68, sp.y) * 0.48;",
  "  vec3 causticCol = mix(vec3(0.30, 0.72, 1.0), vec3(1.0, 0.88, 0.64), u_white);",
  "  vec3 interiorCol = mix(vec3(0.06, 0.10, 0.18), vec3(0.86, 0.92, 1.0), u_white);",
  "  vec3 col = interiorCol * (1.0 - tirRing) + causticCol * caustic + rimTint * (fRim * 1.05 + fEdge * 0.95) + vec3(1.0) * (softbox1 * 0.95 + spec2 * 0.85);",
  "  // High-clarity transparent interior (~0.18-0.24) with crisp opaque glass rim & highlights",
  "  float baseAlpha = mix(0.18, 0.26, u_white);",
  "  float glassAlpha = clamp(baseAlpha + fRim * 0.78 + fEdge * 0.20 + softbox1 * 0.82 + spec2 * 0.75 + caustic * 0.42 + tirRing * 0.22, 0.0, 0.98);",
  "  float eyeMask = evalPreviewEyes(sp);",
  "  col = mix(col, mix(vec3(0.98, 0.99, 1.0), vec3(0.055, 0.055, 0.06), u_white), eyeMask);",
  "  glassAlpha = mix(glassAlpha, 0.98, eyeMask);",
  "  return vec4(col, glassAlpha * mask);",
  "}",
  "// 3. HOLOGRAM: Volumetric translucent cyan projection with crisp fine scanlines & emitter ring",
  "vec4 renderHologram(vec2 p, float R) {",
  "  float glitchCycle = fract(u_time * 0.36);",
  "  float glitchOn = step(0.93, glitchCycle);",
  "  float slice = step(0.70, hash12(vec2(floor(p.y * 16.0), floor(u_time * 18.0))));",
  "  float glitchShift = glitchOn * slice * (hash12(vec2(floor(u_time * 24.0), 3.1)) - 0.5) * 0.065;",
  "  vec2 gp = p + vec2(glitchShift, 0.0);",
  "  // Crisp glowing holographic emitter ring below orb",
  "  vec2 rp = (p - vec2(0.0, -R - 0.055)) * vec2(1.0, 4.0);",
  "  float emitRing = exp(-pow((length(rp) - 0.34) / 0.032, 2.0)) * 0.85 + exp(-pow((length(rp) - 0.16) / 0.03, 2.0)) * 0.40;",
  "  vec3 holoCyan = mix(vec3(0.08, 0.92, 1.0), vec3(0.78, 0.97, 1.0), u_white);",
  "  vec4 outCol = vec4(holoCyan * 1.15, clamp(emitRing * (0.75 + 0.25 * sin(u_time * 5.0)), 0.0, 0.90));",
  "  float r = length(gp);",
  "  float aa = 0.010;",
  "  float mask = 1.0 - smoothstep(R - aa, R + aa, r);",
  "  if (mask > 0.001) {",
  "    vec2 sp = gp / max(R, 1e-4);",
  "    float z = sqrt(max(0.0, 1.0 - dot(sp, sp)));",
  "    vec3 N = normalize(vec3(sp, z));",
  "    float fresnel = pow(1.0 - N.z, 2.4);",
  "    float scan = 0.55 + 0.45 * smoothstep(-0.2, 0.4, sin(gp.y * 165.0 - u_time * 9.0));",
  "    float vGrid = 0.92 + 0.08 * sin(gp.x * 95.0 + u_time * 2.0);",
  "    float sweep = exp(-pow(fract(u_time * 0.42 - gp.y * 0.45) - 0.5, 2.0) / 0.008);",
  "    vec3 coreCol = mix(vec3(0.04, 0.48, 0.68), vec3(0.64, 0.93, 1.0), u_white);",
  "    vec3 edgeCol = mix(vec3(0.28, 0.98, 1.0), vec3(0.95, 1.0, 1.0), u_white);",
  "    vec3 col = mix(coreCol, edgeCol, fresnel) * scan * vGrid + edgeCol * sweep * 0.70;",
  "    if (glitchOn * slice > 0.5) col += vec3(0.30, 0.0, 0.42);",
  "    float holoAlpha = clamp(mix(0.26, 0.92, fresnel) * (0.72 + 0.28 * scan) + sweep * 0.28, 0.0, 0.95);",
  "    float eyeMask = evalPreviewEyes(sp);",
  "    col = mix(col, mix(vec3(0.88, 1.0, 1.0), vec3(0.04, 0.22, 0.34), u_white), eyeMask);",
  "    holoAlpha = mix(holoAlpha, 0.98, eyeMask);",
  "    outCol = over(vec4(col, holoAlpha * mask), outCol);",
  "  }",
  "  return outCol;",
  "}",
  "// 4. DISCO: True 3D faceted mirror-ball tiles rotating with u_rot.y and catching sharp studio lights",
  "vec4 renderDisco(vec2 p, float R) {",
  "  float r = length(p);",
  "  float aa = 0.010;",
  "  float mask = 1.0 - smoothstep(R - aa, R + aa, r);",
  "  if (mask <= 0.001) return vec4(0.0);",
  "  vec2 sp = p / max(R, 1e-4);",
  "  float z = sqrt(max(0.0, 1.0 - dot(sp, sp)));",
  "  vec3 N = normalize(vec3(sp, z));",
  "  float spin = u_time * 0.55 + u_rot.y;",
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
  "  float grout = smoothstep(0.02, 0.11, tileUv.x) * smoothstep(0.98, 0.89, tileUv.x) * smoothstep(0.02, 0.12, tileUv.y) * smoothstep(0.98, 0.88, tileUv.y);",
  "  float rnd = hash12(tileId);",
  "  vec3 V = vec3(0.0, 0.0, 1.0);",
  "  vec3 L1 = normalize(vec3(cos(u_time * 0.85), 0.65, sin(u_time * 0.85) + 0.7));",
  "  vec3 L2 = normalize(vec3(-0.72, sin(u_time * 0.65) * 0.55, 0.75));",
  "  vec3 L3 = normalize(vec3(0.60, -0.52, 0.78));",
  "  vec3 L4 = normalize(vec3(-0.35, 0.75, 0.82));",
  "  float s1 = pow(max(dot(reflect(-L1, Nf), V), 0.0), 18.0);",
  "  float s2 = pow(max(dot(reflect(-L2, Nf), V), 0.0), 16.0);",
  "  float s3 = pow(max(dot(reflect(-L3, Nf), V), 0.0), 14.0);",
  "  float s4 = pow(max(dot(reflect(-L4, Nf), V), 0.0), 28.0);",
  "  vec3 baseMirror = mix(vec3(0.11, 0.13, 0.18), vec3(0.68, 0.72, 0.80), u_white) * (0.68 + 0.32 * rnd);",
  "  vec3 glint = s1 * vec3(1.0, 0.22, 0.88) * 1.45 + s2 * vec3(0.10, 0.96, 1.0) * 1.35 + s3 * vec3(1.0, 0.84, 0.28) * 1.20 + s4 * vec3(1.0) * 1.35;",
  "  float sparkle = pow(max(max(s1, s2), max(s3, s4)), 2.5);",
  "  vec3 col = baseMirror * (0.48 + 0.52 * max(Nf.z, 0.0)) + glint + vec3(1.0) * sparkle * 0.95;",
  "  col *= mix(0.18, 1.0, grout);",
  "  col += vec3(0.75, 0.86, 1.0) * pow(1.0 - N.z, 4.0) * 0.38;",
  "  float eyeMask = evalPreviewEyes(sp);",
  "  col = mix(col, mix(vec3(0.98, 0.99, 1.0), vec3(0.055, 0.055, 0.06), u_white), eyeMask);",
  "  return vec4(col, mask);",
  "}",
  "// 5. TOON: Crisp studio cel-shaded anime/illustration sphere with razor uniform ink outline",
  "vec4 renderToon(vec2 p, float R) {",
  "  float r = length(p);",
  "  float aa = 0.010;",
  "  float outlineW = 0.038;",
  "  float outerMask = 1.0 - smoothstep(R + outlineW - aa, R + outlineW + aa, r);",
  "  if (outerMask <= 0.001) return vec4(0.0);",
  "  float innerMask = 1.0 - smoothstep(R - aa, R + aa, r);",
  "  vec3 inkCol = mix(vec3(0.92, 0.94, 0.98), vec3(0.055, 0.055, 0.06), u_white);",
  "  vec3 col = inkCol;",
  "  if (innerMask > 0.001) {",
  "    vec2 sp = p / max(R, 1e-4);",
  "    float z = sqrt(max(0.0, 1.0 - dot(sp, sp)));",
  "    vec3 N = normalize(vec3(sp, z));",
  "    vec3 L = normalize(vec3(-0.46, 0.58, 0.72));",
  "    float ndl = dot(N, L);",
  "    // Crisp hard-edged 2-tone cel terminator + subtle rim bounce",
  "    float cel = smoothstep(0.18, 0.21, ndl);",
  "    float rimBounce = smoothstep(0.68, 0.74, 1.0 - N.z) * smoothstep(-0.1, -0.5, sp.y) * 0.45;",
  "    vec3 cW = mix(vec3(0.80, 0.85, 0.93), vec3(1.0, 1.0, 1.0), cel) + vec3(0.08, 0.10, 0.12) * rimBounce;",
  "    vec3 cB = mix(vec3(0.04, 0.045, 0.07), vec3(0.15, 0.17, 0.24), cel) + vec3(0.20, 0.24, 0.34) * rimBounce;",
  "    vec3 body = mix(cB, cW, u_white);",
  "    // Crisp tilted pill specular highlight (upper-left)",
  "    vec2 hp = rot2(0.55) * (sp - vec2(-0.40, 0.42));",
  "    float specPill = 1.0 - smoothstep(0.055, 0.070, sdCapsule2D(hp, vec2(-0.07, 0.0), vec2(0.07, 0.0), 0.01));",
  "    body = mix(body, vec3(1.0), specPill * mix(0.55, 0.95, u_white));",
  "    float eyeMask = evalPreviewEyes(sp);",
  "    body = mix(body, mix(vec3(0.98, 0.99, 1.0), vec3(0.055, 0.055, 0.06), u_white), eyeMask);",
  "    col = mix(inkCol, body, innerMask);",
  "  }",
  "  return vec4(col, outerMask);",
  "}",
  "// 6. PARTICLES: Dense 108-star 3D swirling point-cloud sphere with depth-sorted parallax",
  "vec4 renderParticles(vec2 p, float R) {",
  "  float r = length(p);",
  "  vec4 outCol = vec4(0.0);",
  "  float coreR = R * 0.88;",
  "  float coreMask = 1.0 - smoothstep(coreR - 0.03, coreR + 0.03, r);",
  "  if (coreMask > 0.001) {",
  "    vec2 sp = p / max(coreR, 1e-4);",
  "    float z = sqrt(max(0.0, 1.0 - dot(sp, sp)));",
  "    vec3 coreCol = mix(vec3(0.05, 0.05, 0.14), vec3(0.86, 0.92, 1.0), u_white);",
  "    outCol = vec4(coreCol, coreMask * mix(0.38, 0.48, u_white) * (0.45 + 0.55 * z));",
  "  }",
  "  vec3 accRgb = vec3(0.0);",
  "  float accA = 0.0;",
  "  const int COUNT = 108;",
  "  float golden = 2.39996323;",
  "  for (int i = 0; i < COUNT; i++) {",
  "    float fi = float(i);",
  "    float t = (fi + 0.5) / float(COUNT);",
  "    float y0 = 1.0 - 2.0 * t;",
  "    float rad = sqrt(max(0.0, 1.0 - y0 * y0));",
  "    float speed = 0.45 + 0.55 * fract(fi * 0.37);",
  "    float theta = golden * fi + u_time * speed * (mod(fi, 2.0) < 0.5 ? 1.0 : -0.75) + u_rot.y;",
  "    float shell = R * (0.78 + 0.25 * sin(u_time * 1.2 + fi * 1.7));",
  "    vec3 pos = vec3(cos(theta) * rad, y0, sin(theta) * rad) * shell;",
  "    pos.yz = rot2(0.26 * sin(u_time * 0.5) + u_rot.x * 0.5) * pos.yz;",
  "    float depth = smoothstep(-R, R, pos.z);",
  "    float d = length(p - pos.xy);",
  "    float starCore = exp(-pow(d / mix(0.010, 0.020, depth), 2.0));",
  "    float starHalo = exp(-pow(d / mix(0.022, 0.042, depth), 2.0)) * 0.55;",
  "    float huePick = fract(fi * 0.19 + u_time * 0.04);",
  "    vec3 pColDark = huePick < 0.33 ? vec3(0.14, 0.92, 1.0) : (huePick < 0.66 ? vec3(0.58, 0.34, 1.0) : vec3(1.0, 0.26, 0.84));",
  "    vec3 pCol = mix(pColDark, mix(vec3(0.32, 0.58, 1.0), vec3(0.92, 0.96, 1.0), huePick), u_white);",
  "    float w = (starCore + starHalo) * mix(0.28, 1.0, depth);",
  "    accRgb += mix(pCol, vec3(1.0), starCore * 0.65) * w;",
  "    accA = max(accA, clamp(w * 0.95, 0.0, 1.0));",
  "  }",
  "  if (accA > 0.001) {",
  "    outCol = over(vec4(min(accRgb / max(accA, 0.35), vec3(1.25)), clamp(accA, 0.0, 1.0)), outCol);",
  "  }",
  "  if (r < coreR) {",
  "    float eyeMask = evalPreviewEyes(p / max(coreR, 1e-4));",
  "    if (eyeMask > 0.001) {",
  "      outCol = over(vec4(mix(vec3(0.98, 0.99, 1.0), vec3(0.055, 0.055, 0.06), u_white), eyeMask), outCol);",
  "    }",
  "  }",
  "  return outCol;",
  "}",
  "// 7. PLANET: Rich 3D Saturn orb with cast ring shadow, multi-band ring & shaded 3D moon",
  "vec4 renderPlanet(vec2 p, float R) {",
  "  float pR = R * 0.86;",
  "  float aa = 0.010;",
  "  vec3 ringN = normalize(vec3(-0.22, 0.88, 0.42));",
  "  float ringZ = -(p.x * ringN.x + p.y * ringN.y) / ringN.z;",
  "  float ringRad = length(vec3(p.x, p.y, ringZ));",
  "  float rIn = pR * 1.20; float rOut = pR * 1.74;",
  "  float ringMask = smoothstep(rIn - 0.02, rIn + 0.02, ringRad) * (1.0 - smoothstep(rOut - 0.02, rOut + 0.02, ringRad));",
  "  float ringBands = 0.68 + 0.32 * sin(ringRad * 54.0 - u_time * 1.2);",
  "  float cassini = 1.0 - 0.78 * exp(-pow((ringRad - pR * 1.50) / 0.022, 2.0));",
  "  float tRing = (ringRad - rIn) / max(rOut - rIn, 1e-4);",
  "  vec3 ringColDark = mix(vec3(0.28, 0.86, 1.0), vec3(0.68, 0.54, 1.0), tRing);",
  "  vec3 ringColWhite = mix(vec3(0.96, 0.90, 0.78), vec3(0.76, 0.86, 0.98), tRing);",
  "  vec4 ringRgba = vec4(mix(ringColDark, ringColWhite, u_white) * ringBands * cassini, ringMask * 0.90);",
  "  float moonAng = u_time * 1.25;",
  "  vec3 moonCenter = vec3(cos(moonAng) * pR * 1.56, sin(moonAng) * pR * 0.48 + 0.12, sin(moonAng) * pR * 1.12);",
  "  moonCenter.xy = rot2(0.24) * moonCenter.xy;",
  "  float moonR = pR * 0.18;",
  "  float moonMask = 1.0 - smoothstep(moonR - aa, moonR + aa, length(p - moonCenter.xy));",
  "  vec4 moonRgba = vec4(0.0);",
  "  if (moonMask > 0.001) {",
  "    vec2 mp = (p - moonCenter.xy) / moonR;",
  "    vec3 mN = normalize(vec3(mp, sqrt(max(0.0, 1.0 - dot(mp, mp)))));",
  "    float mDiff = max(dot(mN, normalize(vec3(-0.5, 0.6, 0.7))), 0.10);",
  "    vec3 mCol = mix(vec3(0.74, 0.94, 1.0), vec3(1.0, 0.82, 0.50), u_white) * (0.35 + 0.80 * mDiff);",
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
  "    // Soft shadow cast by the tilted ring onto the planet surface",
  "    vec3 P3 = vec3(p, z * pR);",
  "    float tShadow = -dot(P3, ringN) / max(dot(L, ringN), 0.1);",
  "    vec3 shadowHit = P3 + L * tShadow;",
  "    float sRad = length(shadowHit);",
  "    float ringShadow = (tShadow > 0.0 && sRad > rIn && sRad < rOut) ? 0.58 : 1.0;",
  "    float band = 0.5 + 0.5 * sin((sp.y * 1.15 + sp.x * 0.22) * 14.0 + sin(sp.x * 4.0 + u_time * 0.35 + u_rot.y) * 0.5);",
  "    vec3 pDark = mix(vec3(0.07, 0.09, 0.18), vec3(0.18, 0.26, 0.44), band);",
  "    vec3 pWhite = mix(vec3(0.96, 0.91, 0.83), vec3(0.84, 0.73, 0.58), band * 0.62);",
  "    vec3 atmo = mix(vec3(0.28, 0.86, 1.0), vec3(1.0, 0.94, 0.84), u_white);",
  "    vec3 col = mix(pDark, pWhite, u_white) * (0.32 + 0.72 * diff * ringShadow) + atmo * fresnel * 0.65;",
  "    float eyeMask = evalPreviewEyes(sp);",
  "    col = mix(col, mix(vec3(0.98, 0.99, 1.0), vec3(0.055, 0.055, 0.06), u_white), eyeMask);",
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
  "// 8. GHOST: Sculpted 3D pleated phantom cloth sheet with animated wavy scalloped hem",
  "vec4 renderGhost(vec2 p, float R) {",
  "  float gR = R * 0.98;",
  "  float aa = 0.011;",
  "  float sway = sin(u_time * 2.2 + p.y * 2.0) * 0.024 * smoothstep(0.1, -gR, p.y);",
  "  vec2 gp = p + vec2(sway, 0.0);",
  "  float domeY = gp.y - 0.06;",
  "  float widthAtY = gR * 0.94 * (1.0 + 0.14 * smoothstep(0.06, -gR, gp.y));",
  "  float dTop = length(vec2(gp.x, max(domeY, 0.0))) - gR * 0.94;",
  "  float dSides = abs(gp.x) - widthAtY;",
  "  float wave = 0.064 * sin(gp.x * 13.5 + u_time * 3.4) + 0.022 * cos(gp.x * 22.0 - u_time * 2.2);",
  "  float bottomY = -gR * 0.90 + wave;",
  "  float dBody = (domeY > 0.0) ? dTop : max(dSides, bottomY - gp.y);",
  "  float mask = 1.0 - smoothstep(-aa, aa, dBody);",
  "  if (mask <= 0.001) return vec4(0.0);",
  "  float nx = clamp(gp.x / max(widthAtY, 1e-4), -1.0, 1.0);",
  "  float ny = clamp((gp.y - 0.04) / gR, -1.0, 1.0);",
  "  float pleatAmp = smoothstep(0.18, -gR * 0.85, gp.y);",
  "  float pleat = 0.24 * cos(gp.x * 13.5 + u_time * 3.4) * pleatAmp;",
  "  float nz = sqrt(max(0.06, 1.0 - nx * nx * 0.85 - max(ny, 0.0) * max(ny, 0.0) * 0.65));",
  "  vec3 N = normalize(vec3(nx + pleat, ny * 0.68, nz));",
  "  vec3 L = normalize(vec3(-0.45, 0.68, 0.78));",
  "  float diff = max(dot(N, L), 0.0);",
  "  float fresnel = pow(1.0 - N.z, 2.4);",
  "  float spec = pow(max(dot(reflect(-L, N), vec3(0.0, 0.0, 1.0)), 0.0), 28.0) * 0.25;",
  "  vec3 ghostWhite = mix(vec3(0.76, 0.82, 0.92), vec3(0.995, 0.998, 1.0), 0.42 + 0.58 * diff) + vec3(1.0) * spec;",
  "  vec3 ghostBlack = mix(vec3(0.06, 0.08, 0.14), vec3(0.24, 0.29, 0.44), 0.30 + 0.70 * diff) + vec3(0.55, 0.68, 0.95) * spec;",
  "  vec3 col = mix(ghostBlack, ghostWhite, u_white) + mix(vec3(0.42, 0.72, 1.0), vec3(1.0), u_white) * fresnel * 0.48;",
  "  float ghostAlpha = mix(0.56, 0.94, smoothstep(bottomY - 0.02, bottomY + 0.38, gp.y)) * mix(0.86, 0.98, fresnel);",
  "  vec2 ep = (gp - vec2(0.0, 0.06)) / (gR * 0.94);",
  "  if (length(ep) < 0.96) {",
  "    float eyeMask = evalPreviewEyes(ep);",
  "    col = mix(col, mix(vec3(0.98, 0.99, 1.0), vec3(0.055, 0.055, 0.06), u_white), eyeMask);",
  "    ghostAlpha = mix(ghostAlpha, 0.98, eyeMask);",
  "  }",
  "  return vec4(col, ghostAlpha * mask);",
  "}",
  "void main() {",
  "  vec2 p = v_uv * 2.0 - 1.0;",
  "  p.y += 0.04;",
  "  // Apply exact AvatarEngine transform (translation + squash/stretch/zoom)",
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
  isWhite: boolean;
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
        "u_white",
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

    gl.clearColor(0, 0, 0, 0);
    gl.clear(gl.COLOR_BUFFER_BIT);
    gl.useProgram(prog);

    gl.bindBuffer(gl.ARRAY_BUFFER, this.buffer);
    gl.enableVertexAttribArray(this.posLoc);
    gl.vertexAttribPointer(this.posLoc, 2, gl.FLOAT, false, 0, 0);

    gl.uniform1f(this.locs.u_time, frame.time);
    gl.uniform1i(this.locs.u_mod, MOD_INDEX[frame.mod]);
    gl.uniform1f(this.locs.u_white, frame.isWhite ? 1.0 : 0.0);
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

/** Renders a single crisp static PNG preview for Settings tiles & mod chips, then tears down WebGL immediately. */
export function renderGrokBot3DSnapshot(mod: GrokBot3DMod, isWhite: boolean, size = 128): string | null {
  const key = mod + ":" + (isWhite ? "w" : "b") + ":" + size;
  if (snapshotCache.has(key)) return snapshotCache.get(key) ?? null;
  try {
    const canvas = document.createElement("canvas");
    canvas.width = size;
    canvas.height = size;
    const renderer = new GrokBot3DRenderer(canvas);
    if (!renderer.ok) {
      snapshotCache.set(key, null);
      return null;
    }
    try {
      renderer.resize(size, 1);
      renderer.draw({
        time: 1.6,
        mod,
        isWhite,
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
      const url = canvas.toDataURL("image/png");
      snapshotCache.set(key, url);
      return url;
    } finally {
      renderer.dispose();
    }
  } catch {
    snapshotCache.set(key, null);
    return null;
  }
}
