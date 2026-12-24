// Small still pictures of each companion for Settings > Companion (the Dot-style tile grid).
// WebGL companions (the fluffy friends, Visi, Tension) are drawn once, off screen, with the same
// renderers the desktop companion uses, then copied into a still image and torn down, so the
// picker never keeps extra WebGL contexts alive next to the companion on the desktop. SVG
// companions (Grok Bot, the Winkfold buddies) are drawn live, since they cost no WebGL.

import { useEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { Avatar, type AvatarShape } from "@winkfold/avatars";
import { CatPreview } from "../components/orb/CatCompanion";
import { Visi, createVisi, type FigureName } from "visi-react";
import { createAvatar } from "@bible-strong/avatar-web";
import { createFluffy } from "./fur/renderer";
import { Fabric } from "./tension/fabric";
import { InokRenderer, type InokVariant } from "./inok/renderer";
import { TENSION_MIX } from "./TensionFigure";
import type { Character } from "./registry";
import { GROK_BOT_SHAPES, watchGrokBotShape } from "./grokBotShapes";
import { DEFAULT_GROKBOT_COLOR, isLightColor, isModdableGrokBot, renderGrokBot3DSnapshot, type GrokBotMod } from "./GrokBot3DFigure";

// Pre-baked stills (src/assets/previews/*.png), rendered once with the exact same snapshot code
// below and bundled with the app, so the Settings > Companion grid paints every tile on the first
// frame instead of booting WebGL renderers one at a time (the fluffy friends alone took seconds).
const bakedFiles = import.meta.glob("../assets/previews/*.png", { eager: true, query: "?url", import: "default" }) as Record<
  string,
  string
>;
const baked = new Map<string, string>();
for (const [path, url] of Object.entries(bakedFiles)) {
  const name = path.split("/").pop()?.replace(/\.png$/, "");
  if (name) baked.set(name, url);
}
function bakedStill(character: Character, visiFigure: FigureName): string | null {
  const key = character.type === "visi" ? "visi__" + visiFigure : character.id;
  return baked.get(key) ?? null;
}
// Warm the browser image cache as soon as this module loads.
if (typeof Image !== "undefined") for (const url of baked.values()) { const img = new Image(); img.src = url; }

const stills = new Map<string, Promise<string | null>>();

const wait = (ms: number) => new Promise<void>((resolve) => window.setTimeout(resolve, ms));
const frame = () => new Promise<void>((resolve) => requestAnimationFrame(() => resolve()));

function offscreenHost(size: number) {
  const host = document.createElement("div");
  host.setAttribute("aria-hidden", "true");
  host.style.cssText = `position:fixed;left:-10000px;top:0;width:${size}px;height:${size}px;pointer-events:none;overflow:hidden;contain:strict`;
  document.body.appendChild(host);
  return host;
}

/** Copies stacked canvases into one still, cropped to the character with a little padding. */
function toStill(canvases: HTMLCanvasElement[]): string | null {
  const first = canvases.find((c) => c.width > 1 && c.height > 1);
  if (!first) return null;
  const w = first.width;
  const h = first.height;
  const flat = document.createElement("canvas");
  flat.width = w;
  flat.height = h;
  const ctx = flat.getContext("2d", { willReadFrequently: true });
  if (!ctx) return null;
  for (const c of canvases) if (c.width > 1 && c.height > 1) ctx.drawImage(c, 0, 0, w, h);
  let data: Uint8ClampedArray;
  try {
    data = ctx.getImageData(0, 0, w, h).data;
  } catch {
    return flat.toDataURL("image/png");
  }
  let minX = w, minY = h, maxX = -1, maxY = -1;
  for (let y = 0; y < h; y++) {
    for (let x = 0; x < w; x++) {
      if (data[(y * w + x) * 4 + 3] > 12) {
        if (x < minX) minX = x;
        if (x > maxX) maxX = x;
        if (y < minY) minY = y;
        if (y > maxY) maxY = y;
      }
    }
  }
  if (maxX < 0) return null;
  const bw = maxX - minX + 1;
  const bh = maxY - minY + 1;
  const side = Math.ceil(Math.max(bw, bh) * 1.12);
  const out = document.createElement("canvas");
  out.width = side;
  out.height = side;
  const octx = out.getContext("2d");
  if (!octx) return flat.toDataURL("image/png");
  octx.drawImage(flat, minX, minY, bw, bh, Math.round((side - bw) / 2), Math.round((side - bh) / 2), bw, bh);
  return out.toDataURL("image/png");
}

async function snapFluffy(id: string): Promise<string | null> {
  const host = offscreenHost(192);
  try {
    const f = createFluffy(
      host,
      { character: id, theme: "transparent", canTurn: false, canPoke: false, canHop: false, canPet: false, follow: false, vignette: 0 },
      { maxDpr: 2, prebuild: false, drop: false },
    );
    if (!f.ok) return null;
    try {
      await Promise.race([f.ready, wait(4000)]);
      await wait(700);
      f.debug.advance(0);
      const canvases = Array.from(host.querySelectorAll("canvas"));
      return toStill(canvases);
    } finally {
      f.dispose();
    }
  } finally {
    host.remove();
  }
}

async function snapVisi(figure: FigureName): Promise<string | null> {
  const host = offscreenHost(176);
  const root = createRoot(host);
  try {
    const visi = createVisi({ figure, restingMood: "calm", followPointer: false });
    root.render(
      <div style={{ position: "absolute", inset: 0 }}>
        <Visi visi={visi} still label="" />
      </div>,
    );
    await wait(250);
    await frame();
    return toStill(Array.from(host.querySelectorAll("canvas")));
  } finally {
    root.unmount();
    host.remove();
  }
}

async function snapTension(): Promise<string | null> {
  const host = offscreenHost(184);
  try {
    const canvas = document.createElement("canvas");
    canvas.width = canvas.height = 368;
    canvas.style.cssText = "width:100%;height:100%;display:block";
    host.appendChild(canvas);
    const sheet = new Fabric(canvas, { scale: 0.8 });
    try {
      sheet.touch("mix", TENSION_MIX.x, TENSION_MIX.y);
      sheet.pin(1.9);
      for (let t = 0; t < 1.6; t += 1 / 30) sheet.step(1 / 30, true, 1);
      sheet.render(TENSION_MIX.hue);
      return toStill([canvas]);
    } finally {
      sheet.dispose();
    }
  } finally {
    host.remove();
  }
}

async function snapInok(variant: InokVariant): Promise<string | null> {
  const host = offscreenHost(168);
  try {
    const canvas = document.createElement("canvas");
    canvas.width = canvas.height = 336;
    canvas.style.cssText = "width:100%;height:100%;display:block";
    host.appendChild(canvas);
    const renderer = new InokRenderer(canvas, variant);
    try {
      const yaw = variant === "coral" ? -0.24 : variant === "purple" ? 0.28 : -0.06;
      const pitch = variant === "coral" ? 0.16 : variant === "purple" ? -0.10 : 0.04;
      const roll = variant === "coral" ? -0.08 : variant === "purple" ? 0.06 : 0.0;
      renderer.render({
        time: 0,
        yaw,
        pitch,
        roll,
        bobY: 0,
        scale: 1,
        blink: 0,
        wink: 0,
        talk: 0,
        perk: 0,
        errorFlash: 0,
        happyGlow: 0,
      });
      return toStill([canvas]);
    } finally {
      renderer.dispose();
    }
  } finally {
    host.remove();
  }
}

// One WebGL snapshot at a time, so the picker never holds several contexts at once.
let queue: Promise<unknown> = Promise.resolve();
function enqueue<T>(job: () => Promise<T>): Promise<T> {
  const run = queue.then(job, job);
  queue = run.catch(() => undefined);
  return run;
}

export function companionStill(character: Character, visiFigure: FigureName): Promise<string | null> {
  const key = character.type === "visi" ? `visi:${visiFigure}` : character.id;
  let pending = stills.get(key);
  if (!pending) {
    pending = enqueue(async () => {
      try {
        if (character.type === "fluffy" && character.fluffy) return await snapFluffy(character.fluffy);
        if (character.type === "visi") return await snapVisi(visiFigure);
        if (character.type === "tension") return await snapTension();
        if (character.type === "inok" && character.inokVariant) return await snapInok(character.inokVariant);
      } catch {
        // Fall through: the tile shows the name's first letter instead.
      }
      return null;
    });
    stills.set(key, pending);
    void pending.then((url) => {
      if (!url) stills.delete(key);
    });
  }
  return pending;
}

function AvatarStill({ character, size, grokbotColor }: { character: Character; size: number; grokbotColor?: string }) {
  const host = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const el = host.current;
    if (!el || !character.avatarData) return;
    const rawData = character.avatarData as Record<string, unknown>;
    const useColor = isModdableGrokBot(character.id) && grokbotColor;
    const data = useColor
      ? { ...rawData, colors: { body: grokbotColor.toLowerCase(), eyes: isLightColor(grokbotColor) ? "#111318" : "#ffffff" } }
      : rawData;
    const a = createAvatar(el, {
      character: data as never,
      state: "idle",
      size,
      ariaLabel: character.name,
      paused: true,
    });
    const shape = GROK_BOT_SHAPES[character.id];
    const stopShape = shape ? watchGrokBotShape(el, shape) : null;
    return () => {
      stopShape?.();
      a.destroy();
    };
  }, [character, size, grokbotColor]);
  return <div ref={host} style={{ width: size, height: size }} />;
}

