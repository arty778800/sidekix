// Real-time WebGL raymarched SDF renderer for the Inok 3D gummy / frosted-glass companions.
// Supports WebGL2 with automatic WebGL1 fallback. Zero external dependencies.

export type InokVariant = "blue" | "coral" | "purple";
export type InokShape = "sphere" | "cube";

export interface InokPreset {
  shape: InokShape;
  coreColor: [number, number, number];
  midColor: [number, number, number];
  rimColor: [number, number, number];
  specColor: [number, number, number];
  gloss: number;
}

export const INOK_PRESETS: Record<InokVariant, InokPreset> = {
  blue: {
    shape: "sphere",
    coreColor: [0.01, 0.35, 1.0],
    midColor: [0.01, 0.52, 1.0],
    rimColor: [0.12, 0.84, 1.0],
    specColor: [0.88, 0.98, 1.0],
    gloss: 0.68,
  },
  coral: {
    shape: "cube",
    coreColor: [0.98, 0.23, 0.18],
    midColor: [1.0, 0.35, 0.28],
    rimColor: [1.0, 0.66, 0.58],
    specColor: [1.0, 0.96, 0.94],
    gloss: 0.86,
  },
  purple: {
    shape: "cube",
    coreColor: [0.39, 0.10, 1.0],
    midColor: [0.51, 0.19, 1.0],
    rimColor: [0.76, 0.44, 1.0],
    specColor: [0.96, 0.91, 1.0],
    gloss: 0.72,
  },
};

export interface InokRenderParams {
  time: number;
  yaw: number;
  pitch: number;
  roll: number;
  bobY: number;
  scale: number;
  blink: number;
  wink: number;
  talk: number;
  perk: number;
  errorFlash: number;
  happyGlow: number;
}

const VERT_SRC = `
attribute vec2 aPos;
varying vec2 vUv;
void main() {
  vUv = aPos * 0.5 + 0.5;
  gl_Position = vec4(aPos, 0.0, 1.0);
}
`;

