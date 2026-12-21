// Libraries.dev distortion-waves style chat-open entrance, GPU-composited edition.
//
// The chat UI itself is never filtered or warped: no SVG feDisplacementMap / feTurbulence, no
// live filter: blur(), no per-frame script writes. This component only adds decorative overlay
// layers inside the panel and toggles one class; CSS keyframes animate transform + opacity only,
// so every frame is a compositor move of already-rasterized layers.
//   - open: a pre-feathered iridescent rainbow sheen (multi-stop gradients with soft alpha
//     fadeouts) sweeps across the panel in step with the companion rise (peekMorph RISE_MS 440),
//     then a silky iridescent glass-edge shimmer fades out as the panel settles;
//   - close: nothing is drawn here; the panel just scales/fades down with the companion.
// prefers-reduced-motion skips the sheen.

import { useEffect, useRef } from "react";

/** Rise 440 ms + a little settle for the edge shimmer. */
const OPEN_MS = 760;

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
      <div className="dw-sheen" />
      <div className="dw-rim" />
    </div>
  );
}
