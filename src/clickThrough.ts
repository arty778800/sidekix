// HPA-170: report the interactive areas of the main companion and spawned sidekick (buddy-N)
// windows to Rust, which lets clicks on transparent parts of those windows pass through to the
// app behind. CSS pointer-events: none alone does not do that on macOS.
import { invoke } from "@tauri-apps/api/core";
import { WINDOW_LABEL } from "./buddyScope";

export interface HitRegion {
  x: number;
  y: number;
  w: number;
  h: number;
  circle: boolean;
}

const INTERACTIVE = [
  ".orb-hit",
  ".orb-panel",
  ".panel-resize",
  ".buddy-menu",
  ".perm-card",
  ".perm-stack",
  "[data-glass-toast]",
  "[data-slot='toast']",
  "[role='menu']",
  "[role='dialog']",
  "[role='alertdialog']",
  "button",
  "a[href]",
  "input",
  "textarea",
  "select",
  "[contenteditable='true']",
  "[role='button']",
  "[role='menuitem']",
].join(",");

function visible(el: Element): boolean {
  let node: Element | null = el;
  while (node && node instanceof HTMLElement) {
    const st = getComputedStyle(node);
    if (st.display === "none" || st.visibility === "hidden" || Number(st.opacity) < 0.05) return false;
    if (node !== el && st.pointerEvents === "none" && !(node as HTMLElement).matches?.(".orb-slot")) {
      // A pointer-events:none ancestor blocks children unless a child re-enables it.
      if (getComputedStyle(el).pointerEvents !== "auto") return false;
    }
    node = node.parentElement;
  }
  return true;
}

export function collectHitRegions(): HitRegion[] {
  const out: HitRegion[] = [];
  const seen = new Set<Element>();
  for (const el of Array.from(document.querySelectorAll(INTERACTIVE))) {
    if (seen.has(el)) continue;
    seen.add(el);
    // Skip elements inside a container already reported (panel, menu, card).
    if (el.parentElement?.closest(".orb-panel, .buddy-menu, .perm-card, [data-glass-toast], [role='menu']")) continue;
    if (!visible(el)) continue;
    const r = el.getBoundingClientRect();
    if (r.width < 2 || r.height < 2) continue;
    const circle = el.classList.contains("orb-hit");
    const pad = circle ? 0 : 2;
    out.push({ x: r.left - pad, y: r.top - pad, w: r.width + 2 * pad, h: r.height + 2 * pad, circle });
  }
  return out;
}

export function startClickThroughReporter(): () => void {
  if (!(WINDOW_LABEL === "main" || WINDOW_LABEL.startsWith("buddy-"))) return () => undefined;
  let last = "";
  let stopped = false;
  const report = () => {
    if (stopped) return;
    const regions = collectHitRegions();
    const key = JSON.stringify(regions.map((r) => [Math.round(r.x), Math.round(r.y), Math.round(r.w), Math.round(r.h), r.circle]));
    if (key === last) return;
    last = key;
    void invoke("companion_hit_regions", { regions }).catch(() => {
      last = "";
    });
  };
  const timer = window.setInterval(report, 150);
  const raf = window.requestAnimationFrame(report);
  window.addEventListener("resize", report);
  return () => {
    stopped = true;
    window.clearInterval(timer);
    window.cancelAnimationFrame(raf);
    window.removeEventListener("resize", report);
  };
}
