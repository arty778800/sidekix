// Awe border: one long luminous colour ribbon sweeping ~62% of the chat panel's rounded
// perimeter, drawn by a tiny WebGL1 fragment shader.
//
// macOS WKWebView trapped CSS offset-path comets on the bottom edge, and a spinning conic
// gradient stretches along long edges. So the border is computed per pixel instead:
//   - exact rounded-rectangle signed distance (sdRoundedBox) gives the 2.5 px neon core and the
//     soft inward glass bloom;
//   - each pixel is projected analytically onto the nearest perimeter point (4 straight edges +
//     4 quarter-circle corner arcs) to get its clockwise arc-length sNorm in [0, 1), so the
//     ribbon travels at constant pixel speed on every edge and around every corner;
//   - the trail behind the head is fract(phase - sNorm): white-cyan tip -> cyan -> sapphire ->
//     violet -> magenta -> coral -> gold -> amber-violet tail fading out by 62%, then a clean
//     gap with a whisper-faint glass rim.
// Premultiplied alpha, 1/255 dithering against banding. Phase accumulates in rAF with speed and
// intensity eased toward the state targets, so state changes never jump. Reduced motion renders
// one static frame. All GL resources are released on unmount.

import { useEffect, useRef } from "react";

export type BorderState = "idle" | "listening" | "thinking" | "speaking";

interface Target {
  /** Laps per second. */
  speed: number;
  intensity: number;
}

const TARGETS: Record<BorderState, Target> = {
  idle: { speed: 1 / 6.5, intensity: 0.92 },
  listening: { speed: 1 / 3.0, intensity: 1.0 },
  thinking: { speed: 1 / 1.9, intensity: 1.08 },
  speaking: { speed: 1 / 3.8, intensity: 1.02 },
};

const VERT = `
attribute vec2 aPos;
void main() { gl_Position = vec4(aPos, 0.0, 1.0); }
`;

