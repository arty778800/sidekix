// Zero-dependency WebGL 3D renderer for the Grok Bot 3D Studio mods.
// Uses a transparent WebGL canvas (alpha: true, premultipliedAlpha: false) with analytic +
// raymarched 3D GLSL shaders — safe on macOS WKWebView and Windows WebView2, zero external deps.
// Eye and sphere proportions match the original grok-white / grok-bot SVG exactly:
//   sphere diameter = 96 px (R = 120 in 300x300 viewBox)
//   eye center X = +/-0.3105 * R, eye center Y = +0.0583 * R
//   eye width = 0.2504 * R (er = 0.1252 * R), eye height = 0.5623 * R (eh = 0.1560 * R)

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
  neon: { label: "Neon", hint: "Cyan-magenta Fresnel rim" },
  glass: { label: "Glass", hint: "Refractive crystal orb" },
  hologram: { label: "Hologram", hint: "Scanline projection" },
  disco: { label: "Disco", hint: "Faceted mirror ball" },
  toon: { label: "Toon", hint: "Cel-shaded ink outline" },
  particles: { label: "Particles", hint: "Swirling light cloud" },
  planet: { label: "Planet", hint: "Saturn ring & moon" },
  ghost: { label: "Ghost", hint: "Billowing phantom sheet" },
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

export type GrokBot3DMood = "idle" | "listening" | "thinking" | "talking" | "happy" | "error";