const FRAG_SRC = `
precision highp float;

varying vec2 vUv;

uniform vec2 uRes;
uniform float uShape;      // 0.0 = organic squircle-sphere, 1.0 = heavily beveled rounded cube
uniform vec3 uCoreColor;
uniform vec3 uMidColor;
uniform vec3 uRimColor;
uniform vec3 uSpecColor;
uniform float uGloss;

uniform float uYaw;
uniform float uPitch;
uniform float uRoll;
uniform float uBobY;
uniform float uScale;
uniform float uBlink;      // 0..1 both eyes blink
uniform float uWink;       // 0..1 left eye horizontal-dash wink
uniform float uTalk;       // 0..1 mouth voice pulse
uniform float uPerk;       // -0.2..0.2 eye/smile excitement
uniform float uError;      // 0..1 brief error tint
uniform float uHappy;      // 0..1 celebratory glow

mat2 rot2(float a) {
  float c = cos(a);
  float s = sin(a);
  return mat2(c, -s, s, c);
}

// Transform world point into local head space (inverse of head transform).
vec3 toLocal(vec3 p) {
  p.y -= uBobY;
  p /= max(uScale, 0.001);
  // Inverse order of R_roll * R_pitch * R_yaw -> apply -roll, -pitch, -yaw
  p.xy = rot2(-uRoll) * p.xy;
  p.yz = rot2(-uPitch) * p.yz;
  p.xz = rot2(-uYaw) * p.xz;
  return p;
}

float sdRoundBox(vec3 p, vec3 b, float r) {
  vec3 q = abs(p) - b;
  return length(max(q, 0.0)) + min(max(q.x, max(q.y, q.z)), 0.0) - r;
}

float mapLocal(vec3 p) {
  if (uShape < 0.5) {
    // Slightly squashed, softly pillowed organic sphere (matches hero blue sphere in reference).
    vec3 sp = p / vec3(1.03, 0.96, 0.98);
    float dSphere = (length(sp) - 0.80) * 0.96;
    float dCushion = sdRoundBox(p, vec3(0.24, 0.21, 0.21), 0.57);
    return mix(dSphere, dCushion, 0.44);
  } else {
    // Heavily beveled soft gummy rounded cube (matches coral & purple cubes in reference).
    return sdRoundBox(p, vec3(0.295, 0.295, 0.295), 0.435);
  }
}

float mapWorld(vec3 p) {
  return mapLocal(toLocal(p)) * uScale;
}

vec3 calcNormal(vec3 p) {
  vec2 e = vec2(0.0018, 0.0);
  return normalize(vec3(
    mapWorld(p + e.xyy) - mapWorld(p - e.xyy),
    mapWorld(p + e.yxy) - mapWorld(p - e.yxy),
    mapWorld(p + e.yyx) - mapWorld(p - e.yyx)
  ));
}

float sdSegment2D(vec2 p, vec2 a, vec2 b) {
  vec2 pa = p - a;
  vec2 ba = b - a;
  float h = clamp(dot(pa, ba) / max(dot(ba, ba), 1e-6), 0.0, 1.0);
  return length(pa - ba * h);
}

// Crisp 2D arc SDF for the minimalist curved smile.
float sdSmileArc(vec2 p, float r, float halfAngle) {
  // Arc centered at origin, curving downward at bottom (y = -r) and upward at ends.
  p.x = abs(p.x);
  vec2 sc = vec2(sin(halfAngle), -cos(halfAngle));
  // Check if p is within the angular span of the bottom arc.
  // Direction of arc center is (0, -1).
  if (p.x * (-sc.y) > -p.y * sc.x) {
    return length(p - vec2(sc.x, sc.y) * r);
  }
  return abs(length(p) - r);
}

// Evaluate stark white face mask in local rotated head space so features wrap and foreshorten in 3D.
float evalFace(vec3 pLocal, float aaWidth) {
  // Front hemisphere only; cleanly vanishes around the sides/back during 360 spin.
  if (pLocal.z < 0.08) return 0.0;
  float frontFade = smoothstep(0.10, 0.24, pLocal.z);

  // Subtle perspective-friendly surface projection onto the curved front face.
  vec2 uv = pLocal.xy;
  if (uShape < 0.5) {
    // Spherical wrap so eyes hug the curved sphere naturally.
    float r = length(pLocal);
    uv = vec2(atan(pLocal.x, max(pLocal.z, 0.001)), asin(clamp(pLocal.y / max(r, 0.001), -1.0, 1.0))) * 0.78;
  } else {
    // Gently curved cube-front projection so features sit naturally on the front face & bevels.
    uv = pLocal.xy * (0.98 + 0.05 * (1.0 - clamp(pLocal.z / 0.74, 0.0, 1.0)));
  }

  float eyeX = 0.205;
  float eyeY = 0.058;
  float perkScale = 1.0 + uPerk * 0.14;

  // Left eye: supports blink AND horizontal-dash wink (clean vertical pill <-> horizontal dash, no diagonal).
  float leftClose = clamp(max(uBlink, uWink), 0.0, 1.0);
  vec2 pL = uv - vec2(-eyeX, eyeY);
  float dEyeLOpen = sdSegment2D(pL, vec2(0.0, -0.056 * perkScale), vec2(0.0, 0.056 * perkScale)) - 0.064;
  float lDashW = mix(0.058, 0.082, uWink);
  float dEyeLDash = sdSegment2D(pL, vec2(-lDashW, 0.0), vec2(lDashW, 0.0)) - 0.015;
  float dEyeL = mix(dEyeLOpen, dEyeLDash, leftClose);

  // Right eye: blinks normally; during a wink it squints cleanly into a cute horizontal pill.
  vec2 pR = uv - vec2(eyeX, eyeY);
  float rClose = clamp(uBlink, 0.0, 1.0);
  float winkSquint = uWink * (1.0 - rClose);
  float dEyeROpen = sdSegment2D(pR, vec2(0.0, -0.056 * perkScale), vec2(0.0, 0.056 * perkScale)) - 0.064;
  float dEyeRWink = sdSegment2D(pR, vec2(-0.032, 0.0), vec2(0.032, 0.0)) - 0.044;
  float dEyeRBlink = sdSegment2D(pR, vec2(-0.058, 0.0), vec2(0.058, 0.0)) - 0.015;
  float dEyeR = mix(mix(dEyeROpen, dEyeRWink, winkSquint), dEyeRBlink, rClose);

  // Curved smile centered below eyes.
  float smileY = -0.158;
  float arcR = 0.155;
  float smileSpan = 0.49 + uPerk * 0.08 + uWink * 0.06;
  vec2 pSmile = uv - vec2(0.0, smileY + arcR);
  float dSmileLine = sdSmileArc(pSmile, arcR, smileSpan) - 0.0155;

  // When talking, gently open the smile into a soft rounded pill mouth.
  float dMouth = dSmileLine;
  if (uTalk > 0.02) {
    vec2 pTalk = uv - vec2(0.0, smileY - 0.008 * uTalk);
    float talkW = 0.042 + 0.032 * uTalk;
    float talkH = 0.016 + 0.036 * uTalk;
    float dOpen = sdSegment2D(pTalk, vec2(-talkW * 0.45, 0.0), vec2(talkW * 0.45, 0.0)) - talkH;
    dMouth = mix(dSmileLine, min(dSmileLine, dOpen), smoothstep(0.02, 0.25, uTalk));
  }

  float dFace = min(min(dEyeL, dEyeR), dMouth);
  float mask = 1.0 - smoothstep(-aaWidth, aaWidth, dFace);
  return mask * frontFade;
}

vec4 shadeSample(vec2 ndc, float pxWorld) {
  vec3 ro = vec3(0.0, 0.0, 3.65);
  vec3 rd = normalize(vec3(ndc, -2.0));

  // Analytical bounding sphere pre-check (radius ~1.18 centered at (0, uBobY, 0))
  vec3 oc = ro - vec3(0.0, uBobY, 0.0);
  float b = dot(oc, rd);
  float c = dot(oc, oc) - 1.38;
  float disc = b * b - c;
  if (disc < 0.0) return vec4(0.0);

  float tStart = max(0.0, -b - sqrt(disc));
  float tEnd = -b + sqrt(disc);

  float t = tStart;
  float minD = 1e5;
  float minT = tStart;
  bool hit = false;

  for (int i = 0; i < 44; i++) {
    vec3 p = ro + rd * t;
    float d = mapWorld(p);
    if (d < minD) {
      minD = d;
      minT = t;
    }
    if (d < 0.0008) {
      hit = true;
      break;
    }
    t += d;
    if (t > tEnd) break;
  }

  // Analytical silhouette antialiasing using closest approach distance.
  float edgeWidth = pxWorld * 1.15;
  if (!hit && minD > edgeWidth) {
    return vec4(0.0);
  }

  float alpha = hit ? 1.0 : clamp(1.0 - smoothstep(0.0, edgeWidth, minD), 0.0, 1.0);
  vec3 pos = ro + rd * (hit ? t : minT);
  vec3 N = calcNormal(pos);
  vec3 V = -rd;
  vec3 pLocal = toLocal(pos);

  // Lighting setup: bright top-left bevel key light + soft bottom-right subsurface inner glow.
  vec3 Lkey = normalize(vec3(-0.74, 0.76, 0.40));
  vec3 Lrim = normalize(vec3(-0.76, 0.72, 0.16));
  vec3 Lsub = normalize(vec3(0.58, -0.66, 0.45));
  vec3 Hkey = normalize(Lkey + V);

  float ndv = clamp(dot(N, V), 0.0, 1.0);
  float ndl = dot(N, Lkey);
  float fresnel = pow(1.0 - ndv, 2.05);
  float tightRim = pow(1.0 - ndv, 3.6);

  // Base gummy gradient: deep saturated core shifting smoothly to luminous rim.
  // Deeper toward bottom-right, brighter toward top-left.
  float gradTL = clamp(ndl * 0.5 + 0.5, 0.0, 1.0);
  vec3 bodyCol = mix(uCoreColor, uMidColor, smoothstep(0.18, 0.88, gradTL));

  // Subtle deeper inner shadow toward bottom-right with warm/luminous subsurface scatter.
  float subFactor = clamp(dot(N, Lsub) * 0.5 + 0.5, 0.0, 1.0);
  bodyCol *= mix(0.90, 1.04, gradTL);
  bodyCol += uCoreColor * subFactor * 0.10;

  // Translucent frosted-glass Fresnel rim glow (the signature Inok halo around the edge).
  bodyCol = mix(bodyCol, uRimColor, clamp(fresnel * 0.88, 0.0, 0.92));

  // Upper-left bright specular rim accent.
  float upperLeftRim = smoothstep(-0.15, 0.85, dot(N, Lrim)) * tightRim;
  bodyCol += uSpecColor * upperLeftRim * (0.38 * uGloss);

  // Soft frosted broad sheen + crisp glossy bevel highlight band along upper-left bevel.
  float specBroad = pow(max(dot(N, Hkey), 0.0), 18.0);
  float specCrisp = smoothstep(0.88, 0.975, max(dot(N, Hkey), 0.0));
  float bevelSheen = pow(max(dot(N, normalize(vec3(-0.68, 0.66, 0.42) + V)), 0.0), 26.0) * (0.22 + 0.55 * fresnel);

  bodyCol += uSpecColor * (specBroad * 0.12 * uGloss + specCrisp * 0.22 * uGloss + bevelSheen * 0.18 * uGloss);

  // Subtle celebratory inner brighten on reply complete, or gentle red flash on error.
  bodyCol += uRimColor * (uHappy * 0.16);
  bodyCol = mix(bodyCol, vec3(1.0, 0.24, 0.22), uError * 0.42);

  // Crisp stark-white 3D surface-mapped face.
  float faceAA = max(pxWorld * 1.35, 0.0045);
  float faceMask = evalFace(pLocal, faceAA);
  vec3 finalCol = mix(bodyCol, vec3(1.0), faceMask);

  // Gentle sRGB-friendly clamp.
  finalCol = clamp(finalCol, 0.0, 1.0);
  return vec4(finalCol, alpha);
}

void main() {
  vec2 ndc = (vUv * 2.0 - 1.0);
  float aspect = uRes.x / max(uRes.y, 1.0);
  ndc.x *= aspect;

  // Approximate world-space size of 1 pixel at the object plane (z ~ 0, dist ~ 3.65, fl = 2.0).
  float pxWorld = (3.65 / 2.0) * (2.0 / max(min(uRes.x, uRes.y), 1.0));

  vec4 col = shadeSample(ndc, pxWorld);
  // Premultiply alpha for clean transparent canvas compositing.
  gl_FragColor = vec4(col.rgb * col.a, col.a);
}
`;

