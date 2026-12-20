// Keeps the companion slot anchored to whichever window edge stays put while the window
// resizes between orb and chat, so he never flashes at the wrong spot while the layout
// variables catch up with the native resize.
//
// Chat opening upward (and closing back): the window's bottom edge stays put, so anchor the
// slot from the bottom. Chat opening downward: the top edge stays put, so keep top anchoring.
import { invoke } from "@tauri-apps/api/core";

interface Bounds {
  x: number;
  y: number;
  w: number;
  h: number;
  scale: number;
  areas: { x: number; y: number; w: number; h: number }[];
}

export function anchorSlotBottom(on: boolean) {
  document.documentElement.classList.toggle("slot-anchor-bottom", on);
}

/** Before opening chat from the orb: same rule as Rust chat_opens_up (lower half of the screen). */
export async function anchorSlotForChat() {
  try {
    const b = await invoke<Bounds>("orb_bounds");
    const cy = b.y + b.h / 2;
    const cx = b.x + b.w / 2;
    const area = b.areas.find((a) => cx >= a.x && cx < a.x + a.w && cy >= a.y && cy < a.y + a.h) ?? b.areas[0];
    if (!area) return;
    anchorSlotBottom(cy > area.y + area.h / 2);
  } catch {
    // Leave the current anchor if bounds are unavailable.
  }
}

/** Waits until WebView2 has applied the native window resize and committed two painted frames. */
export function waitForResizePaint(beforeHeight: number): Promise<void> {
  return new Promise((resolve) => {
    let done = false;
    const finish = () => {
      if (done) return;
      done = true;
      window.removeEventListener("resize", onResize);
      window.clearTimeout(hardTimer);
      window.clearTimeout(resizeTimer);
      resolve();
    };
    const twoFrames = () => {
      requestAnimationFrame(() => requestAnimationFrame(finish));
    };
    let painted = false;
    const trigger = () => {
      if (painted) return;
      painted = true;
      window.removeEventListener("resize", onResize);
      window.clearTimeout(resizeTimer);
      twoFrames();
    };
    const onResize = () => {
      if (window.innerHeight !== beforeHeight) trigger();
    };
    const hardTimer = window.setTimeout(finish, 180);
    const resizeTimer = window.setTimeout(trigger, 90);
    if (window.innerHeight !== beforeHeight) {
      trigger();
      return;
    }
    window.addEventListener("resize", onResize);
    requestAnimationFrame(() => {
      if (window.innerHeight !== beforeHeight) trigger();
    });
  });
}