const MOOD_INDEX: Record<GrokBot3DMood, number> = {
  idle: 0,
  listening: 1,
  thinking: 2,
  talking: 3,
  happy: 4,
  error: 5,
};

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
  "uniform float u_blink;",
  "uniform vec2 u_look;",
  "uniform vec2 u_squash;",
  "uniform float u_bob;",
  "uniform float u_mood;",
  "uniform float u_voice;",
  "uniform float u_error;",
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
  "// Iconic Grok Bot eyes in normalized sphere coordinates sp = p / R.",
  "// Perfectly symmetrical, upright vertical pills matching grok-white / grok-bot SVG:",
  "// cx = +/-0.3105, cy = +0.0583, er = 0.1252, eh = 0.1560.",
  "float evalEyes(vec2 sp, float happyAmt) {",
  "  if (length(sp) > 0.96) return 0.0;",
  "  vec2 f = sp - u_look * vec2(0.14, 0.09);",
  "  float voiceScale = 1.0 + u_voice * 0.07;",
  "  float listenScale = (abs(u_mood - 1.0) < 0.5) ? 1.04 : 1.0;",
  "  float er = 0.1252;",
  "  float eh = 0.1560 * voiceScale * listenScale;",
  "  float blinkY = mix(1.0, 0.08, u_blink);",
  "  vec2 lPos = f - vec2(-0.3105, 0.0583);",
  "  vec2 rPos = f - vec2(0.3105, 0.0583);",
  "  if (happyAmt > 0.01) {",
  "    lPos.y -= happyAmt * 1.15 * (lPos.x * lPos.x);",
  "    rPos.y -= happyAmt * 1.15 * (rPos.x * rPos.x);",
  "    eh *= mix(1.0, 0.55, happyAmt);",
  "  }",
  "  // Symmetric vertical blink squash keeping horizontal width crisp",
  "  lPos.y /= blinkY;",
  "  rPos.y /= blinkY;",
  "  float dL = sdCapsule2D(lPos, vec2(0.0, -eh), vec2(0.0, eh), er);",
  "  float dR = sdCapsule2D(rPos, vec2(0.0, -eh), vec2(0.0, eh), er);",
  "  float aa = 0.012 / blinkY;",
  "  return 1.0 - smoothstep(-aa * 0.5, aa, min(dL, dR));",
  "}",
  "vec4 over(vec4 src, vec4 dst) {",
  "  float a = src.a + dst.a * (1.0 - src.a);",
  "  if (a < 1e-5) return vec4(0.0);",
  "  vec3 c = (src.rgb * src.a + dst.rgb * dst.a * (1.0 - src.a)) / a;",
  "  return vec4(c, a);",
  "}",
  "vec4 renderNeon(vec2 p, float R, float happyAmt) {",
  "  float r = length(p);",
  "  float aa = 0.012;",
  "  float mask = 1.0 - smoothstep(R - aa, R + aa, r);",
  "  float ringDist = abs(r - R);",
  "  float angle = atan(p.y, p.x);",
  "  float gradT = 0.5 + 0.5 * sin(angle - u_time * 0.85 + 0.8);",
  "  vec3 magenta = vec3(1.0, 0.16, 0.78);",
  "  vec3 cyan = vec3(0.06, 0.95, 1.0);",
  "  vec3 ringCol = mix(cyan, magenta, gradT);",
  "  float outerRing = exp(-pow(ringDist / 0.030, 2.0)) * 0.92 + exp(-pow(ringDist / 0.012, 2.0)) * 0.65;",
  "  outerRing *= smoothstep(R + 0.10, R + 0.015, r);",
  "  vec4 outCol = vec4(ringCol * 1.12, clamp(outerRing * 0.92, 0.0, 1.0));",
  "  if (mask > 0.001) {",
  "    vec2 sp = p / max(R, 1e-4);",
  "    float z = sqrt(max(0.0, 1.0 - dot(sp, sp)));",
  "    vec3 N = normalize(vec3(sp, z));",
  "    float fresnel = pow(1.0 - N.z, 2.5);",
  "    vec3 L = normalize(vec3(-0.42, 0.62, 0.82));",
  "    float diff = max(dot(N, L), 0.0);",
  "    float spec = pow(max(dot(reflect(-L, N), vec3(0.0, 0.0, 1.0)), 0.0), 36.0);",
  "    vec3 baseDark = vec3(0.035, 0.04, 0.065);",
  "    vec3 baseWhite = vec3(0.95, 0.96, 0.985);",
  "    vec3 base = mix(baseDark, baseWhite, u_white);",
  "    vec3 col = base * mix(0.55 + 0.45 * diff, 0.82 + 0.18 * diff, u_white) + spec * mix(vec3(0.45), vec3(0.95), u_white) * 0.35;",
  "    col += ringCol * (fresnel * 1.30 + pow(1.0 - N.z, 6.0) * 0.75);",
  "    float eyeMask = evalEyes(sp, happyAmt);",
  "    vec3 eyeCol = mix(vec3(0.98, 0.99, 1.0), vec3(0.055, 0.055, 0.06), u_white);",
  "    col = mix(col, eyeCol, eyeMask);",
  "    outCol = over(vec4(col, mask), outCol);",
  "  }",
  "  return outCol;",
  "}",
  "vec4 renderGlass(vec2 p, float R, float happyAmt) {",
  "  float r = length(p);",
  "  float aa = 0.012;",
  "  float mask = 1.0 - smoothstep(R - aa, R + aa, r);",
  "  if (mask <= 0.001) return vec4(0.0);",
  "  vec2 sp = p / max(R, 1e-4);",
  "  float z = sqrt(max(0.0, 1.0 - dot(sp, sp)));",
  "  vec3 N = normalize(vec3(sp, z));",
  "  float fresnel = pow(1.0 - N.z, 2.8);",
  "  vec2 refr = sp * (0.72 + 0.28 * N.z);",
  "  float caustic = 0.5 + 0.5 * sin(refr.x * 5.0 + u_time * 1.1) * cos(refr.y * 4.6 - u_time * 0.85);",
  "  float bottomGlow = smoothstep(-0.2, -0.85, sp.y) * (1.0 - fresnel * 0.4);",
  "  vec3 tintWhite = mix(vec3(0.95, 0.97, 1.0), vec3(1.0, 0.90, 0.72), bottomGlow * 0.45 + caustic * 0.14);",
  "  vec3 tintBlack = mix(vec3(0.08, 0.12, 0.20), vec3(0.26, 0.50, 0.88), bottomGlow * 0.55 + caustic * 0.25);",
  "  vec3 body = mix(tintBlack, tintWhite, u_white);",
  "  vec3 disp = vec3(pow(1.0 - N.z, 2.2), pow(1.0 - N.z, 2.8), pow(1.0 - N.z, 3.6));",
  "  vec3 rimCol = mix(vec3(0.55, 0.86, 1.0), vec3(1.0, 0.96, 0.99), u_white) + disp * vec3(0.30, 0.12, 0.38);",
  "  vec3 L1 = normalize(vec3(-0.55, 0.65, 0.72));",
  "  vec3 L2 = normalize(vec3(0.50, -0.45, 0.75));",
  "  float spec1 = pow(max(dot(reflect(-L1, N), vec3(0.0, 0.0, 1.0)), 0.0), 42.0);",
  "  float spec2 = pow(max(dot(reflect(-L2, N), vec3(0.0, 0.0, 1.0)), 0.0), 22.0);",
  "  float softbox = smoothstep(0.18, 0.04, length((sp - vec2(-0.36, 0.38)) * vec2(1.1, 1.8))) * 0.60;",
  "  vec3 col = body + rimCol * fresnel * 0.95 + vec3(1.0) * (spec1 * 0.92 + spec2 * 0.36 + softbox);",
  "  float glassAlpha = mix(0.68, 0.97, clamp(fresnel * 1.15 + spec1 * 0.7 + softbox * 0.5, 0.0, 1.0));",
  "  float eyeMask = evalEyes(sp, happyAmt);",
  "  vec3 eyeCol = mix(vec3(0.98, 0.99, 1.0), vec3(0.055, 0.055, 0.06), u_white);",
  "  col = mix(col, eyeCol, eyeMask);",
  "  glassAlpha = mix(glassAlpha, 0.99, eyeMask);",
  "  return vec4(col, glassAlpha * mask);",
  "}",
  "vec4 renderHologram(vec2 p, float R, float happyAmt) {",
  "  float glitchCycle = fract(u_time * 0.38);",
  "  float glitchOn = step(0.92, glitchCycle);",
  "  float slice = step(0.68, hash12(vec2(floor(p.y * 14.0), floor(u_time * 18.0))));",
  "  float glitchShift = glitchOn * slice * (hash12(vec2(floor(u_time * 24.0), 3.1)) - 0.5) * 0.07;",
  "  vec2 gp = p + vec2(glitchShift, 0.0);",
  "  vec2 rp = (p - vec2(0.0, -R - 0.06)) * vec2(1.0, 3.6);",
  "  float projRing = exp(-pow((length(rp) - 0.36) / 0.07, 2.0)) * 0.52 + exp(-pow(length(rp) / 0.28, 2.0)) * 0.20;",
  "  vec3 holoCyan = mix(vec3(0.10, 0.88, 1.0), vec3(0.75, 0.97, 1.0), u_white);",
  "  vec4 outCol = vec4(holoCyan * 1.1, projRing * (0.7 + 0.3 * sin(u_time * 5.0)));",
  "  float r = length(gp);",
  "  float aa = 0.012;",
  "  float mask = 1.0 - smoothstep(R - aa, R + aa, r);",
  "  if (mask > 0.001) {",
  "    vec2 sp = gp / max(R, 1e-4);",
  "    float z = sqrt(max(0.0, 1.0 - dot(sp, sp)));",
  "    vec3 N = normalize(vec3(sp, z));",
  "    float fresnel = pow(1.0 - N.z, 2.1);",
  "    float scan = 0.64 + 0.36 * sin(gp.y * 115.0 - u_time * 7.2);",
  "    float vGrid = 0.92 + 0.08 * sin(gp.x * 70.0 + u_time * 2.0);",
  "    float sweep = exp(-pow(fract(u_time * 0.45 - gp.y * 0.45) - 0.5, 2.0) / 0.015);",
  "    vec3 coreCol = mix(vec3(0.06, 0.52, 0.72), vec3(0.62, 0.92, 0.99), u_white);",
  "    vec3 edgeCol = mix(vec3(0.28, 0.98, 1.0), vec3(0.94, 0.99, 1.0), u_white);",
  "    vec3 col = mix(coreCol, edgeCol, fresnel) * scan * vGrid + edgeCol * sweep * 0.50;",
  "    if (glitchOn * slice > 0.5) col += vec3(0.22, 0.0, 0.32);",
  "    float holoAlpha = clamp(mix(0.48, 0.95, fresnel) * (0.80 + 0.20 * scan) + sweep * 0.20, 0.0, 0.96);",
  "    float eyeMask = evalEyes(sp, happyAmt);",
  "    vec3 eyeCol = mix(vec3(0.92, 1.0, 1.0), vec3(0.04, 0.22, 0.32), u_white);",
  "    col = mix(col, eyeCol * 1.12, eyeMask);",
  "    holoAlpha = mix(holoAlpha, 0.99, eyeMask);",
  "    outCol = over(vec4(col, holoAlpha * mask), outCol);",
  "  }",
  "  return outCol;",
  "}",
  "vec4 renderDisco(vec2 p, float R, float happyAmt) {",
  "  float r = length(p);",
  "  float aa = 0.012;",
  "  float mask = 1.0 - smoothstep(R - aa, R + aa, r);",
  "  if (mask <= 0.001) return vec4(0.0);",
  "  vec2 sp = p / max(R, 1e-4);",
  "  float z = sqrt(max(0.0, 1.0 - dot(sp, sp)));",
  "  vec3 N = normalize(vec3(sp, z));",
  "  vec3 Nr = N;",
  "  Nr.xy = rot2(0.18) * Nr.xy;",
  "  Nr.xz = rot2(u_time * 0.65) * Nr.xz;",
  "  float lon = atan(Nr.x, Nr.z);",
  "  float lat = asin(clamp(Nr.y, -1.0, 1.0));",
  "  float cols = 18.0; float rows = 11.0;",
  "  float uTile = (lon / TAU + 0.5) * cols;",
  "  float vTile = (lat / PI + 0.5) * rows;",
  "  vec2 tileId = floor(vec2(uTile, vTile));",
  "  vec2 tileUv = fract(vec2(uTile, vTile));",
  "  float qLon = ((tileId.x + 0.5) / cols - 0.5) * TAU;",
  "  float qLat = ((tileId.y + 0.5) / rows - 0.5) * PI;",
  "  vec3 Nf = vec3(sin(qLon) * cos(qLat), sin(qLat), cos(qLon) * cos(qLat));",
  "  Nf.xz = rot2(-u_time * 0.65) * Nf.xz;",
  "  Nf.xy = rot2(-0.18) * Nf.xy;",
  "  Nf = normalize(Nf);",
  "  float grout = smoothstep(0.0, 0.08, tileUv.x) * smoothstep(1.0, 0.92, tileUv.x) * smoothstep(0.0, 0.09, tileUv.y) * smoothstep(1.0, 0.91, tileUv.y);",
  "  float rnd = hash12(tileId);",
  "  vec3 L1 = normalize(vec3(cos(u_time * 0.9), 0.65, sin(u_time * 0.9) + 0.6));",
  "  vec3 L2 = normalize(vec3(-0.7, sin(u_time * 0.7) * 0.5, 0.75));",
  "  vec3 L3 = normalize(vec3(0.55, -0.5, 0.75));",
  "  float s1 = pow(max(dot(reflect(-L1, Nf), vec3(0.0, 0.0, 1.0)), 0.0), 14.0);",
  "  float s2 = pow(max(dot(reflect(-L2, Nf), vec3(0.0, 0.0, 1.0)), 0.0), 12.0);",
  "  float s3 = pow(max(dot(reflect(-L3, Nf), vec3(0.0, 0.0, 1.0)), 0.0), 10.0);",
  "  vec3 baseMirror = mix(vec3(0.14, 0.16, 0.22), vec3(0.72, 0.76, 0.82), u_white) * (0.74 + 0.26 * rnd);",
  "  vec3 glint = s1 * vec3(1.0, 0.28, 0.88) * 1.35 + s2 * vec3(0.16, 0.95, 1.0) * 1.25 + s3 * vec3(1.0, 0.86, 0.35) * 1.10;",
  "  float sparkle = pow(max(s1, max(s2, s3)), 3.0);",
  "  vec3 col = baseMirror * (0.55 + 0.45 * max(Nf.z, 0.0)) + glint + vec3(1.0) * sparkle * 0.85;",
  "  col *= mix(0.30, 1.0, grout);",
  "  col += vec3(0.75, 0.85, 1.0) * pow(1.0 - N.z, 3.5) * 0.35;",
  "  float eyeMask = evalEyes(sp, happyAmt);",
  "  vec3 eyeCol = mix(vec3(0.98, 0.99, 1.0), vec3(0.055, 0.055, 0.06), u_white);",
  "  col = mix(col, eyeCol, eyeMask);",
  "  return vec4(col, mask);",
  "}",
  "vec4 renderToon(vec2 p, float R, float happyAmt) {",
  "  float r = length(p);",
  "  float aa = 0.011;",
  "  float outlineW = 0.036;",
  "  float outerMask = 1.0 - smoothstep(R + outlineW - aa, R + outlineW + aa, r);",
  "  if (outerMask <= 0.001) return vec4(0.0);",
  "  float innerMask = 1.0 - smoothstep(R - aa, R + aa, r);",
  "  vec3 inkCol = mix(vec3(0.90, 0.92, 0.97), vec3(0.055, 0.055, 0.06), u_white);",
  "  vec3 col = inkCol;",
  "  if (innerMask > 0.001) {",
  "    vec2 sp = p / max(R, 1e-4);",
  "    float z = sqrt(max(0.0, 1.0 - dot(sp, sp)));",
  "    vec3 N = normalize(vec3(sp, z));",
  "    vec3 L = normalize(vec3(-0.46, 0.60, 0.74));",
  "    float ndl = dot(N, L);",
  "    float band1 = smoothstep(0.10, 0.14, ndl);",
  "    float band2 = smoothstep(0.58, 0.62, ndl);",
  "    vec3 cW = mix(vec3(0.84, 0.87, 0.93), mix(vec3(0.96, 0.97, 0.99), vec3(1.0, 1.0, 1.0), band2), band1);",
  "    vec3 cB = mix(vec3(0.04, 0.045, 0.07), mix(vec3(0.12, 0.14, 0.19), vec3(0.24, 0.27, 0.34), band2), band1);",
  "    vec3 body = mix(cB, cW, u_white);",
  "    float specDot = smoothstep(0.14, 0.10, length((sp - vec2(-0.38, 0.42)) * vec2(1.0, 1.5)));",
  "    body = mix(body, vec3(1.0), specDot * mix(0.45, 0.85, u_white));",
  "    float eyeMask = evalEyes(sp, happyAmt);",
  "    vec3 eyeCol = mix(vec3(0.98, 0.99, 1.0), vec3(0.055, 0.055, 0.06), u_white);",
  "    body = mix(body, eyeCol, eyeMask);",
  "    col = mix(inkCol, body, innerMask);",
  "  }",
  "  return vec4(col, outerMask);",
  "}",
  "vec4 renderParticles(vec2 p, float R, float happyAmt) {",
  "  float r = length(p);",
  "  vec4 outCol = vec4(0.0);",
  "  float coreR = R * 0.88;",
  "  float coreMask = 1.0 - smoothstep(coreR - 0.04, coreR + 0.04, r);",
  "  if (coreMask > 0.001) {",
  "    vec2 sp = p / max(coreR, 1e-4);",
  "    float z = sqrt(max(0.0, 1.0 - dot(sp, sp)));",
  "    vec3 coreCol = mix(vec3(0.08, 0.07, 0.18), vec3(0.88, 0.93, 1.0), u_white);",
  "    outCol = vec4(coreCol, coreMask * mix(0.58, 0.66, u_white) * (0.55 + 0.45 * z));",
  "  }",
  "  vec3 accRgb = vec3(0.0);",
  "  float accA = 0.0;",
  "  const int COUNT = 72;",
  "  float golden = 2.39996323;",
  "  for (int i = 0; i < COUNT; i++) {",
  "    float fi = float(i);",
  "    float t = (fi + 0.5) / float(COUNT);",
  "    float y0 = 1.0 - 2.0 * t;",
  "    float rad = sqrt(max(0.0, 1.0 - y0 * y0));",
  "    float speed = 0.55 + 0.45 * fract(fi * 0.37);",
  "    float theta = golden * fi + u_time * speed * (mod(fi, 2.0) < 0.5 ? 1.0 : -0.75);",
  "    float shell = R * (0.82 + 0.24 * sin(u_time * 1.3 + fi * 1.7));",
  "    vec3 pos = vec3(cos(theta) * rad, y0, sin(theta) * rad) * shell;",
  "    pos.yz = rot2(0.26 * sin(u_time * 0.5)) * pos.yz;",
  "    float depth = smoothstep(-R, R, pos.z);",
  "    float dotSize = mix(0.022, 0.046, depth);",
  "    float glow = exp(-pow(length(p - pos.xy) / dotSize, 2.0));",
  "    float huePick = fract(fi * 0.19 + u_time * 0.05);",
  "    vec3 pColDark = huePick < 0.33 ? vec3(0.18, 0.92, 1.0) : (huePick < 0.66 ? vec3(0.68, 0.36, 1.0) : vec3(1.0, 0.30, 0.82));",
  "    vec3 pCol = mix(pColDark, mix(pColDark, vec3(1.0, 0.98, 1.0), 0.45), u_white);",
  "    float w = glow * mix(0.35, 1.0, depth);",
  "    accRgb += pCol * w;",
  "    accA = max(accA, clamp(w * 0.95, 0.0, 1.0));",
  "  }",
  "  if (accA > 0.001) {",
  "    vec3 normRgb = min(accRgb / max(accA, 0.35), vec3(1.25));",
  "    outCol = over(vec4(normRgb, clamp(accA, 0.0, 1.0)), outCol);",
  "  }",
  "  if (r < coreR) {",
  "    vec2 sp = p / max(coreR, 1e-4);",
  "    float eyeMask = evalEyes(sp, happyAmt);",
  "    if (eyeMask > 0.001) {",
  "      vec3 eyeCol = mix(vec3(0.98, 0.99, 1.0), vec3(0.055, 0.055, 0.06), u_white);",
  "      outCol = over(vec4(eyeCol, eyeMask), outCol);",
  "    }",
  "  }",
  "  return outCol;",
  "}",
  "vec4 renderPlanet(vec2 p, float R, float happyAmt) {",
  "  float pR = R * 0.86;",
  "  float aa = 0.012;",
  "  vec3 ringN = normalize(vec3(-0.22, 0.88, 0.42));",
  "  float ringZ = -(p.x * ringN.x + p.y * ringN.y) / ringN.z;",
  "  float ringRad = length(vec3(p.x, p.y, ringZ));",
  "  float rIn = pR * 1.22; float rOut = pR * 1.74;",
  "  float ringMask = smoothstep(rIn - 0.025, rIn + 0.025, ringRad) * (1.0 - smoothstep(rOut - 0.025, rOut + 0.025, ringRad));",
  "  float ringBands = 0.65 + 0.35 * sin(ringRad * 46.0 - u_time * 1.5);",
  "  float gap = 1.0 - 0.65 * exp(-pow((ringRad - pR * 1.50) / 0.028, 2.0));",
  "  float tRing = (ringRad - rIn) / max(rOut - rIn, 1e-4);",
  "  vec3 ringColDark = mix(vec3(0.32, 0.86, 1.0), vec3(0.68, 0.56, 1.0), tRing);",
  "  vec3 ringColWhite = mix(vec3(0.95, 0.90, 0.80), vec3(0.76, 0.86, 1.0), tRing);",
  "  vec4 ringRgba = vec4(mix(ringColDark, ringColWhite, u_white) * ringBands * gap, ringMask * 0.88);",
  "  float moonAng = u_time * 1.30;",
  "  vec3 moonCenter = vec3(cos(moonAng) * pR * 1.58, sin(moonAng) * pR * 0.50 + 0.14, sin(moonAng) * pR * 1.12);",
  "  moonCenter.xy = rot2(0.24) * moonCenter.xy;",
  "  float moonR = pR * 0.18;",
  "  float moonMask = 1.0 - smoothstep(moonR - aa, moonR + aa, length(p - moonCenter.xy));",
  "  vec4 moonRgba = vec4(0.0);",
  "  if (moonMask > 0.001) {",
  "    vec2 mp = (p - moonCenter.xy) / moonR;",
  "    vec3 mN = normalize(vec3(mp, sqrt(max(0.0, 1.0 - dot(mp, mp)))));",
  "    float mDiff = max(dot(mN, normalize(vec3(-0.5, 0.6, 0.7))), 0.15);",
  "    vec3 mCol = mix(vec3(0.72, 0.94, 1.0), vec3(1.0, 0.82, 0.48), u_white) * (0.45 + 0.75 * mDiff);",
  "    moonRgba = vec4(mCol, moonMask);",
  "  }",
  "  float sphereMask = 1.0 - smoothstep(pR - aa, pR + aa, length(p));",
  "  vec4 sphereRgba = vec4(0.0);",
  "  if (sphereMask > 0.001) {",
  "    vec2 sp = p / max(pR, 1e-4);",
  "    vec3 N = normalize(vec3(sp, sqrt(max(0.0, 1.0 - dot(sp, sp)))));",
  "    float diff = max(dot(N, normalize(vec3(-0.5, 0.65, 0.75))), 0.0);",
  "    float fresnel = pow(1.0 - N.z, 2.8);",
  "    float band = 0.5 + 0.5 * sin((sp.y * 1.15 + sp.x * 0.22) * 14.0 + sin(sp.x * 4.0 + u_time * 0.35) * 0.5);",
  "    vec3 pDark = mix(vec3(0.09, 0.11, 0.20), vec3(0.20, 0.28, 0.46), band);",
  "    vec3 pWhite = mix(vec3(0.96, 0.92, 0.85), vec3(0.86, 0.76, 0.62), band * 0.60);",
  "    vec3 atmo = mix(vec3(0.28, 0.84, 1.0), vec3(1.0, 0.94, 0.84), u_white);",
  "    vec3 col = mix(pDark, pWhite, u_white) * (0.42 + 0.62 * diff) + atmo * fresnel * 0.60;",
  "    float eyeMask = evalEyes(sp, happyAmt);",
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
  "vec4 renderGhost(vec2 p, float R, float happyAmt) {",
  "  float gR = R * 0.98;",
  "  float aa = 0.013;",
  "  float sway = sin(u_time * 2.2 + p.y * 2.0) * 0.025 * smoothstep(0.1, -gR, p.y);",
  "  vec2 gp = p + vec2(sway, 0.0);",
  "  float domeY = gp.y - 0.06;",
  "  float widthAtY = gR * 0.94 * (1.0 + 0.13 * smoothstep(0.06, -gR, gp.y));",
  "  float dTop = length(vec2(gp.x, max(domeY, 0.0))) - gR * 0.94;",
  "  float dSides = abs(gp.x) - widthAtY;",
  "  float wave = 0.062 * sin(gp.x * 13.5 + u_time * 3.5) + 0.022 * cos(gp.x * 22.0 - u_time * 2.3);",
  "  float bottomY = -gR * 0.90 + wave;",
  "  float dBody = (domeY > 0.0) ? dTop : max(dSides, bottomY - gp.y);",
  "  float mask = 1.0 - smoothstep(-aa, aa, dBody);",
  "  if (mask <= 0.001) return vec4(0.0);",
  "  float nx = clamp(gp.x / max(widthAtY, 1e-4), -1.0, 1.0);",
  "  float ny = clamp((gp.y - 0.04) / gR, -1.0, 1.0);",
  "  float fold = 0.13 * sin(gp.x * 13.5 + u_time * 3.5) * smoothstep(0.15, -gR * 0.85, gp.y);",
  "  float nz = sqrt(max(0.06, 1.0 - nx * nx * 0.88 - max(ny, 0.0) * max(ny, 0.0) * 0.65));",
  "  vec3 N = normalize(vec3(nx + fold, ny * 0.7, nz));",
  "  float diff = max(dot(N, normalize(vec3(-0.42, 0.68, 0.78))), 0.0);",
  "  float fresnel = pow(1.0 - N.z, 2.2);",
  "  vec3 ghostWhite = mix(vec3(0.84, 0.88, 0.95), vec3(0.995, 0.998, 1.0), 0.50 + 0.50 * diff);",
  "  vec3 ghostBlack = mix(vec3(0.07, 0.09, 0.15), vec3(0.22, 0.26, 0.38), 0.35 + 0.65 * diff);",
  "  vec3 col = mix(ghostBlack, ghostWhite, u_white) + mix(vec3(0.45, 0.68, 1.0), vec3(1.0), u_white) * fresnel * 0.40;",
  "  float ghostAlpha = mix(0.64, 0.95, smoothstep(bottomY - 0.02, bottomY + 0.34, gp.y)) * mix(0.88, 0.98, fresnel);",
  "  vec2 ep = (gp - vec2(0.0, 0.06)) / (gR * 0.94);",
  "  if (length(ep) < 0.96) {",
  "    float eyeMask = evalEyes(ep, happyAmt);",
  "    col = mix(col, mix(vec3(0.98, 0.99, 1.0), vec3(0.055, 0.055, 0.06), u_white), eyeMask);",
  "    ghostAlpha = mix(ghostAlpha, 0.99, eyeMask);",
  "  }",
  "  return vec4(col, ghostAlpha * mask);",
  "}",
  "void main() {",
  "  vec2 p = v_uv * 2.0 - 1.0;",
  "  p.y += 0.04;",
  "  p.y -= u_bob;",
  "  vec2 pivot = vec2(0.0, -0.6154);",
  "  p = (p - pivot) / max(u_squash, vec2(0.5)) + pivot;",
  "  float R = 0.6154;",
  "  float happyAmt = (abs(u_mood - 4.0) < 0.5) ? 1.0 : 0.0;",
  "  vec4 res = vec4(0.0);",
  "  if (u_mod == 1) res = renderNeon(p, R, happyAmt);",
  "  else if (u_mod == 2) res = renderGlass(p, R, happyAmt);",
  "  else if (u_mod == 3) res = renderHologram(p, R, happyAmt);",
  "  else if (u_mod == 4) res = renderDisco(p, R, happyAmt);",
  "  else if (u_mod == 5) res = renderToon(p, R, happyAmt);",
  "  else if (u_mod == 6) res = renderParticles(p, R, happyAmt);",
  "  else if (u_mod == 7) res = renderPlanet(p, R, happyAmt);",
  "  else if (u_mod == 8) res = renderGhost(p, R, happyAmt);",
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
  mood: GrokBot3DMood;
  voice: number;
  error: number;
  blink: number;
  lookX: number;
  lookY: number;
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
        "u_blink",
        "u_look",
        "u_squash",
        "u_bob",
        "u_mood",
        "u_voice",
        "u_error",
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

    const t = frame.time;
    const moodIdx = MOOD_INDEX[frame.mood];

    // Grounded, clean motion matching the calm silhouette of Default Grok Bot
    let bob = Math.sin(t * 2.0) * 0.016;
    let sx = 1.0;
    let sy = 1.0;

    if (frame.mod === "glass") {
      const b = Math.abs(Math.sin(t * 2.2));
      bob = b * 0.030;
      const sq = Math.cos(t * 4.4) * 0.014;
      sx = 1.0 - sq;
      sy = 1.0 + sq;
    } else if (frame.mod === "toon") {
      const b = Math.max(0, Math.sin(t * 2.6));
      bob = b * 0.032;
      const sq = Math.cos(t * 2.6) * 0.018;
      sx = 1.0 - sq;
      sy = 1.0 + sq;
    } else if (frame.mod === "ghost") {
      bob = Math.sin(t * 1.8) * 0.036 + 0.012;
    }

    if (frame.mood === "listening") {
      bob += 0.018 + Math.sin(t * 3.4) * 0.010;
      sx *= 1.015;
      sy *= 1.015;
    } else if (frame.mood === "thinking") {
      bob += Math.sin(t * 2.6) * 0.020;
    } else if (frame.mood === "talking") {
      const v = frame.voice;
      bob += v * 0.042 + Math.sin(t * 7.0) * 0.010;
      sx *= 1.0 + v * 0.025;
      sy *= 1.0 - v * 0.020 + 0.015;
    } else if (frame.mood === "happy") {
      const hop = Math.abs(Math.sin(t * 6.0));
      bob += hop * 0.065;
      sx *= 1.0 - hop * 0.03;
      sy *= 1.0 + hop * 0.04;
    } else if (frame.mood === "error") {
      bob -= 0.012;
    }

    gl.clearColor(0, 0, 0, 0);
    gl.clear(gl.COLOR_BUFFER_BIT);
    gl.useProgram(prog);

    gl.bindBuffer(gl.ARRAY_BUFFER, this.buffer);
    gl.enableVertexAttribArray(this.posLoc);
    gl.vertexAttribPointer(this.posLoc, 2, gl.FLOAT, false, 0, 0);

    gl.uniform1f(this.locs.u_time, t);
    gl.uniform1i(this.locs.u_mod, MOD_INDEX[frame.mod]);
    gl.uniform1f(this.locs.u_white, frame.isWhite ? 1.0 : 0.0);
    gl.uniform1f(this.locs.u_blink, frame.blink);
    gl.uniform2f(this.locs.u_look, frame.lookX, frame.lookY);
    gl.uniform2f(this.locs.u_squash, sx, sy);
    gl.uniform1f(this.locs.u_bob, bob);
    gl.uniform1f(this.locs.u_mood, moodIdx);
    gl.uniform1f(this.locs.u_voice, frame.voice);
    gl.uniform1f(this.locs.u_error, frame.error);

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
        mood: "idle",
        voice: 0,
        error: 0,
        blink: 0,
        lookX: 0.0,
        lookY: 0.0,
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
