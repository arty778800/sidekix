// Volumetric Recon-style plasma/fire GLSL shaders (WebGL2 & WebGL1 compatible).
// Inspired by @shiv_visual's WebGPU fluid fire sphere & Halo 3 Recon flaming helmet:
// electric-blue corona hugging the mascot silhouette -> hot magenta/coral mid-band
// -> solar orange/gold -> white-hot incandescent core wisps + drifting ember sparks.

export const RECON_FLAME_VERT = `
attribute vec2 aPos;
varying vec2 vUv;
void main() {
  vUv = aPos * 0.5 + 0.5;
  gl_Position = vec4(aPos, 0.0, 1.0);
}
`;

export const RECON_FLAME_FRAG = `
precision highp float;

varying vec2 vUv;

uniform float uTime;
uniform vec2 uCenter;     // mascot sphere center in UV (0..1, Y-up)
uniform float uRadius;    // mascot sphere radius in UV
uniform vec2 uTrail;      // unit/scaled flow vector in GL Y-up space (idle ~ (0, 1))
uniform float uIntensity; // user intensity (0.5..1.4)
uniform float uVoice;     // 0..1 live voice level
uniform float uMood;      // 0=idle, 1=thinking, 2=talking, 3=listening, 4=error
uniform float uStyle;     // 0=recon, 1=solar, 2=plasma
uniform float uLayer;     // 0.0=back volumetric plume, 1.0=delicate front rim wrap

// ---- Compact 3D Simplex Noise (Ashima / Gustavson) ----
vec3 mod289(vec3 x) { return x - floor(x * (1.0 / 289.0)) * 289.0; }
vec4 mod289(vec4 x) { return x - floor(x * (1.0 / 289.0)) * 289.0; }
vec4 permute(vec4 x) { return mod289(((x * 34.0) + 1.0) * x); }
vec4 taylorInvSqrt(vec4 r) { return 1.79284291400159 - 0.85373472095314 * r; }

float snoise(vec3 v) {
  const vec2 C = vec2(1.0 / 6.0, 1.0 / 3.0);
  const vec4 D = vec4(0.0, 0.5, 1.0, 2.0);
  vec3 i  = floor(v + dot(v, C.yyy));
  vec3 x0 = v - i + dot(i, C.xxx);
  vec3 g = step(x0.yzx, x0.xyz);
  vec3 l = 1.0 - g;
  vec3 i1 = min(g.xyz, l.zxy);
  vec3 i2 = max(g.xyz, l.zxy);
  vec3 x1 = x0 - i1 + C.xxx;
  vec3 x2 = x0 - i2 + C.yyy;
  vec3 x3 = x0 - D.yyy;
  i = mod289(i);
  vec4 p = permute(permute(permute(
             i.z + vec4(0.0, i1.z, i2.z, 1.0))
           + i.y + vec4(0.0, i1.y, i2.y, 1.0))
           + i.x + vec4(0.0, i1.x, i2.x, 1.0));
  float n_ = 0.142857142857;
  vec3 ns = n_ * D.wyz - D.xzx;
  vec4 j = p - 49.0 * floor(p * ns.z * ns.z);
  vec4 x_ = floor(j * ns.z);
  vec4 y_ = floor(j - 7.0 * x_);
  vec4 x = x_ * ns.x + ns.yyyy;
  vec4 y = y_ * ns.x + ns.yyyy;
  vec4 h = 1.0 - abs(x) - abs(y);
  vec4 b0 = vec4(x.xy, y.xy);
  vec4 b1 = vec4(x.zw, y.zw);
  vec4 s0 = floor(b0) * 2.0 + 1.0;
  vec4 s1 = floor(b1) * 2.0 + 1.0;
  vec4 sh = -step(h, vec4(0.0));
  vec4 a0 = b0.xzyw + s0.xzyw * sh.xxyy;
  vec4 a1 = b1.xzyw + s1.xzyw * sh.zzww;
  vec3 p0 = vec3(a0.xy, h.x);
  vec3 p1 = vec3(a0.zw, h.y);
  vec3 p2 = vec3(a1.xy, h.z);
  vec3 p3 = vec3(a1.zw, h.w);
  vec4 norm = taylorInvSqrt(vec4(dot(p0, p0), dot(p1, p1), dot(p2, p2), dot(p3, p3)));
  p0 *= norm.x; p1 *= norm.y; p2 *= norm.z; p3 *= norm.w;
  vec4 m = max(0.6 - vec4(dot(x0, x0), dot(x1, x1), dot(x2, x2), dot(x3, x3)), 0.0);
  m = m * m;
  return 42.0 * dot(m * m, vec4(dot(p0, x0), dot(p1, x1), dot(p2, x2), dot(p3, x3)));
}

// 4-octave smooth FBM for silky fluid gas (never harsh static)
float fbm(vec3 p) {
  float f = 0.0;
  float amp = 0.52;
  for (int i = 0; i < 4; i++) {
    f += amp * snoise(p);
    p = p * 2.03 + vec3(13.7, -7.3, 5.1);
    amp *= 0.48;
  }
  return f;
}

// Curl-like 2D swirl perturbation from 3D noise gradient difference
vec2 swirl(vec3 p) {
  float e = 0.14;
  float n1 = snoise(p + vec3(0.0, e, 0.0));
  float n2 = snoise(p - vec3(0.0, e, 0.0));
  float n3 = snoise(p + vec3(e, 0.0, 0.0));
  float n4 = snoise(p - vec3(e, 0.0, 0.0));
  return vec2(n1 - n2, -(n3 - n4)) / (2.0 * e);
}

// Hash for procedural rising embers
float hash21(vec2 p) {
  p = fract(p * vec2(123.34, 456.21));
  p += dot(p, p + 45.32);
  return fract(p.x * p.y);
}

// High-energy color ramp matching @shiv_visual's WebGPU fire & Halo 3 Recon
vec3 flamePalette(float heat, float coronaBias) {
  // Error mood subtly shifts toward crimson
  float err = step(3.5, uMood);

  vec3 col;
  if (uStyle > 1.5) {
    // Plasma: indigo -> electric cyan -> neon violet -> ice white
    vec3 c0 = vec3(0.18, 0.28, 0.98);
    vec3 c1 = vec3(0.14, 0.80, 1.00);
    vec3 c2 = vec3(0.76, 0.30, 1.00);
    vec3 c3 = vec3(0.95, 0.98, 1.00);
    col = mix(c0, c1, smoothstep(0.02, 0.35, heat));
    col = mix(col, c2, smoothstep(0.30, 0.68, heat));
    col = mix(col, c3, smoothstep(0.68, 0.96, heat));
  } else if (uStyle > 0.5) {
    // Solar: deep crimson -> blazing orange -> molten gold -> white-hot
    vec3 c0 = vec3(0.75, 0.10, 0.06);
    vec3 c1 = vec3(1.00, 0.38, 0.06);
    vec3 c2 = vec3(1.00, 0.78, 0.18);
    vec3 c3 = vec3(1.00, 0.98, 0.88);
    col = mix(c0, c1, smoothstep(0.04, 0.36, heat));
    col = mix(col, c2, smoothstep(0.34, 0.70, heat));
    col = mix(col, c3, smoothstep(0.70, 0.95, heat));
  } else {
    // Recon (default — @shiv_visual palette):
    // Electric sky/cobalt blue corona -> hot magenta/coral pink -> vivid orange-gold -> white-hot core
    vec3 blueOuter  = vec3(0.24, 0.52, 1.00);
    vec3 blueBright = vec3(0.42, 0.74, 1.00);
    vec3 magenta    = vec3(0.96, 0.32, 0.58);
    vec3 coral      = vec3(1.00, 0.48, 0.30);
    vec3 gold       = vec3(1.00, 0.76, 0.32);
    vec3 whiteHot   = vec3(1.00, 0.97, 0.86);

    col = mix(blueOuter, blueBright, smoothstep(0.0, 0.22, heat));
    col = mix(col, magenta, smoothstep(0.18, 0.46, heat));
    col = mix(col, coral, smoothstep(0.42, 0.64, heat));
    col = mix(col, gold, smoothstep(0.60, 0.82, heat));
    col = mix(col, whiteHot, smoothstep(0.80, 0.98, heat));
    // Electric-blue silhouette corona fringe right around the base/outer wisps
    col = mix(col, blueBright, clamp(coronaBias * 0.85, 0.0, 0.85));
  }

  if (err > 0.5) {
    col = mix(col, vec3(1.0, 0.18, 0.24), 0.55);
  }
  return col;
}

void main() {
  // Normalized coordinates relative to mascot sphere center (radius = 1.0)
  vec2 d = (vUv - uCenter) / max(uRadius, 0.001);
  float r = length(d);

  // Soft canvas boundary mask: guarantees alpha = 0 well inside 192x192 bounds (ZERO box clipping!)
  vec2 boxUv = (vUv - 0.5) * 2.0;
  float edgeMask = smoothstep(0.98, 0.58, length(boxUv));
  if (edgeMask <= 0.001) {
    gl_FragColor = vec4(0.0);
    return;
  }

  // Orthonormal basis aligned with directional trail vector (flowDir = where flames billow)
  float trailLen = length(uTrail);
  vec2 flowDir = trailLen > 0.001 ? (uTrail / trailLen) : vec2(0.0, 1.0);
  vec2 sideDir = vec2(-flowDir.y, flowDir.x);

  float along = dot(d, flowDir);   // > 0 downstream in flame plume, < 0 upstream
  float across = dot(d, sideDir);  // perpendicular to plume axis

  // Mood speed & flare boost
  float speed = 1.55 + (uMood > 0.5 && uMood < 1.5 ? 0.55 : 0.0) + uVoice * 0.65;
  float t = uTime * speed;
  float energy = uIntensity * (1.0 + uVoice * 0.24 + (uMood > 2.5 && uMood < 3.5 ? 0.12 : 0.0));

  // ---- FRONT LAYER: delicate wrapping electric-blue corona + lapping outer wisps ----
  if (uLayer > 0.5) {
    // Strictly keep the mascot face & eyes crystal-clear; only wrap outer silhouette rim
    float rimBand = smoothstep(0.84, 1.01, r) * (1.0 - smoothstep(1.03, 1.32, r));
    if (rimBand <= 0.001) {
      gl_FragColor = vec4(0.0);
      return;
    }
    vec3 q = vec3(across * 1.45, along * 1.25 - t * 0.95, t * 0.35);
    vec2 c = swirl(q * 0.9);
    float n = fbm(q + vec3(c * 0.22, 0.0)) * 0.5 + 0.5;

    // Slightly richer on downstream (crown/trailing) half, subtle electric-blue on upstream rim
    float crownBias = smoothstep(-0.6, 0.85, along);
    float wisp = rimBand * (0.28 + 0.55 * n * (0.45 + 0.55 * crownBias));
    float heat = clamp(0.10 + 0.42 * crownBias * n, 0.0, 0.72);
    float coronaBias = clamp(1.0 - crownBias * 0.65, 0.25, 1.0);
    vec3 col = flamePalette(heat, coronaBias);

    float alpha = clamp(wisp * 0.46 * energy * edgeMask, 0.0, 0.55);
    gl_FragColor = vec4(col * alpha, alpha);
    return;
  }

  // ---- BACK LAYER: full volumetric fluid fire plume + electric-blue aura + embers ----
  // 4-slice volumetric accumulation for silky depth & billowing fluid tongues
  float accDensity = 0.0;
  float accHeat = 0.0;
  float accCorona = 0.0;

  // Plume elongation scales gently with movement trail length
  float plumeReach = 1.75 + clamp(trailLen - 1.0, 0.0, 1.2) * 0.45;

  for (int i = 0; i < 4; i++) {
    float fi = float(i) / 3.0; // 0..1
    float zSlice = (fi - 0.5) * 0.65;

    // Downstream taper: flame narrows organically as it rises & pinches into sharp tongues
    float down = max(along + 0.25, 0.0);
    float taper = 1.0 + down * 0.36;
    vec2 flowCoord = vec2(across * taper, along * (1.0 / plumeReach));

    // Multi-stage curl + domain-warped FBM advection
    vec3 p3 = vec3(flowCoord * (1.35 + fi * 0.22), t * 0.26 + zSlice);
    p3.y -= t * (0.62 + fi * 0.14);

    vec2 curlVec = swirl(p3 * 0.85 + vec3(0.0, -t * 0.25, fi * 1.7));
    float warp = fbm(p3 + vec3(curlVec * 0.28, 0.0));
    float n = fbm(p3 * 1.18 + vec3(curlVec * 0.36 + warp * 0.42, warp * 0.25));
    float n01 = clamp(n * 0.5 + 0.5, 0.0, 1.0);

    // Distance field of the billowing flame envelope around the sphere (r=1)
    // Stretched smoothly downstream along flowDir
    float stretch = along > 0.0 ? (1.0 / (1.0 + 0.48 * plumeReach)) : 1.0;
    vec2 envPos = vec2(across * (1.0 + max(along, 0.0) * 0.26), along * stretch);
    float envR = length(envPos);

    // Sculpted tongues: higher turbulence breaks the outer boundary into licking flame tips
    float tonguePerturb = (n01 - 0.38) * (0.55 + 0.42 * smoothstep(0.0, 1.4, down));
    float flameShape = 1.0 - smoothstep(0.72, 1.52, envR - tonguePerturb);

    // Soft electric-blue plasma aura hugging the entire sphere (even upstream side!)
    float baseAura = exp(-pow(max(r - 0.94, 0.0) * 2.55, 1.65)) * (0.72 + 0.28 * n01);
    float tailAura = exp(-pow(max(envR - 0.88, 0.0) * 1.55, 1.5)) * smoothstep(-0.35, 0.85, along) * (0.45 + 0.55 * n01);

    // Incandescent inner core right next to the crown & downstream silhouette
    float coreDist = length(vec2(across * 1.15, (along - 0.22) * 0.72));
    float innerCore = (1.0 - smoothstep(0.55, 1.24, coreDist - (n01 - 0.45) * 0.48)) * smoothstep(-0.45, 0.45, along);

    float sliceDensity = max(flameShape * (0.58 + 0.52 * n01), baseAura * 0.85 + tailAura * 0.48);
    float sliceHeat = clamp(innerCore * (0.78 + 0.35 * n01) + flameShape * 0.42 * n01, 0.0, 1.0);
    float sliceCorona = clamp((baseAura * 0.95 + tailAura * 0.85) * (1.0 - innerCore * 0.75), 0.0, 1.0);

    float weight = 0.25;
    accDensity += sliceDensity * weight;
    accHeat += sliceHeat * weight;
    accCorona += sliceCorona * weight;
  }

  // Crisp glowing electric-blue silhouette rim right around r = 1.0 (signature @shiv_visual look!)
  float tightRim = exp(-pow((r - 1.01) * 7.2, 2.0)) * 0.85;
  accDensity = max(accDensity, tightRim * 0.78);
  accCorona = clamp(accCorona + tightRim * 0.92, 0.0, 1.0);

  // Boost luminous core intensity
  float heat = clamp(pow(accHeat, 0.88) * 1.18 * energy, 0.0, 1.0);
  vec3 fireCol = flamePalette(heat, accCorona * (1.0 - smoothstep(0.45, 0.85, heat)));

  // ---- Tiny rising glowing ember sparks ----
  float emberGlow = 0.0;
  vec3 emberCol = vec3(1.0, 0.78, 0.45);
  if (along > 0.15 && r > 0.92 && r < 2.25) {
    vec2 ep = vec2(across * 3.8, along * 2.6 - uTime * 2.1);
    vec2 cell = floor(ep);
    vec2 f = fract(ep);
    float h = hash21(cell);
    if (h > 0.74) {
      vec2 jitter = vec2(
        0.22 + 0.56 * fract(h * 17.3) + 0.12 * sin(uTime * 3.5 + h * 20.0),
        0.22 + 0.56 * fract(h * 31.7)
      );
      float ed = length(f - jitter);
      float flicker = 0.55 + 0.45 * sin(uTime * 9.0 + h * 40.0);
      float fade = smoothstep(0.15, 0.65, along) * (1.0 - smoothstep(1.35, 2.15, r));
      emberGlow = smoothstep(0.13, 0.015, ed) * flicker * fade;
      emberCol = h > 0.88 ? vec3(0.55, 0.82, 1.0) : vec3(1.0, 0.82, 0.46);
    }
  }

  vec3 finalRgb = fireCol * (0.95 + 0.45 * heat) + emberCol * emberGlow * 1.35;

  // Balanced premultiplied alpha: rich luminous core + smooth translucent blue plasma edge
  float alpha = clamp(
    pow(clamp(accDensity * energy, 0.0, 1.35), 0.92) * 0.92 + emberGlow * 0.85,
    0.0,
    0.96
  ) * edgeMask;

  // Premultiplied RGB output (alpha: true, premultipliedAlpha: true)
  gl_FragColor = vec4(finalRgb * alpha, alpha);
}
`;
