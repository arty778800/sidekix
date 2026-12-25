import { useEffect, useMemo, useRef, useState } from "react";
import "./islandFloating.css";
import { listen } from "@tauri-apps/api/event";
import {
  searchMessages,
  islandDropFiles,
  islandGetState,
  islandMediaCommand,
  islandOpenBuddy,
  islandOpenSidekix,
  islandSetExpanded,
  islandSetHitRect,
  islandLogClient,
  type SearchHit,
  type IslandBuddy,
  type IslandBuddyPhase,
  type IslandSnapshot,
} from "./api";

// Pre-baked character stills (same art as Settings > Companion), bundled by Vite so the
// Dynamic Island shows each buddy's real character instead of a generic shape.
const islandPreviewFiles = import.meta.glob("./assets/previews/*.png", {
  eager: true,
  query: "?url",
  import: "default",
}) as Record<string, string>;
const ISLAND_PREVIEWS = new Map<string, string>();
for (const [path, url] of Object.entries(islandPreviewFiles)) {
  const name = path.split("/").pop()?.replace(/\.png$/, "");
  if (name) ISLAND_PREVIEWS.set(name, url);
}

function islandCharacterStill(skin: string): string | undefined {
  const s = skin.trim().toLowerCase();
  if (s === "visi") return ISLAND_PREVIEWS.get("visi__visitor");
  return ISLAND_PREVIEWS.get(s);
}

const DEFAULT_CANVAS_WIDTH = 560;
const DEFAULT_CANVAS_HEIGHT = 388;

type IslandEnergyMode =
  | "idle"
  | "working"
  | "listening"
  | "speaking"
  | "approval"
  | "question"
  | "done"
  | "error";

function formatElapsed(sinceMs: number | null | undefined, nowMs: number): string {
  if (!sinceMs || nowMs < sinceMs) return "0:00";
  const secs = Math.max(0, Math.floor((nowMs - sinceMs) / 1000));
  const m = Math.floor(secs / 60);
  const s = secs % 60;
  return `${m}:${s < 10 ? "0" : ""}${s}`;
}

function parseHexRgb(hex: string): [number, number, number] | null {
  const clean = hex.replace("#", "").trim();
  if (clean.length !== 6 && clean.length !== 3) return null;
  const full =
    clean.length === 3
      ? clean
          .split("")
          .map((c) => c + c)
          .join("")
      : clean;
  const r = parseInt(full.slice(0, 2), 16);
  const g = parseInt(full.slice(2, 4), 16);
  const b = parseInt(full.slice(4, 6), 16);
  if (Number.isNaN(r) || Number.isNaN(g) || Number.isNaN(b)) return null;
  return [r, g, b];
}

function rgbToHex(r: number, g: number, b: number): string {
  const clamp = (n: number) => Math.max(0, Math.min(255, Math.round(n)));
  return (
    "#" +
    [clamp(r), clamp(g), clamp(b)]
      .map((v) => v.toString(16).padStart(2, "0"))
      .join("")
  );
}

function hexToHsl(hex: string): [number, number, number] {
  const rgb = parseHexRgb(hex) ?? [255, 92, 71];
  const r = rgb[0] / 255;
  const g = rgb[1] / 255;
  const b = rgb[2] / 255;
  const max = Math.max(r, g, b);
  const min = Math.min(r, g, b);
  const l = (max + min) / 2;
  if (max === min) return [0, 0, l];
  const d = max - min;
  const s = l > 0.5 ? d / (2 - max - min) : d / (max + min);
  let h = 0;
  if (max === r) h = (g - b) / d + (g < b ? 6 : 0);
  else if (max === g) h = (b - r) / d + 2;
  else h = (r - g) / d + 4;
  return [h * 60, s, l];
}

function hslToHex(h: number, s: number, l: number): string {
  const hn = ((h % 360) + 360) % 360;
  const c = (1 - Math.abs(2 * l - 1)) * s;
  const x = c * (1 - Math.abs(((hn / 60) % 2) - 1));
  const m = l - c / 2;
  let r = 0;
  let g = 0;
  let b = 0;
  if (hn < 60) [r, g, b] = [c, x, 0];
  else if (hn < 120) [r, g, b] = [x, c, 0];
  else if (hn < 180) [r, g, b] = [0, c, x];
  else if (hn < 240) [r, g, b] = [0, x, c];
  else if (hn < 300) [r, g, b] = [x, 0, c];
  else [r, g, b] = [c, 0, x];
  return rgbToHex((r + m) * 255, (g + m) * 255, (b + m) * 255);
}

function shiftHueVivid(hex: string, deg: number): string {
  const [h, s, l] = hexToHsl(hex);
  if (s < 0.12) return "#38bdf8";
  return hslToHex(h + deg, Math.min(0.96, Math.max(0.76, s + 0.1)), Math.min(0.66, Math.max(0.52, l)));
}

