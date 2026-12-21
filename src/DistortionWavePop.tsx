// Libraries.dev distortion-waves / dynamic-island style chat pop, GPU-composited.
//
// The chat UI itself is never filtered or warped. This component only toggles choreography
// classes and draws decorative overlay layers; CSS keyframes animate transform + opacity only.
//   - open: the panel bursts out of the companion on a jelly spring (peekMorph); a backlit
//     soap-bubble iridescent nebula floods the card and dissolves (0-340 ms); a refractive glass
//     shockwave ring erupts from the companion anchor (0-480 ms); the chat content stays hidden
//     for ~120 ms, then cascades in crisp (header, tabs/messages, composer, 30 ms stagger);
//   - close: the content clears in 90 ms, a brief nebula flash washes the collapsing card
//     (40-280 ms), and a landing shockwave ring ripples out from the companion anchor
//     (140-440 ms). The landing ring is portalled outside the panel so it stays visible while
//     the panel itself fades and collapses.
// prefers-reduced-motion skips all of it.

import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";

const OPEN_FX_MS = 520;
const CLOSE_FX_MS = 480;

const rootEl = () => document.documentElement;
const reduced = () => window.matchMedia("(prefers-reduced-motion: reduce)").matches;
const isUp = () => !!document.querySelector(".app.is-up");

interface Land {
  x: number;
  y: number;
  key: number;
}

export function DistortionWavePop({ open }: { open: boolean }) {
  const root = useRef<HTMLDivElement>(null);
  const wasOpen = useRef(false);
  const timers = useRef<number[]>([]);
  const anchor = useRef<{ x: number; y: number } | null>(null);
  const [land, setLand] = useState<Land | null>(null);

  // Remember where the companion anchor sits (middle of the panel edge nearest him) while open,
  // so the landing ring can be placed there after the panel starts collapsing.
  useEffect(() => {
    if (!open) return;
    const panel = root.current?.closest<HTMLElement>(".orb-panel");
    if (!panel) return;
    const measure = () => {
      const rc = panel.getBoundingClientRect();
      anchor.current = { x: rc.left + rc.width / 2, y: isUp() ? rc.bottom : rc.top };
    };
    measure();
    const id = window.setInterval(measure, 250);
    return () => window.clearInterval(id);
  }, [open]);

  useEffect(() => {
    const opening = open && !wasOpen.current;
    const closing = !open && wasOpen.current;
    wasOpen.current = open;
    const el = root.current;
    const html = rootEl();
    const clearTimers = () => {
      timers.current.forEach((t) => window.clearTimeout(t));
      timers.current = [];
    };

    if (opening) {
      clearTimers();
      html.classList.remove("is-pop-closing");
      setLand(null);
      if (reduced() || !el) return;
      el.dataset.dir = isUp() ? "up" : "down";
      el.classList.remove("is-opening", "is-closing");
      html.classList.remove("is-pop-opening");
      void el.offsetWidth;
      el.classList.add("is-opening");
      html.classList.add("is-pop-opening");
      timers.current.push(
        window.setTimeout(() => {
          el.classList.remove("is-opening");
          html.classList.remove("is-pop-opening");
        }, OPEN_FX_MS),
      );
      return;
    }

    if (closing) {
      clearTimers();
      html.classList.remove("is-pop-opening");
      el?.classList.remove("is-opening");
      if (reduced()) return;
      const up = isUp();
      if (el) {
        el.dataset.dir = up ? "up" : "down";
        el.classList.remove("is-closing");
        void el.offsetWidth;
        el.classList.add("is-closing");
      }
      html.classList.add("is-pop-closing");
      const a = anchor.current;
      if (a) {
        timers.current.push(window.setTimeout(() => setLand({ x: a.x, y: a.y, key: performance.now() }), 140));
      }
      timers.current.push(
        window.setTimeout(() => {
          el?.classList.remove("is-closing");
          html.classList.remove("is-pop-closing");
          setLand(null);
        }, CLOSE_FX_MS),
      );
    }
  }, [open]);

  useEffect(
    () => () => {
      timers.current.forEach((t) => window.clearTimeout(t));
      rootEl().classList.remove("is-pop-opening", "is-pop-closing");
    },
    [],
  );

  return (
    <>
      <div className="dw-pop" ref={root} aria-hidden="true" data-dir="up">
        <div className="dw-nebula" />
        <div className="dw-ring" />
      </div>
      {land &&
        createPortal(
          <div key={land.key} className="dw-land" aria-hidden="true" style={{ left: land.x, top: land.y }}>
            <div className="dw-land-ring" />
          </div>,
          document.body,
        )}
    </>
  );
}
