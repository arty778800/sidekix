// Libraries.dev border-beam look on the big Ask Grok panel, GPU-composited edition.
//
// Two oversized square gradient layers spin with pure CSS transform keyframes
// (rotate(...) translateZ(0)) inside rounded clips on the panel edge:
//   - .bb-core: a crisp 2.5 px neon stroke carrying two bright chasing arcs
//     (cyan -> electric blue -> violet -> hot magenta -> gold) separated by dark gaps;
//   - .bb-glow: a pre-feathered multi-stop glow band hugging the glass lip from inside,
//     turning in lockstep with the core.
// No live filter: blur(), no @property angle animation, no script loop. State only changes the
// orbit duration (kept continuous through the Web Animations API so the beam never jumps) and
// the layer opacities.

import { useLayoutEffect, useRef, type CSSProperties } from "react";

export type BorderState = "idle" | "listening" | "thinking" | "speaking";

interface Target {
  /** Seconds per orbit. */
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

interface SpectrumBorderProps {
  active: boolean;
  state: BorderState;
}

export function SpectrumBorder({ active, state }: SpectrumBorderProps) {
  const t = TARGETS[state];
  const ref = useRef<HTMLDivElement>(null);
  const prevOrbit = useRef(t.orbit);

  // Changing animation-duration remaps progress and makes the beam jump. Rescale currentTime
  // instead so the new speed picks up exactly where the beam is.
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
        <div className="bb-spin bb-glow" />
      </div>
      <div className="bb-core-clip">
        <div className="bb-spin bb-core" />
      </div>
    </div>
  );
}
