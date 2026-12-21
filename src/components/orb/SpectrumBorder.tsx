// Libraries.dev border-beam look on the big Ask Grok panel: two neon comets travelling the
// true rounded-rectangle perimeter at constant pixel speed.
//
// A spinning conic gradient races and stretches along the long edges of a wide rectangle and
// crawls down the short ones, and meets the rounded corners with seams. Instead each comet is a
// small element moved along an exact rounded-rect offset-path (inset by half the 2.5 px stroke),
// rotated to the path tangent (offset-rotate: auto), so it keeps its length and thickness on
// every edge and turns smoothly around every corner.
//   - core: two sleek elongated gradient pills, masked to the 2.5 px border ring;
//   - glow: two matching soft radial halos (8-stop smooth alpha falloff, no banding), clipped to
//     the panel's rounded rect and moving in lockstep.
// The path is rebuilt by a ResizeObserver when the panel size or radius changes. Motion is CSS
// offset-distance keyframes on the compositor; state only changes the lap duration, and speed
// changes keep progress continuous through the Web Animations API (no jumping).

import { useLayoutEffect, useRef, type CSSProperties } from "react";

export type BorderState = "idle" | "listening" | "thinking" | "speaking";

interface Target {
  /** Seconds per lap of the perimeter. */
  orbit: number;
  core: number;
  glow: number;
}

const TARGETS: Record<BorderState, Target> = {
  idle: { orbit: 7, core: 0.92, glow: 0.8 },
  listening: { orbit: 3.2, core: 1, glow: 0.95 },
  thinking: { orbit: 2.0, core: 1, glow: 1 },
  speaking: { orbit: 4.0, core: 1, glow: 1 },
};

/** Half of the 2.5 px border stroke: the path runs down the middle of the stroke. */
const STROKE_INSET = 1.25;

const f = (n: number) => (Math.round(n * 100) / 100).toString();

/** Exact rounded-rectangle perimeter, clockwise from the top edge, inset by `inset` px. */
export function roundedRectPath(width: number, height: number, radius: number, inset = STROKE_INSET): string {
  const x0 = inset;
  const y0 = inset;
  const x1 = Math.max(inset, width - inset);
  const y1 = Math.max(inset, height - inset);
  const r = Math.max(0, Math.min(radius - inset, (x1 - x0) / 2, (y1 - y0) / 2));
  return (
    `M ${f(x0 + r)},${f(y0)} H ${f(x1 - r)} A ${f(r)},${f(r)} 0 0 1 ${f(x1)},${f(y0 + r)}` +
    ` V ${f(y1 - r)} A ${f(r)},${f(r)} 0 0 1 ${f(x1 - r)},${f(y1)}` +
    ` H ${f(x0 + r)} A ${f(r)},${f(r)} 0 0 1 ${f(x0)},${f(y1 - r)}` +
    ` V ${f(y0 + r)} A ${f(r)},${f(r)} 0 0 1 ${f(x0 + r)},${f(y0)} Z`
  );
}

interface SpectrumBorderProps {
  active: boolean;
  state: BorderState;
}

export function SpectrumBorder({ active, state }: SpectrumBorderProps) {
  const t = TARGETS[state];
  const ref = useRef<HTMLDivElement>(null);
  const prevOrbit = useRef(t.orbit);

  // Keep the offset-path pixel-exact for the current panel size and corner radius.
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    let last = "";
    const update = () => {
      const w = el.offsetWidth;
      const h = el.offsetHeight;
      if (w <= 0 || h <= 0) return;
      const radius = parseFloat(getComputedStyle(el).borderTopLeftRadius) || 22;
      const path = `path("${roundedRectPath(w, h, radius)}")`;
      if (path === last) return;
      last = path;
      el.style.setProperty("--bb-path", path);
    };
    update();
    const ro = new ResizeObserver(update);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  // Changing animation-duration remaps progress and makes the comets jump. Rescale currentTime
  // instead so the new speed picks up exactly where each comet is.
  useLayoutEffect(() => {
    const el = ref.current;
    const prev = prevOrbit.current;
    prevOrbit.current = t.orbit;
    if (!el || prev === t.orbit || typeof el.getAnimations !== "function") return;
    for (const anim of el.getAnimations({ subtree: true })) {
      if (typeof anim.currentTime === "number") anim.currentTime = (anim.currentTime * t.orbit) / prev;
    }
  }, [t.orbit]);

  const style = {
    "--bb-orbit": t.orbit + "s",
    "--bb-core": t.core,
    "--bb-glow": t.glow,
  } as CSSProperties;
  return (
    <div
      ref={ref}
      className="spectrum-border beam-border"
      aria-hidden="true"
      data-state={state}
      data-active={active ? "1" : "0"}
      style={style}
    >
      <div className="bb-hairline" />
      <div className="bb-glow-clip">
        <div className="bb-comet bb-glow-comet" />
        <div className="bb-comet bb-glow-comet bb-lag" />
      </div>
      <div className="bb-core-clip">
        <div className="bb-comet bb-core-comet" />
        <div className="bb-comet bb-core-comet bb-lag" />
      </div>
    </div>
  );
}
