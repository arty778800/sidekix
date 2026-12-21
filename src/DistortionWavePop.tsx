// Liquid-glass bloom for the chat-open entrance, GPU-composited.
//
// The chat UI itself is never filtered or warped. This component only adds decorative overlay
// layers inside the panel and toggles one class; CSS keyframes animate transform + opacity only.
//   - open: a soft radial iridescent bloom grows out of the companion anchor point (the middle of
//     the panel edge nearest the companion) while a delicate hairline prism rim shimmer settles
//     into the border beam;
//   - close: nothing is drawn here; the panel scales and fades uniformly with the companion.
// prefers-reduced-motion skips the bloom.

import { useEffect, useRef } from "react";

/** Bloom 480 ms, rim shimmer 640 ms. */
const OPEN_MS = 680;

export function DistortionWavePop({ open }: { open: boolean }) {
  const root = useRef<HTMLDivElement>(null);
  const wasOpen = useRef(false);

  useEffect(() => {
    const opening = open && !wasOpen.current;
    wasOpen.current = open;
    const el = root.current;
    if (!el) return;
    if (!open) {
      el.classList.remove("is-running");
      return;
    }
    if (!opening) return;
    if (window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    el.dataset.dir = document.querySelector(".app.is-up") ? "up" : "down";
    // Restart the CSS animations cleanly if a previous run is still finishing.
    el.classList.remove("is-running");
    void el.offsetWidth;
    el.classList.add("is-running");
    const done = window.setTimeout(() => el.classList.remove("is-running"), OPEN_MS);
    return () => window.clearTimeout(done);
  }, [open]);

  return (
    <div className="dw-pop" ref={root} aria-hidden="true" data-dir="up">
      <div className="dw-bloom" />
      <div className="dw-rim" />
    </div>
  );
}