const FRAG = `
#ifdef GL_FRAGMENT_PRECISION_HIGH
precision highp float;
#else
precision mediump float;
#endif
uniform vec2 uRes;       // canvas size, device px
uniform float uRadius;   // corner radius, device px
uniform float uInset;    // stroke centre inset, device px
uniform float uStroke;   // stroke width, device px
uniform float uPhase;    // head position, 0..1
uniform float uIntensity;
uniform float uDpr;

const float PI = 3.14159265359;
const float HALF_PI = 1.57079632679;

float sdRoundedBox(vec2 p, vec2 b, float r) {
  vec2 q = abs(p) - b + r;
  return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}

// Clockwise arc-length (px) of boundary point c on the rounded rect of half-size b, radius r.
// Starts at the top edge's left end and runs right along the top.
float arcLen(vec2 c, vec2 b, float r) {
  float ex = b.x - r;
  float ey = b.y - r;
  float top = 2.0 * ex;
  float side = 2.0 * ey;
  float arc = HALF_PI * r;
  float ax = abs(c.x);
  float ay = abs(c.y);
  bool corner = ax > ex + 0.01 && ay > ey + 0.01 && r > 0.01;
  if (!corner) {
    if (c.y > 0.0 && ay >= b.y - 0.75) return c.x + ex;                       // top, left -> right
    if (c.x > 0.0 && ax >= b.x - 0.75) return top + arc + (ey - c.y);         // right, top -> bottom
    if (c.y < 0.0) return top + side + 2.0 * arc + (ex - c.x);                // bottom, right -> left
    return 2.0 * top + side + 3.0 * arc + (c.y + ey);                         // left, bottom -> top
  }
  if (c.x > 0.0 && c.y > 0.0) {                                               // top-right
    vec2 v = c - vec2(ex, ey);
    return top + clamp(atan(v.x, v.y), 0.0, HALF_PI) * r;
  }
  if (c.x > 0.0) {                                                           // bottom-right
    vec2 v = c - vec2(ex, -ey);
    return top + side + arc + clamp(atan(-v.y, v.x), 0.0, HALF_PI) * r;
  }
  if (c.y < 0.0) {                                                           // bottom-left
    vec2 v = c - vec2(-ex, -ey);
    return 2.0 * top + side + 2.0 * arc + clamp(atan(-v.x, -v.y), 0.0, HALF_PI) * r;
  }
  vec2 v = c - vec2(-ex, ey);                                                // top-left
  return 2.0 * top + 2.0 * side + 3.0 * arc + clamp(atan(v.y, -v.x), 0.0, HALF_PI) * r;
}

vec3 ribbon(float t) {
  vec3 tip = vec3(0.949, 1.0, 1.0);
  vec3 cyan = vec3(0.078, 0.945, 1.0);
  vec3 blue = vec3(0.231, 0.510, 1.0);
  vec3 violet = vec3(0.545, 0.361, 0.965);
  vec3 magenta = vec3(1.0, 0.243, 0.710);
  vec3 coral = vec3(1.0, 0.361, 0.486);
  vec3 gold = vec3(1.0, 0.745, 0.231);
  vec3 tail = vec3(0.85, 0.55, 0.95);
  if (t < 0.04) return mix(tip, cyan, smoothstep(0.0, 0.04, t));
  if (t < 0.16) return mix(cyan, blue, smoothstep(0.04, 0.16, t));
  if (t < 0.25) return mix(blue, violet, smoothstep(0.16, 0.25, t));
  if (t < 0.34) return mix(violet, magenta, smoothstep(0.25, 0.34, t));
  if (t < 0.42) return mix(magenta, coral, smoothstep(0.34, 0.42, t));
  if (t < 0.50) return mix(coral, gold, smoothstep(0.42, 0.50, t));
  return mix(gold, tail, smoothstep(0.50, 0.62, t));
}

float hash(vec2 p) {
  return fract(sin(dot(p, vec2(12.9898, 78.233))) * 43758.5453);
}

void main() {
  vec2 p = gl_FragCoord.xy - 0.5 * uRes;
  vec2 b = 0.5 * uRes - vec2(uInset);
  float r = clamp(uRadius - uInset, 0.0, min(b.x, b.y));
  float sd = sdRoundedBox(p, b, r);

  // Nearest point on the perimeter.
  vec2 inner = max(b - r, vec2(0.0));
  vec2 k = clamp(p, -inner, inner);
  vec2 dv = p - k;
  float dl = length(dv);
  vec2 c;
  if (dl > 1e-4) {
    c = k + dv / dl * r;
  } else {
    // Deep inside: nearest straight edge.
    float dxr = b.x - abs(p.x);
    float dyr = b.y - abs(p.y);
    c = dxr < dyr ? vec2(sign(p.x) * b.x, clamp(p.y, -inner.y, inner.y))
                  : vec2(clamp(p.x, -inner.x, inner.x), sign(p.y) * b.y);
  }
  float per = 4.0 * (b.x + b.y - 2.0 * r) + 2.0 * PI * r;
  float sNorm = fract(arcLen(c, b, r) / max(per, 1.0));

  float d = fract(uPhase - sNorm + 1.0);
  float t = d / 0.62;
  // Ribbon envelope: bright body, tail taper, soft luminous leading edge just ahead of the head.
  float body = step(d, 0.62) * pow(max(1.0 - t, 0.0), 1.35);
  float lead = smoothstep(0.975, 1.0, d) * 0.85;
  float env = max(body, lead);
  float tailFade = d <= 0.62 ? mix(1.0, pow(max(1.0 - t, 0.0), 0.55), smoothstep(0.45, 0.62, d)) : 1.0;
  env *= tailFade;
  vec3 col = ribbon(min(d, 0.62) / 0.62);
  col = mix(col, vec3(0.95, 1.0, 1.0), lead * 0.6);

  // Crisp neon core hugging the border line.
  float coreW = 1.35 * uDpr * (uStroke / (2.5 * uDpr));
  float core = exp(-pow(abs(sd) / max(coreW, 0.5), 2.0));
  // Outside the border: fade quickly so nothing spills past the rim.
  core *= smoothstep(uStroke * 0.9, 0.0, sd);

  // Inner glass bloom, strictly inside the rounded rect, two-stage exponential falloff.
  float inside = sd <= 0.0 ? 1.0 : 0.0;
  float bloom = (exp(min(sd, 0.0) / (10.0 * uDpr)) * 0.40 + exp(min(sd, 0.0) / (26.0 * uDpr)) * 0.16) * inside;
  float headGlow = (1.0 - smoothstep(0.0, 0.06, d)) * step(d, 0.06) + lead;
  bloom *= 1.0 + 0.55 * headGlow;

  // Whisper-faint resting glass rim in the gap.
  float rim = core * 0.06;

  float a = clamp((core * env * 1.0 + bloom * env * 1.15 + rim) * uIntensity, 0.0, 1.0);
  vec3 lit = mix(col, vec3(1.0), core * headGlow * 0.35);
  // Clip anything well outside the rounded rect.
  a *= 1.0 - smoothstep(uStroke * 0.6, uStroke * 1.4, sd);
  a += (hash(gl_FragCoord.xy) - 0.5) / 255.0 * step(0.002, a);
  a = clamp(a, 0.0, 1.0);
  gl_FragColor = vec4(lit * a, a);
}
`;

