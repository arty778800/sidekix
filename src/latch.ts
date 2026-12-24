// v0.9.1 Snap to window + context chain: the page side.
//
// Drag a companion next to an app window and drop it: it suckers onto that window's edge and
// follows it (latch.rs). Every window in the chain is read when it is added (UI Automation text,
// or a picture when there is little text), so questions are answered about it right away.
// Shift- (or Ctrl-) drop onto another window, or "+ Add window", stacks more windows. The chain
// is a rolling window: newest content first into the token budget, the oldest dropped first.

import { invoke } from "@tauri-apps/api/core";

export type LatchSide = "left" | "right";

export interface LatchProbe {
  hwnd: number;
  side: LatchSide;
  frac: number;
  title: string;
  process: string;
  /** Shift or Ctrl was held at the drop. */
  add: boolean;
}

export interface WindowRead {
  hwnd: number;
  title: string;
  process: string;
  url: string | null;
  text: string;
  imageDataUrl: string | null;
}

export interface ChainItem {
  hwnd: number;
  title: string;
  process: string;
  url?: string | null;
  text?: string;
  imageDataUrl?: string | null;
  /** When the content was read (ms). 0: not yet. */
  readAt: number;
  /** The title changed since the read: read again before the next question. */
  dirty?: boolean;
  reading?: boolean;
  error?: string;
}

/** Total budget for window content in one question, in tokens (about 4 characters each). */
export const CHAIN_TOKEN_CAP = 24_000;
const CHARS_PER_TOKEN = 4;
/** Content older than this is read again before a question. */
export const STALE_MS = 90_000;

export const latchProbe = (preview: boolean) => invoke<LatchProbe | null>("latch_probe", { preview });
export const latchPreviewOff = () => invoke<void>("latch_preview_off");
export interface MeldPalette {
  body: string;
  hi: string;
  glow: string;
}

/** The goo colours for each companion: the blob is the companion melted down. */
const MELD_PALETTES: Record<string, MeldPalette> = {
  "grok-bot": { body: "#0b0b10", hi: "#5a5a6e", glow: "rgba(220, 225, 255, 0.35)" },
  "grok-green": { body: "#3f9a5c", hi: "#8fd9a5", glow: "rgba(89, 190, 119, 0.55)" },
  "grok-orange": { body: "#c47c26", hi: "#f6c27f", glow: "rgba(233, 153, 58, 0.55)" },
  "grok-white": { body: "#d9d9de", hi: "#ffffff", glow: "rgba(255, 255, 255, 0.5)" },
  "grok-pink": { body: "#c43a7c", hi: "#f59ac6", glow: "rgba(231, 72, 151, 0.55)" },
  "grok-blue": { body: "#2f66c4", hi: "#8fb4f8", glow: "rgba(66, 133, 244, 0.55)" },
  "grok-purple": { body: "#6b43c9", hi: "#bda4f8", glow: "rgba(137, 93, 243, 0.55)" },
  tama: { body: "#b9773f", hi: "#f3c995", glow: "rgba(255, 196, 120, 0.5)" },
  visi: { body: "#3b4fc8", hi: "#9fd8ff", glow: "rgba(160, 205, 255, 0.55)" },
  tension: { body: "#2a2630", hi: "#e8c9a6", glow: "rgba(240, 190, 140, 0.5)" },
  "wink-beats": { body: "#5d3fb3", hi: "#bda4ff", glow: "rgba(164, 132, 255, 0.55)" },
  "wink-crown": { body: "#274fa8", hi: "#f3d46b", glow: "rgba(110, 150, 255, 0.55)" },
  "wink-cat": { body: "#c04f84", hi: "#ffc2dc", glow: "rgba(255, 140, 190, 0.55)" },
  "cat-obsidian": { body: "#141418", hi: "#e9b53a", glow: "rgba(233, 181, 58, 0.5)" },
  "cat-tabby": { body: "#ea7c30", hi: "#fff2df", glow: "rgba(249, 115, 22, 0.55)" },
};

export function meldPalette(skin: string): MeldPalette {
  return MELD_PALETTES[skin] ?? MELD_PALETTES["grok-bot"];
}

/** Stick to a window and melt into it. Returns where the head sits in the companion window (CSS px). */
export const latchAttach = (hwnd: number, side: LatchSide, frac: number, palette?: MeldPalette) =>
  invoke<{ x: number; y: number }>("latch_attach", { hwnd, side, frac, palette: palette ?? null });

