// v0.8.18 (v0.8.19: sits on the panel's outer rim, even spectrum on all four sides): the animated border of the big Ask Grok panel.
//
// The ring is cut out of the panel's edge with the mask technique of Magic UI's Shine Border
// and Border Beam (MIT): a layer masked to the padding band, so only the edge shows. What
// travels along it is a spectrum conic gradient (the dither wave's palette) and two comets
// with a bright head. The layers are plain squares turned with `transform: rotate`, so the
// browser's compositor does the drawing and only one style write per frame comes from script.
//
// State makes it move: speed and brightness ease toward the target of the current state,
// calm at idle, faster and brighter while listening, thinking or speaking. The loop runs only
// while the panel is shown and the document is visible.

import { useEffect, useRef } from "react";

export type BorderState = "idle" | "listening" | "thinking" | "speaking";

interface Target {
  /** Degrees per second of the comets. */
  speed: number;
  base: number;
  head: number;
  glow: number;
}

const TARGETS: Record<BorderState, Target> = {
  idle: { speed: 14, base: 0.75, head: 0.55, glow: 0.45 },
  listening: { speed: 80, base: 0.85, head: 1, glow: 0.8 },
  thinking: { speed: 150, base: 0.8, head: 1, glow: 0.75 },
  speaking: { speed: 58, base: 0.85, head: 1, glow: 0.7 },
};

interface SpectrumBorderProps {
  active: boolean;
  state: BorderState;
}

export function SpectrumBorder({ active, state }: SpectrumBorderProps) {
  const root = useRef<HTMLDivElement>(null);
  const base = useRef<HTMLDivElement>(null);
  const head = useRef<HTMLDivElement>(null);
  const glow = useRef<HTMLDivElement>(null);
  const target = useRef<Target>(TARGETS[state]);
  target.current = TARGETS[state];
  const cur = useRef({ ...TARGETS[state], angle: 0 });

  // A square big enough to cover the panel whatever its shape, measured from layout.
  useEffect(() => {
    const el = root.current;
    if (!el) return;
    const size = () => {
      const side = Math.ceil(Math.hypot(el.offsetWidth, el.offsetHeight)) + 8;
      el.style.setProperty("--sb-side", `${side}px`);
    };
    size();
    const observer = new ResizeObserver(size);
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    if (!active) return;
    let raf = 0;
    let last = performance.now();
    let running = false;
    const tick = (now: number) => {
      const dt = Math.min(0.05, Math.max(0.001, (now - last) / 1000));
      last = now;
      const c = cur.current;
      const t = target.current;
      const k = Math.min(1, dt * 2.4);
      c.speed += (t.speed - c.speed) * k;
      c.base += (t.base - c.base) * k;
      c.head += (t.head - c.head) * k;
      c.glow += (t.glow - c.glow) * k;
      c.angle = (c.angle + c.speed * dt) % 720;
      if (base.current) {
        base.current.style.transform = `rotate(${(c.angle * 0.35).toFixed(2)}deg)`;
        base.current.style.opacity = c.base.toFixed(3);
      }
      if (head.current) {
        head.current.style.transform = `rotate(${c.angle.toFixed(2)}deg)`;
        head.current.style.opacity = c.head.toFixed(3);
      }
      if (glow.current) {
        glow.current.style.transform = `rotate(${c.angle.toFixed(2)}deg)`;
        glow.current.style.opacity = c.glow.toFixed(3);
      }
      raf = requestAnimationFrame(tick);
    };
    const start = () => {
      if (running || document.hidden) return;
      running = true;
      last = performance.now();
      raf = requestAnimationFrame(tick);
    };
    const stop = () => {
      running = false;
      cancelAnimationFrame(raf);
    };
    const onVisibility = () => (document.hidden ? stop() : start());
    document.addEventListener("visibilitychange", onVisibility);
    start();
    return () => {
      document.removeEventListener("visibilitychange", onVisibility);
      stop();
    };
  }, [active]);

  return (
    <div className="spectrum-border" ref={root} aria-hidden="true" data-state={state}>
      <div className="sb-ring sb-glow">
        <div className="sb-spin sb-base" />
        <div className="sb-spin sb-head" ref={glow} />
      </div>
      <div className="sb-ring">
        <div className="sb-spin sb-base" ref={base} />
        <div className="sb-spin sb-head" ref={head} />
      </div>
    </div>
  );
}