function compileShader(gl: WebGLRenderingContext, type: number, src: string): WebGLShader {
  const shader = gl.createShader(type);
  if (!shader) throw new Error("Failed to create WebGL shader");
  gl.shaderSource(shader, src);
  gl.compileShader(shader);
  if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) {
    const log = gl.getShaderInfoLog(shader) || "Shader compile failed";
    gl.deleteShader(shader);
    throw new Error(log);
  }
  return shader;
}

export class InokRenderer {
  private gl: WebGLRenderingContext;
  private program: WebGLProgram;
  private vbo: WebGLBuffer;
  private preset: InokPreset;
  private loc: Record<string, WebGLUniformLocation | null>;
  private disposed = false;

  constructor(canvas: HTMLCanvasElement, variant: InokVariant) {
    const attrs: WebGLContextAttributes = {
      alpha: true,
      antialias: true,
      premultipliedAlpha: true,
      preserveDrawingBuffer: true,
      powerPreference: "default",
    };
    const gl =
      (canvas.getContext("webgl2", attrs) as WebGLRenderingContext | null) ||
      (canvas.getContext("webgl", attrs) as WebGLRenderingContext | null);
    if (!gl) throw new Error("WebGL unavailable");
    this.gl = gl;
    this.preset = INOK_PRESETS[variant];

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
    this.program = prog;

    const vbo = gl.createBuffer();
    if (!vbo) throw new Error("Failed to create VBO");
    this.vbo = vbo;
    gl.bindBuffer(gl.ARRAY_BUFFER, vbo);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, -1, 1, 1, -1, 1, 1]), gl.STATIC_DRAW);

    const aPos = gl.getAttribLocation(prog, "aPos");
    gl.enableVertexAttribArray(aPos);
    gl.vertexAttribPointer(aPos, 2, gl.FLOAT, false, 0, 0);

    const names = [
      "uRes",
      "uShape",
      "uCoreColor",
      "uMidColor",
      "uRimColor",
      "uSpecColor",
      "uGloss",
      "uYaw",
      "uPitch",
      "uRoll",
      "uBobY",
      "uScale",
      "uBlink",
      "uWink",
      "uTalk",
      "uPerk",
      "uError",
      "uHappy",
    ];
    this.loc = {};
    for (const n of names) this.loc[n] = gl.getUniformLocation(prog, n);
  }

  render(params: InokRenderParams) {
    if (this.disposed) return;
    const gl = this.gl;
    const w = gl.canvas.width;
    const h = gl.canvas.height;
    gl.viewport(0, 0, w, h);
    gl.clearColor(0, 0, 0, 0);
    gl.clear(gl.COLOR_BUFFER_BIT);

    gl.useProgram(this.program);
    gl.bindBuffer(gl.ARRAY_BUFFER, this.vbo);

    const p = this.preset;
    gl.uniform2f(this.loc.uRes, w, h);
    gl.uniform1f(this.loc.uShape, p.shape === "cube" ? 1.0 : 0.0);
    gl.uniform3f(this.loc.uCoreColor, p.coreColor[0], p.coreColor[1], p.coreColor[2]);
    gl.uniform3f(this.loc.uMidColor, p.midColor[0], p.midColor[1], p.midColor[2]);
    gl.uniform3f(this.loc.uRimColor, p.rimColor[0], p.rimColor[1], p.rimColor[2]);
    gl.uniform3f(this.loc.uSpecColor, p.specColor[0], p.specColor[1], p.specColor[2]);
    gl.uniform1f(this.loc.uGloss, p.gloss);

    gl.uniform1f(this.loc.uYaw, params.yaw);
    gl.uniform1f(this.loc.uPitch, params.pitch);
    gl.uniform1f(this.loc.uRoll, params.roll);
    gl.uniform1f(this.loc.uBobY, params.bobY);
    gl.uniform1f(this.loc.uScale, params.scale);
    gl.uniform1f(this.loc.uBlink, params.blink);
    gl.uniform1f(this.loc.uWink, params.wink);
    gl.uniform1f(this.loc.uTalk, params.talk);
    gl.uniform1f(this.loc.uPerk, params.perk);
    gl.uniform1f(this.loc.uError, params.errorFlash);
    gl.uniform1f(this.loc.uHappy, params.happyGlow);

    gl.drawArrays(gl.TRIANGLES, 0, 6);
  }

  dispose() {
    if (this.disposed) return;
    this.disposed = true;
    const gl = this.gl;
    gl.deleteBuffer(this.vbo);
    gl.deleteProgram(this.program);
    gl.getExtension("WEBGL_lose_context")?.loseContext();
  }
}