function tintTowardWhite(hex: string, amount: number): string {
  const rgb = parseHexRgb(hex) ?? [255, 92, 71];
  return rgbToHex(
    rgb[0] + (255 - rgb[0]) * amount,
    rgb[1] + (255 - rgb[1]) * amount,
    rgb[2] + (255 - rgb[2]) * amount,
  );
}

function deriveAuraColors(
  activeBuddies: IslandBuddy[],
  mode: IslandEnergyMode,
  fallbackColor: string,
): { c1: string; c2: string; c3: string } {
  const lead = activeBuddies[0];
  const second = activeBuddies[1];
  const leadColor = lead?.color || fallbackColor || "#ff5c47";

  if (mode === "listening") {
    return { c1: "#38bdf8", c2: leadColor, c3: "#e0f2fe" };
  }
  if (mode === "approval") {
    return { c1: "#fbbf24", c2: "#f59e0b", c3: "#fef3c7" };
  }
  if (mode === "question") {
    return { c1: "#38bdf8", c2: "#818cf8", c3: "#e0f2fe" };
  }
  if (mode === "done") {
    return { c1: "#34d399", c2: "#4ade80", c3: "#d1fae5" };
  }
  if (mode === "error") {
    return { c1: "#f87171", c2: "#fb7185", c3: "#fee2e2" };
  }

  const c1 = leadColor;
  const c2 =
    second && second.color.toLowerCase() !== leadColor.toLowerCase()
      ? second.color
      : shiftHueVivid(leadColor, 44);
  const c3 = tintTowardWhite(c1, 0.72);
  return { c1, c2, c3 };
}

function deriveEnergyMode(activeBuddies: IslandBuddy[]): IslandEnergyMode {
  if (activeBuddies.length === 0) return "idle";
  if (activeBuddies.some((b) => b.phase === "waiting_approval")) return "approval";
  if (activeBuddies.some((b) => b.phase === "question")) return "question";
  if (activeBuddies.some((b) => b.phase === "listening")) return "listening";
  if (
    activeBuddies.some(
      (b) =>
        b.phase === "thinking" ||
        b.phase === "working" ||
        b.phase === "tool" ||
        b.phase === "transcribing",
    )
  ) {
    return "working";
  }
  if (activeBuddies.some((b) => b.phase === "speaking")) return "speaking";
  if (activeBuddies.some((b) => b.phase === "error")) return "error";
  if (activeBuddies.some((b) => b.phase === "done")) return "done";
  return "idle";
}

function isLightHex(hex: string): boolean {
  const rgb = parseHexRgb(hex);
  if (!rgb) return false;
  const lum = (0.299 * rgb[0] + 0.587 * rgb[1] + 0.114 * rgb[2]) / 255;
  return lum > 0.72;
}

function skinShapeKind(skin: string): "cube" | "fluffy" | "pill" | "cat" | "blob" {
  const s = skin.toLowerCase();
  if (s.startsWith("cat-")) return "cat";
  if (s.startsWith("inok")) return "cube";
  if (s.includes("fluffy") || s === "tama") return "fluffy";
  if (s.startsWith("grok")) return "pill";
  return "blob";
}

function phaseLabel(phase: IslandBuddyPhase): string {
  switch (phase) {
    case "listening":
      return "Listening";
    case "transcribing":
      return "Transcribing";
    case "thinking":
      return "Thinking";
    case "working":
      return "Working";
    case "tool":
      return "Running tool";
    case "speaking":
      return "Speaking";
    case "waiting_approval":
      return "Needs your OK";
    case "question":
      return "Question";
    case "done":
      return "Done";
    case "error":
      return "Error";
    default:
      return "Ready";
  }
}

interface IslandBuddyAvatarProps {
  skin: string;
  color: string;
  phase: IslandBuddyPhase;
  size: "sm" | "md";
  cursorX?: number;
  cursorY?: number;
  blinking?: boolean;
}