export function CharacterPreview({
  character,
  size,
  visiFigure,
  grokbotMod = "default",
  grokbotColor = DEFAULT_GROKBOT_COLOR,
}: {
  character: Character;
  size: number;
  visiFigure: FigureName;
  grokbotMod?: GrokBotMod;
  grokbotColor?: string;
}) {
  const needsStill = character.type === "fluffy" || character.type === "visi" || character.type === "tension" || character.type === "inok";
  const prebaked = needsStill ? bakedStill(character, visiFigure) : null;
  const [rendered, setStill] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    if (!needsStill || prebaked) return;
    let alive = true;
    setStill(null);
    setFailed(false);
    void companionStill(character, visiFigure).then((url) => {
      if (!alive) return;
      if (url) setStill(url);
      else setFailed(true);
    });
    return () => {
      alive = false;
    };
  }, [character, needsStill, visiFigure, prebaked]);

  const still = prebaked ?? rendered;

  if (character.type === "cat") {
    return <CatPreview character={character} size={size} />;
  }
  if (character.type === "winkfold" && character.winkfold) {
    return (
      <span className="companion-preview" aria-hidden="true" style={{ width: size, height: size }}>
        <Avatar
          avatar={character.winkfold}
          size={Math.round(size * 0.86)}
          shape={(character.winkfoldShape ?? "circle") as AvatarShape}
          motion="hover"
          interactive
          embedStyles={false}
        />
      </span>
    );
  }
  if (character.type === "avatar") {
    if (isModdableGrokBot(character.id) && grokbotMod !== "default") {
      const url = renderGrokBot3DSnapshot(grokbotMod, grokbotColor, Math.max(96, size * 2));
      if (url) {
        return (
          <span className="companion-preview" aria-hidden="true" style={{ width: size, height: size }}>
            <img src={url} alt="" draggable={false} />
          </span>
        );
      }
    }
    return (
      <span className="companion-preview" aria-hidden="true" style={{ width: size, height: size }}>
        <AvatarStill character={character} size={Math.round(size * 0.96)} grokbotColor={grokbotColor} />
      </span>
    );
  }
  return (
    <span className="companion-preview" aria-hidden="true" style={{ width: size, height: size }}>
      {still ? (
        <img src={still} alt="" draggable={false} />
      ) : failed ? (
        <span className="companion-preview-fallback">{character.name[0]}</span>
      ) : null}
    </span>
  );
}