function compile(gl: WebGLRenderingContext, type: number, src: string) {
  const sh = gl.createShader(type);
  if (!sh) return null;
  gl.shaderSource(sh, src);
  gl.compileShader(sh);
  if (!gl.getShaderParameter(sh, gl.COMPILE_STATUS)) {
    console.warn("SpectrumBorder shader:", gl.getShaderInfoLog(sh));
    gl.deleteShader(sh);
    return null;
  }
  return sh;
}

interface SpectrumBorderProps {
  active: boolean;
  state: BorderState;
}

export function SpectrumBorder({ active, state }: SpectrumBorderProps) {
  const wrap = useRef<HTMLDivElement>(null);
  const canvas = useRef<HTMLCanvasElement>(null);
  const stateRef = useRef(state);
  const activeRef = useRef(active);
  const kick = useRef<() => void>(() => undefined);
  stateRef.current = state;
  activeRef.current = active;

  useEffect(() => {
    const el = wrap.current;
    const cv = canvas.current;
    if (!el || !cv) return;
    const gl = cv.getContext("webgl", {
      alpha: true,
      premultipliedAlpha: true,
      antialias: false,
      depth: false,
      stencil: false,
      preserveDrawingBuffer: false,
    });
    if (!gl) return;
    const vs = compile(gl, gl.VERTEX_SHADER, VERT);
    const fs = compile(gl, gl.FRAGMENT_SHADER, FRAG);
    const prog = gl.createProgram();
    if (!vs || !fs || !prog) return;
    gl.attachShader(prog, vs);
    gl.attachShader(prog, fs);
    gl.linkProgram(prog);
    if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) {
      console.warn("SpectrumBorder link:", gl.getProgramInfoLog(prog));
      return;
    }
    gl.useProgram(prog);
    const buf = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, buf);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
    const aPos = gl.getAttribLocation(prog, "aPos");
    gl.enableVertexAttribArray(aPos);
    gl.vertexAttribPointer(aPos, 2, gl.FLOAT, false, 0, 0);
    const U = (n: string) => gl.getUniformLocation(prog, n);
    const uRes = U("uRes");
    const uRadius = U("uRadius");
    const uInset = U("uInset");
    const uStroke = U("uStroke");
    const uPhase = U("uPhase");
    const uIntensity = U("uIntensity");
    const uDpr = U("uDpr");
    gl.clearColor(0, 0, 0, 0);

    let dpr = 1;
    let radiusCss = 22;
    const resize = () => {
      dpr = Math.min(window.devicePixelRatio || 1, 2);
      const w = Math.max(1, Math.round(el.clientWidth * dpr));
      const h = Math.max(1, Math.round(el.clientHeight * dpr));
      if (cv.width !== w || cv.height !== h) {
        cv.width = w;
        cv.height = h;
      }
      const parent = el.parentElement ?? el;
      radiusCss = parseFloat(getComputedStyle(parent).borderTopLeftRadius) || parseFloat(getComputedStyle(el).borderTopLeftRadius) || 22;
      gl.viewport(0, 0, w, h);
    };
    resize();
    const ro = new ResizeObserver(() => {
      resize();
      drawOnce();
    });
    ro.observe(el);

    const reduceMq = window.matchMedia("(prefers-reduced-motion: reduce)");
    let phase = 0.08;
    let speed = TARGETS[stateRef.current].speed;
    let intensity = TARGETS[stateRef.current].intensity;
    let fade = activeRef.current ? 1 : 0;
    let last = performance.now();
    let raf = 0;
    let running = false;

    const render = () => {
      gl.uniform2f(uRes, cv.width, cv.height);
      gl.uniform1f(uRadius, radiusCss * dpr);
      gl.uniform1f(uInset, 1.25 * dpr);
      gl.uniform1f(uStroke, 2.5 * dpr);
      gl.uniform1f(uPhase, phase);
      gl.uniform1f(uIntensity, intensity * fade);
      gl.uniform1f(uDpr, dpr);
      gl.clear(gl.COLOR_BUFFER_BIT);
      gl.drawArrays(gl.TRIANGLES, 0, 3);
    };
    function drawOnce() {
      render();
    }

    const frame = (now: number) => {
      const dt = Math.min(0.05, Math.max(0, (now - last) / 1000));
      last = now;
      const tgt = TARGETS[stateRef.current];
      const k = 1 - Math.exp(-dt * 4.5);
      speed += (tgt.speed - speed) * k;
      intensity += (tgt.intensity - intensity) * k;
      const fadeT = activeRef.current ? 1 : 0;
      fade += (fadeT - fade) * (1 - Math.exp(-dt * 7));
      phase = (phase + dt * speed) % 1;
      render();
      if (!activeRef.current && fade < 0.01) {
        fade = 0;
        render();
        running = false;
        return;
      }
      raf = requestAnimationFrame(frame);
    };
    const start = () => {
      if (running) return;
      if (reduceMq.matches) {
        fade = activeRef.current ? 1 : 0;
        render();
        return;
      }
      running = true;
      last = performance.now();
      raf = requestAnimationFrame(frame);
    };
    kick.current = start;
    start();

    const onReduce = () => {
      cancelAnimationFrame(raf);
      running = false;
      start();
    };
    reduceMq.addEventListener?.("change", onReduce);
    const onLost = (e: Event) => {
      e.preventDefault();
      cancelAnimationFrame(raf);
      running = false;
    };
    cv.addEventListener("webglcontextlost", onLost);

    return () => {
      kick.current = () => undefined;
      cancelAnimationFrame(raf);
      ro.disconnect();
      reduceMq.removeEventListener?.("change", onReduce);
      cv.removeEventListener("webglcontextlost", onLost);
      gl.deleteBuffer(buf);
      gl.deleteProgram(prog);
      gl.deleteShader(vs);
      gl.deleteShader(fs);
      gl.getExtension("WEBGL_lose_context")?.loseContext();
    };
  }, []);

  // Wake the loop when the border becomes active again or the state changes.
  useEffect(() => {
    kick.current();
  }, [active, state]);

  return (
    <div ref={wrap} className="spectrum-border beam-border webgl-border" aria-hidden="true" data-state={state} data-active={active ? "1" : "0"}>
      <canvas ref={canvas} className="bb-canvas" />
    </div>
  );
}