function IslandBuddyAvatar({
  skin,
  color,
  phase,
  size,
  cursorX = 0,
  cursorY = 0,
  blinking = false,
}: IslandBuddyAvatarProps) {
  const still = islandCharacterStill(skin);
  const shape = skinShapeKind(skin);
  const isCat = shape === "cat";
  const isTabbyCat = isCat && skin.toLowerCase().includes("tabby");
  const catFur = isTabbyCat ? "#ea7c30" : "#141418";
  const catInnerEar = isTabbyCat ? "#f7b29c" : "#7a4d62";
  const catEyeColor = isTabbyCat ? "#34d399" : "#e9b53a";
  const eyeFill = isCat ? catEyeColor : isLightHex(color) ? "#14161c" : "#ffffff";
  const px = size === "sm" ? 20 : 30;
  const isIdle = phase === "idle";
  const isDone = phase === "done";
  const isActiveWork =
    phase === "thinking" ||
    phase === "working" ||
    phase === "tool" ||
    phase === "transcribing";

  const idleShiftX = isIdle ? +(cursorX * 1.9).toFixed(2) : 0;
  const idleShiftY = isIdle ? +(cursorY * 1.4).toFixed(2) : 0;

  return (
    <span
      className={`island-avatar is-size-${size} is-phase-${phase}${blinking ? " is-blinking" : ""}`}
      style={{
        width: `${px}px`,
        height: `${px}px`,
        ["--buddy-color" as string]: color,
      }}
      aria-hidden="true"
    >
      {phase === "listening" && <span className="island-avatar-ring is-listening" />}
      {phase === "waiting_approval" && <span className="island-avatar-ring is-approval" />}
      {phase === "question" && <span className="island-avatar-ring is-question" />}

      {still ? (
        <img
          className="island-avatar-svg island-avatar-still"
          src={still}
          alt=""
          draggable={false}
          width={px}
          height={px}
          style={{ width: px, height: px, objectFit: "contain", display: "block" }}
        />
      ) : (
      <svg className="island-avatar-svg" viewBox="0 0 32 32" width={px} height={px}>
        <defs>
          <linearGradient id={`gloss-${size}-${skin}`} x1="0" y1="0" x2="0" y2="1">
            <stop offset="0%" stopColor="#ffffff" stopOpacity="0.34" />
            <stop offset="48%" stopColor="#ffffff" stopOpacity="0.04" />
            <stop offset="100%" stopColor="#000000" stopOpacity="0.18" />
          </linearGradient>
        </defs>

        {shape === "cube" ? (
          <>
            <rect x="3" y="4" width="26" height="24" rx="7.5" fill={color} />
            <rect x="3" y="4" width="26" height="24" rx="7.5" fill={`url(#gloss-${size}-${skin})`} />
          </>
        ) : shape === "fluffy" ? (
          <>
            <circle cx="16" cy="16" r="11" fill={color} />
            <circle cx="9.5" cy="10.5" r="5" fill={color} />
            <circle cx="22.5" cy="10.5" r="5" fill={color} />
            <circle cx="8" cy="18" r="4.6" fill={color} />
            <circle cx="24" cy="18" r="4.6" fill={color} />
            <circle cx="16" cy="16" r="11" fill={`url(#gloss-${size}-${skin})`} />
          </>
        ) : shape === "cat" ? (
          <>
            {/* Crisp mini cat head with pointy ears and subtle sticker-white rim */}
            <path
              d="M6.2 14.5 L5.4 5.2 Q5.4 3.7 7.1 4.4 L12.8 8.3 Q16 7.5 19.2 8.3 L24.9 4.4 Q26.6 3.7 26.6 5.2 L25.8 14.5 A11.4 10.2 0 1 1 6.2 14.5 Z"
              fill={catFur}
              stroke="#f8f8f5"
              strokeWidth="1.35"
              strokeLinejoin="round"
            />
            <polygon points="7.5,11.6 7.2,6.4 11.4,9.1" fill={catInnerEar} opacity="0.9" />
            <polygon points="24.5,11.6 24.8,6.4 20.6,9.1" fill={catInnerEar} opacity="0.9" />
            {isTabbyCat && (
              <ellipse cx="16" cy="22.8" rx="4.4" ry="2.8" fill="#fff2df" opacity="0.92" />
            )}
            <path d="M14.9 19.7 L17.1 19.7 L16 21.1 Z" fill={isTabbyCat ? "#f07b8c" : "#e091a7"} />
          </>
        ) : shape === "pill" ? (
          <>
            <rect x="4" y="3" width="24" height="26" rx="11" fill={color} />
            <rect x="4" y="3" width="24" height="26" rx="11" fill={`url(#gloss-${size}-${skin})`} />
          </>
        ) : (
          <>
            <circle cx="16" cy="16" r="12.5" fill={color} />
            <circle cx="16" cy="16" r="12.5" fill={`url(#gloss-${size}-${skin})`} />
          </>
        )}

        <g
          className={`island-avatar-eyes${isActiveWork ? " is-giddy-look" : ""}`}
          style={
            isIdle
              ? { transform: `translate(${idleShiftX}px, ${idleShiftY}px)` }
              : undefined
          }
        >
          {isDone ? (
            <>
              <path
                d="M9.6 15.8 Q11.8 12.8 14 15.8"
                fill="none"
                stroke={eyeFill}
                strokeWidth="2.1"
                strokeLinecap="round"
              />
              <path
                d="M18 15.8 Q20.2 12.8 22.4 15.8"
                fill="none"
                stroke={eyeFill}
                strokeWidth="2.1"
                strokeLinecap="round"
              />
            </>
          ) : phase === "error" ? (
            <>
              <path
                d="M10 13 L13.8 16.8 M13.8 13 L10 16.8"
                stroke={eyeFill}
                strokeWidth="1.9"
                strokeLinecap="round"
              />
              <path
                d="M18.2 13 L22 16.8 M22 13 L18.2 16.8"
                stroke={eyeFill}
                strokeWidth="1.9"
                strokeLinecap="round"
              />
            </>
          ) : (
            <>
              <rect
                className="island-avatar-eye"
                x="10.2"
                y="12.3"
                width="3.4"
                height="5.4"
                rx="1.7"
                fill={eyeFill}
              />
              <rect
                className="island-avatar-eye"
                x="18.4"
                y="12.3"
                width="3.4"
                height="5.4"
                rx="1.7"
                fill={eyeFill}
              />
            </>
          )}
        </g>

        {(isActiveWork || isDone) && (
          <path
            d="M13.8 21.2 Q16 23.1 18.2 21.2"
            fill="none"
            stroke={eyeFill}
            strokeWidth="1.5"
            strokeLinecap="round"
            opacity="0.78"
          />
        )}
      </svg>
      )}
    </span>
  );
}