/** Melted look on the companion window: the 3D companion shrinks away into a blob head. */
export function setMeldLook(on: boolean, head?: { x: number; y: number }, palette?: MeldPalette) {
  const root = document.documentElement;
  if (head) {
    root.style.setProperty("--meld-x", `${head.x}px`);
    root.style.setProperty("--meld-y", `${head.y}px`);
  }
  if (palette) {
    root.style.setProperty("--meld-body", palette.body);
    root.style.setProperty("--meld-hi", palette.hi);
    root.style.setProperty("--meld-glow", palette.glow);
  }
  root.classList.toggle("is-melded", on);
}
export const latchDetach = () => invoke<void>("latch_detach");
export const latchHold = (hold: boolean) => invoke<void>("latch_hold", { hold });
export const latchWatch = (hwnds: number[]) => invoke<void>("latch_watch", { hwnds });
export const latchNextTarget = (exclude: number[]) =>
  invoke<{ hwnd: number; title: string; process: string } | null>("latch_next_target", { exclude });
export const latchRead = (hwnd: number) => invoke<WindowRead>("latch_read", { hwnd });

export function approxTokens(item: ChainItem) {
  return Math.ceil((item.text?.length ?? 0) / CHARS_PER_TOKEN) + (item.imageDataUrl && !(item.text ?? "").trim() ? 1000 : 0);
}

/** "Octopus - Wikipedia - Profile 1 - Microsoft Edge" → "Octopus - Wikipedia". */
export function cleanTitle(title: string) {
  return title
    .replace(/[\u200b\u200c\u200d\ufeff]/g, "")
    .replace(/\s+[-–—]\s+(?:Profile \d+\s+[-–—]\s+)?(?:Microsoft\s*Edge|Google Chrome|Mozilla Firefox|Brave)\s*$/i, "")
    .replace(/\s+/g, " ")
    .trim();
}

export function shortTitle(title: string, max = 34) {
  const t = cleanTitle(title) || "Window";
  return t.length > max ? `${t.slice(0, max - 1)}…` : t;
}

/**
 * The context block for one question: oldest window first, but the budget is filled newest
 * first, so when it runs out the oldest content is trimmed and then dropped. A picture goes
 * along only for the newest window that has no text.
 */
export function buildChainContext(chain: ChainItem[]): { text: string; image: string | null; dropped: number } {
  let budget = CHAIN_TOKEN_CAP * CHARS_PER_TOKEN;
  const parts: string[] = new Array(chain.length).fill("");
  let image: string | null = null;
  let dropped = 0;
  for (let i = chain.length - 1; i >= 0; i--) {
    const item = chain[i];
    const head = [`--- Window ${i + 1} of ${chain.length}: "${item.title || "untitled"}" (${item.process || "app"})`];
    if (item.url) head.push(`Address: ${item.url}`);
    const text = (item.text ?? "").trim();
    if (text && budget > 400) {
      const take = Math.min(text.length, budget);
      budget -= take;
      head.push(take < text.length ? `${text.slice(0, take)}\n[…rest trimmed to fit the context budget]` : text);
    } else if (!text && item.imageDataUrl && !image) {
      image = item.imageDataUrl;
      head.push("[No readable text; the attached picture shows this window.]");
    } else if (text) {
      dropped += 1;
      head.push("[Content dropped: the context budget is full and this is the oldest window.]");
    } else {
      head.push(item.error ? `[Could not read this window: ${item.error}]` : "[Not read yet.]");
    }
    parts[i] = head.join("\n");
  }
  const intro =
    chain.length > 1
      ? `I've stuck you to ${chain.length} windows on my screen (a context chain, oldest first). Here is their live content.`
      : "I've stuck you to a window on my screen. Here is its live content.";
  return {
    text: `${intro} Answer my question using it; if my question isn't about these windows, just answer normally.\n\n${parts.join("\n\n")}`,
    image,
    dropped,
  };
}

export interface WebLinkStatus {
  linked: boolean;
  owner: string;
  hwnd: number;
  port: number;
  targetId: string;
  title: string;
  url: string;
}

export interface ChromeLaunchInfo {
  port: number;
  url: string;
  alreadyRunning: boolean;
  message: string;
}

export const cdpLaunchChrome = (url?: string, newWindow = true) =>
  invoke<ChromeLaunchInfo>("cdp_launch_chrome", { url: url ?? null, newWindow });

export const cdpWebLinkStatus = () => invoke<WebLinkStatus>("cdp_web_link_status");

export const cdpRebind = () => invoke<WebLinkStatus>("cdp_rebind");