export function IslandApp() {
  const [snap, setSnap] = useState<IslandSnapshot | null>(null);
  const [nowMs, setNowMs] = useState(() => Date.now());
  const [query, setQuery] = useState("");
  const [hits, setHits] = useState<SearchHit[]>([]);
  const [searching, setSearching] = useState(false);
  const [searchFocused, setSearchFocused] = useState(false);
  const [dropActive, setDropActive] = useState(false);
  const [cursor, setCursor] = useState({ dx: 0, dy: 0 });
  const [blinking, setBlinking] = useState(false);
  const [doneSeq, setDoneSeq] = useState(0);
  const prevEnergyRef = useRef<IslandEnergyMode>("idle");
  const prevDoneUpdatedRef = useRef<number>(0);
  const lastPeekRef = useRef<{
    id: string;
    name: string;
    color: string;
    phase: IslandBuddyPhase;
    text: string;
  } | null>(null);
  const searchInputRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    document.documentElement.classList.add("island-root-doc");
    document.body.classList.add("island-root-doc");
    void islandGetState()
      .then(setSnap)
      .catch((err) => {
        void islandLogClient(`island_get_state failed: ${String(err)}`).catch(() => undefined);
      });

    const cleanups: (() => void)[] = [];
    let dead = false;
    const track = (p: Promise<() => void>, name: string) => {
      p.then((stop) => {
        if (dead) stop();
        else cleanups.push(stop);
        if (name === "island-state") {
          void islandLogClient("ipc listener island-state ok").catch(() => undefined);
        }
      }).catch((err) => {
        void islandLogClient(`ipc listener ${name} failed: ${String(err)}`).catch(() => undefined);
      });
    };

    track(
      listen<IslandSnapshot>("island-state", (event) => {
        setSnap(event.payload);
      }),
      "island-state",
    );

    track(
      listen<{ dx: number; dy: number }>("island-cursor", (event) => {
        setCursor(event.payload);
      }),
      "island-cursor",
    );

    track(
      listen<{ paths?: string[] }>("tauri://drag-enter", () => {
        setDropActive(true);
        void islandSetExpanded(true);
      }),
      "drag-enter",
    );
    track(listen("tauri://drag-leave", () => setDropActive(false)), "drag-leave");
    track(
      listen<{ paths?: string[] }>("tauri://drag-drop", (event) => {
        setDropActive(false);
        const paths = event.payload?.paths ?? [];
        if (paths.length > 0) {
          void islandDropFiles(paths);
        }
      }),
      "drag-drop",
    );

    return () => {
      dead = true;
      cleanups.forEach((fn) => fn());
    };
  }, []);

  useEffect(() => {
    let blinkTimer: number | null = null;
    let unblinkTimer: number | null = null;
    const schedule = () => {
      const wait = 3600 + Math.floor(Math.random() * 2600);
      blinkTimer = window.setTimeout(() => {
        setBlinking(true);
        unblinkTimer = window.setTimeout(() => {
          setBlinking(false);
          schedule();
        }, 130);
      }, wait);
    };
    schedule();
    return () => {
      if (blinkTimer !== null) window.clearTimeout(blinkTimer);
      if (unblinkTimer !== null) window.clearTimeout(unblinkTimer);
    };
  }, []);

  const activeBuddies = snap?.state.activeBuddies ?? [];
  const leadBuddy = activeBuddies[0] ?? null;
  const energyMode = useMemo(() => deriveEnergyMode(activeBuddies), [activeBuddies]);

  useEffect(() => {
    const prev = prevEnergyRef.current;
    prevEnergyRef.current = energyMode;
    const latestDoneTs = leadBuddy?.updatedAtMs ?? 0;
    if (
      energyMode === "done" &&
      (prev !== "done" || latestDoneTs !== prevDoneUpdatedRef.current)
    ) {
      prevDoneUpdatedRef.current = latestDoneTs;
      setDoneSeq((n) => n + 1);
    }
  }, [energyMode, leadBuddy?.updatedAtMs]);

  const hasWorkingBuddy =
    snap?.state.working ||
    activeBuddies.some(
      (b) =>
        b.phase === "listening" ||
        b.phase === "transcribing" ||
        b.phase === "thinking" ||
        b.phase === "working" ||
        b.phase === "tool" ||
        b.phase === "speaking",
    );

  useEffect(() => {
    if (!hasWorkingBuddy) return;
    setNowMs(Date.now());
    const id = window.setInterval(() => setNowMs(Date.now()), 500);
    return () => window.clearInterval(id);
  }, [hasWorkingBuddy]);

  useEffect(() => {
    const trimmed = query.trim();
    if (!trimmed || !snap?.state.expanded) {
      setHits([]);
      setSearching(false);
      return;
    }
    setSearching(true);
    const id = window.setTimeout(() => {
      void searchMessages(trimmed, 4)
        .then((res) => setHits(res))
        .catch(() => setHits([]))
        .finally(() => setSearching(false));
    }, 110);
    return () => window.clearTimeout(id);
  }, [query, snap?.state.expanded]);

  useEffect(() => {
    if (!snap?.state.expanded) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        setSearchFocused(false);
        setQuery("");
        searchInputRef.current?.blur();
        void islandSetExpanded(false);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [snap?.state.expanded]);

  const status = snap?.state.status ?? "idle";
  const expanded = snap?.state.expanded ?? false;
  const peekActive = Boolean(snap?.state.peekActive) && !expanded && activeBuddies.length > 0;
  const enabled = snap?.state.enabled ?? false;
  const media = snap?.state.media ?? null;
  const mediaPlaying = Boolean(media?.playing);
  const primaryBuddy = snap?.state.primaryBuddy ?? {
    id: "main",
    name: "Grok",
    skin: "inok-coral",
    color: "#ff5c47",
  };
  const hasNotch = snap?.geometry.hasNotch ?? false;
  const notchWidth = snap?.geometry.notchWidth ?? 186;
  const notchHeight = snap?.geometry.notchHeight ?? 32;
  const canvasWidth = snap?.geometry.canvasWidth ?? DEFAULT_CANVAS_WIDTH;
  const canvasHeight = snap?.geometry.canvasHeight ?? DEFAULT_CANVAS_HEIGHT;

  if (peekActive && leadBuddy) {
    lastPeekRef.current = {
      id: leadBuddy.id,
      name: leadBuddy.name,
      color: leadBuddy.color,
      phase: leadBuddy.phase,
      text: leadBuddy.statusText || phaseLabel(leadBuddy.phase),
    };
  }
  const peekDisplay = peekActive && leadBuddy
    ? lastPeekRef.current
    : !expanded
      ? lastPeekRef.current
      : null;

  const auraColors = useMemo(
    () => deriveAuraColors(activeBuddies, energyMode, primaryBuddy.color),
    [activeBuddies, energyMode, primaryBuddy.color],
  );

  const isHiddenIdle =
    !expanded &&
    status === "idle" &&
    activeBuddies.length === 0 &&
    !snap?.state.working;

  const pinned = searchFocused || query.trim().length > 0 || dropActive;

  const capsuleDims = useMemo(() => {
    if (expanded) {
      const topPad = hasNotch ? notchHeight + 12 : 12;
      const buddyRows = activeBuddies.length > 0 ? Math.min(activeBuddies.length, 3) : 0;
      const buddyStageH = buddyRows > 0 ? 18 + buddyRows * 46 : 46;
      const mediaH = media ? 52 : 0;
      const searchH = 42;
      const hitsH = query.trim().length > 0 ? Math.min(Math.max(hits.length, 1), 3) * 32 + 6 : 0;
      const dropH = dropActive ? 42 : 0;
      const h = Math.min(
        topPad + buddyStageH + mediaH + searchH + hitsH + dropH + 20,
        canvasHeight - 28,
      );
      return { width: 448, height: h };
    }

    const extraBuddies = Math.min(Math.max(activeBuddies.length - 1, 0), 2);
    const peekH = peekActive ? 36 : 0;

    if (hasNotch) {
      if (status === "approval" || status === "question" || status === "failed" || status === "unread") {
        return {
          width: Math.min(Math.max(notchWidth + 152 + extraBuddies * 18, 316), 444),
          height: notchHeight + peekH,
        };
      }
      if (status === "working" || status === "done" || activeBuddies.length > 0) {
        return {
          width: Math.min(Math.max(notchWidth + 136 + extraBuddies * 20, 300), 440),
          height: notchHeight + peekH,
        };
      }
      if (mediaPlaying) {
        return {
          width: Math.min(Math.max(notchWidth + 124, 284), 400),
          height: notchHeight,
        };
      }
      return {
        width: Math.min(Math.max(notchWidth + 62, 224), 304),
        height: notchHeight,
      };
    }

    if (status === "approval" || status === "question" || status === "failed" || status === "unread") {
      return { width: 300, height: 34 + peekH };
    }
    if (status === "working" || status === "done" || activeBuddies.length > 0) {
      return { width: 284 + extraBuddies * 18, height: 34 + peekH };
    }
    if (mediaPlaying) {
      return { width: 244, height: 30 };
    }
    return { width: 190, height: 30 };
  }, [
    expanded,
    hasNotch,
    notchWidth,
    notchHeight,
    canvasHeight,
    status,
    activeBuddies.length,
    peekActive,
    media,
    mediaPlaying,
    query,
    hits.length,
    dropActive,
  ]);

  useEffect(() => {
    if (!enabled) return;
    const x = Math.round((canvasWidth - capsuleDims.width) / 2);
    const y = (hasNotch ? notchHeight : 32) + 11;
    void islandSetHitRect(
      { x, y, width: capsuleDims.width, height: capsuleDims.height },
      pinned,
    ).catch(() => undefined);
  }, [enabled, canvasWidth, capsuleDims.width, capsuleDims.height, hasNotch, notchHeight, pinned]);

  const handleCompactClick = () => {
    if (!snap) return;
    if (status === "approval" || status === "question") {
      const firstNeeds = activeBuddies.find(
        (b) => b.phase === "waiting_approval" || b.phase === "question",
      );
      if (firstNeeds) {
        void islandOpenBuddy(firstNeeds.id);
      } else {
        void islandOpenSidekix(status);
      }
      return;
    }
    void islandSetExpanded(!expanded);
  };

  const handleCollapse = () => {
    setSearchFocused(false);
    setQuery("");
    searchInputRef.current?.blur();
    void islandSetExpanded(false);
  };

  if (!snap || !enabled) {
    return (
      <div
        className="island-canvas"
        style={{ width: `${canvasWidth}px`, height: `${canvasHeight}px` }}
      />
    );
  }

  const badgeCount =
    status === "approval"
      ? Math.max(snap.state.approvals, activeBuddies.filter((b) => b.phase === "waiting_approval").length)
      : status === "question"
        ? Math.max(snap.state.questions, activeBuddies.filter((b) => b.phase === "question").length)
        : status === "unread"
          ? snap.state.unread
          : 0;

  const compactBuddies: IslandBuddy[] = activeBuddies.slice(0, 3);
  const peekIsLive =
    peekDisplay &&
    (peekDisplay.phase === "listening" ||
      peekDisplay.phase === "transcribing" ||
      peekDisplay.phase === "thinking" ||
      peekDisplay.phase === "working" ||
      peekDisplay.phase === "tool" ||
      peekDisplay.phase === "speaking");

  return (
    <div
      className={`island-canvas is-floating${hasNotch ? " has-notch" : " no-notch"}`}
      style={{
        width: `${canvasWidth}px`,
        height: `${canvasHeight}px`,
        ["--island-float-top" as string]: `${(hasNotch ? notchHeight : 32) + 11}px`,
      }}
    >
      <div
        className={`island-capsule-wrap is-${status}${expanded ? " is-expanded" : ""}${peekActive ? " is-peeking" : ""}${isHiddenIdle ? " is-hidden-idle" : ""}${dropActive ? " is-drop" : ""}`}
        data-energy={energyMode}
        style={{
          width: `${capsuleDims.width}px`,
          height: `${capsuleDims.height}px`,
          ["--island-c1" as string]: auraColors.c1,
          ["--island-c2" as string]: auraColors.c2,
          ["--island-c3" as string]: auraColors.c3,
          ["--primary-buddy-color" as string]: primaryBuddy.color,
        }}
      >
        <div className="island-energy-halo" aria-hidden="true" />
        <div className="island-energy-rim-clip" aria-hidden="true">
          <div className="island-energy-rim" />
        </div>
        {energyMode === "done" && doneSeq > 0 && (
          <div key={doneSeq} className="island-energy-rim-clip is-done-ripple-clip" aria-hidden="true">
            <div className="island-done-ripple" />
          </div>
        )}

        {hasNotch && (
          <>
            <svg className="island-ear island-ear-left" viewBox="0 0 12 12" shapeRendering="geometricPrecision" aria-hidden="true">
              <path d="M 12 0 L 0 0 C 6.627 0 12 5.373 12 12 Z" fill="#000000" />
            </svg>
            <svg className="island-ear island-ear-right" viewBox="0 0 12 12" shapeRendering="geometricPrecision" aria-hidden="true">
              <path d="M 0 0 L 12 0 C 5.373 0 0 5.373 0 12 Z" fill="#000000" />
            </svg>
          </>
        )}

        <div className="island-capsule">
          <div className="island-energy-sheen" aria-hidden="true" />

          <div
            className="island-wing-bar"
            style={{ height: `${hasNotch ? notchHeight : 32}px` }}
            onClick={handleCompactClick}
          >
            <div className="island-wing island-wing-left">
              {compactBuddies.length > 0 ? (
                <div className="island-buddy-stack" aria-label="Active Sidekix">
                  {compactBuddies.map((b) => (
                    <IslandBuddyAvatar
                      key={b.id}
                      skin={b.skin}
                      color={b.color}
                      phase={b.phase}
                      size="sm"
                      blinking={blinking}
                    />
                  ))}
                </div>
              ) : (
                <div className="island-buddy-stack" aria-label={`${primaryBuddy.name} ready`}>
                  <IslandBuddyAvatar
                    skin={primaryBuddy.skin}
                    color={primaryBuddy.color}
                    phase="idle"
                    size="sm"
                    cursorX={cursor.dx}
                    cursorY={cursor.dy}
                    blinking={blinking}
                  />
                </div>
              )}
            </div>

            {hasNotch && (
              <div
                className="island-notch-spacer"
                style={{ width: `${Math.max(notchWidth - 6, 120)}px` }}
                aria-hidden="true"
              />
            )}

            <div className="island-wing island-wing-right">
              {energyMode === "listening" ? (
                <span className="island-voice-eq" aria-label="Listening">
                  <span className="island-voice-eq-bar" />
                  <span className="island-voice-eq-bar" />
                  <span className="island-voice-eq-bar" />
                  <span className="island-voice-eq-bar" />
                </span>
              ) : status === "working" ? (
                <span className="island-timer-wrap">
                  <span className="island-live-pulse" />
                  <span className="island-timer">
                    {formatElapsed(snap.state.workingSinceMs ?? leadBuddy?.startedAtMs, nowMs)}
                  </span>
                </span>
              ) : status === "done" ? (
                <span className="island-badge is-done" aria-label="Done">✓</span>
              ) : badgeCount > 0 ? (
                <span className={`island-badge is-${status}`}>{badgeCount}</span>
              ) : status === "failed" ? (
                <span className="island-badge is-failed">!</span>
              ) : mediaPlaying ? (
                <span className="island-eq" aria-label="Playing music">
                  <span className="island-eq-bar" />
                  <span className="island-eq-bar" />
                  <span className="island-eq-bar" />
                </span>
              ) : (
                <span className={`island-dot is-${status}`} />
              )}
            </div>
          </div>

          {peekDisplay && (
            <button
              type="button"
              className={`island-peek-strip${peekActive ? " is-visible" : ""}`}
              onClick={() => peekActive && void islandOpenBuddy(peekDisplay.id)}
              tabIndex={peekActive ? 0 : -1}
              aria-hidden={!peekActive}
              title={`Open ${peekDisplay.name}`}
            >
              <span
                className={`island-peek-dot${peekIsLive ? " is-live" : ""}`}
                style={{ background: peekDisplay.color, color: peekDisplay.color }}
                aria-hidden="true"
              />
              <span className="island-peek-name">{peekDisplay.name}</span>
              <span className="island-peek-sep">·</span>
              <span className="island-peek-text">{peekDisplay.text}</span>
            </button>
          )}

          <div
            className={`island-drawer${expanded ? " is-open" : ""}`}
            style={{ paddingTop: `${hasNotch ? notchHeight + 12 : 12}px` }}
          >
            {activeBuddies.length > 0 ? (
              <div className="island-buddy-stage">
                <div className="island-stage-bar">
                  <span className="island-stage-title">
                    {activeBuddies.length === 1
                      ? "Active Sidekix"
                      : `${activeBuddies.length} Sidekix Active`}
                  </span>
                  <div className="island-header-actions">
                    <button
                      type="button"
                      className="island-close-btn"
                      onClick={handleCollapse}
                      title="Collapse"
                      aria-label="Collapse Dynamic Island"
                    >
                      ×
                    </button>
                  </div>
                </div>
                <div className="island-buddy-list">
                  {activeBuddies.slice(0, 3).map((b) => {
                    const isWork =
                      b.phase === "listening" ||
                      b.phase === "transcribing" ||
                      b.phase === "thinking" ||
                      b.phase === "working" ||
                      b.phase === "tool" ||
                      b.phase === "speaking";
                    const cardC2 = shiftHueVivid(b.color, 44);
                    return (
                      <button
                        key={b.id}
                        type="button"
                        className={`island-buddy-card is-phase-${b.phase}${isWork ? " is-working-card" : ""}`}
                        style={{
                          ["--card-c1" as string]: b.color,
                          ["--card-c2" as string]: cardC2,
                        }}
                        onClick={() => void islandOpenBuddy(b.id)}
                        title={`Open ${b.name} chat`}
                      >
                        <IslandBuddyAvatar
                          skin={b.skin}
                          color={b.color}
                          phase={b.phase}
                          size="md"
                          blinking={blinking}
                        />
                        <div className="island-buddy-meta">
                          <div className="island-buddy-row">
                            <span className="island-buddy-name">{b.name}</span>
                            <span className={`island-buddy-pill is-phase-${b.phase}`}>
                              {phaseLabel(b.phase)}
                            </span>
                          </div>
                          <span className="island-buddy-status">
                            {b.statusText || phaseLabel(b.phase)}
                          </span>
                        </div>
                        <div className="island-buddy-right">
                          {isWork ? (
                            <span className="island-buddy-elapsed">
                              {formatElapsed(b.startedAtMs, nowMs)}
                            </span>
                          ) : b.phase === "waiting_approval" ? (
                            <span className="island-buddy-cta is-approval">Review</span>
                          ) : b.phase === "done" ? (
                            <span className="island-buddy-check">✓</span>
                          ) : (
                            <span className="island-buddy-cta">Open</span>
                          )}
                        </div>
                        {isWork && <span className="island-card-scan" aria-hidden="true" />}
                      </button>
                    );
                  })}
                </div>
              </div>
            ) : (
              <div className="island-header">
                <div className="island-header-left">
                  <IslandBuddyAvatar
                    skin={primaryBuddy.skin}
                    color={primaryBuddy.color}
                    phase="idle"
                    size="md"
                    cursorX={cursor.dx}
                    cursorY={cursor.dy}
                    blinking={blinking}
                  />
                  <div className="island-idle-copy">
                    <span className="island-headline">{primaryBuddy.name} ready</span>
                    <span className="island-subline">Ask anything or drop a file here</span>
                  </div>
                </div>
                <div className="island-header-actions">
                  <button
                    type="button"
                    className={`island-open-btn${status === "approval" ? " is-approval" : ""}`}
                    onClick={() => void islandOpenSidekix(status)}
                  >
                    Open Sidekix
                  </button>
                  <button
                    type="button"
                    className="island-close-btn"
                    onClick={handleCollapse}
                    title="Collapse"
                    aria-label="Collapse Dynamic Island"
                  >
                    ×
                  </button>
                </div>
              </div>
            )}

            {media && (
              <div className="island-media-strip">
                <div className="island-media-meta">
                  <span className={`island-media-glyph${media.playing ? " is-playing" : ""}`} aria-hidden="true">
                    {media.playing ? (
                      <span className="island-eq is-sm">
                        <span className="island-eq-bar" />
                        <span className="island-eq-bar" />
                        <span className="island-eq-bar" />
                      </span>
                    ) : (
                      "♪"
                    )}
                  </span>
                  <div className="island-media-text">
                    <span className="island-media-title">{media.title}</span>
                    {media.artist && <span className="island-media-artist">{media.artist}</span>}
                  </div>
                </div>
                <div className="island-media-controls">
                  <button
                    type="button"
                    className="island-media-btn"
                    onClick={() => void islandMediaCommand("prev")}
                    title="Previous track"
                    aria-label="Previous track"
                  >
                    ⏮
                  </button>
                  <button
                    type="button"
                    className="island-media-btn is-primary"
                    onClick={() => void islandMediaCommand("toggle")}
                    title={media.playing ? "Pause" : "Play"}
                    aria-label={media.playing ? "Pause" : "Play"}
                  >
                    {media.playing ? "⏸" : "▶"}
                  </button>
                  <button
                    type="button"
                    className="island-media-btn"
                    onClick={() => void islandMediaCommand("next")}
                    title="Next track"
                    aria-label="Next track"
                  >
                    ⏭
                  </button>
                </div>
              </div>
            )}

            {dropActive && (
              <div className="island-drop-banner">Drop files to send straight to Sidekix</div>
            )}

            <div className="island-search-wrap">
              <span className="island-search-icon" aria-hidden="true">⌕</span>
              <input
                ref={searchInputRef}
                type="text"
                className="island-search-input"
                placeholder="Search Sidekix history…"
                value={query}
                onFocus={() => setSearchFocused(true)}
                onBlur={() => setSearchFocused(false)}
                onChange={(e) => setQuery(e.target.value)}
              />
              {query && (
                <button
                  type="button"
                  className="island-search-clear"
                  onClick={() => setQuery("")}
                  aria-label="Clear search"
                >
                  ×
                </button>
              )}
            </div>

            {query.trim().length > 0 && (
              <div className="island-hits">
                {searching && <div className="island-hit-empty">Searching…</div>}
                {!searching && hits.length === 0 && (
                  <div className="island-hit-empty">No matching messages</div>
                )}
                {!searching &&
                  hits.slice(0, 3).map((hit) => (
                    <button
                      key={hit.id}
                      type="button"
                      className="island-hit"
                      onClick={() => void islandOpenSidekix("search")}
                    >
                      <span className="island-hit-role">
                        {hit.role === "user" ? "You" : "Sidekix"}
                      </span>
                      <span className="island-hit-snippet">
                        {hit.snippet.replace(/<[^>]+>/g, "")}
                      </span>
                    </button>
                  ))}
              </div>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}

export default IslandApp;
