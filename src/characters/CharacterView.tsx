// Draws a sprite or Lottie companion inside the 192 px orb window. Frames advance on a
// low-rate timer (4 to 12 fps), never requestAnimationFrame, and every timer stops while the
// window is hidden, Sidekix is tucked away for a fullscreen app, or reduced motion is on.

import { useEffect, useRef, useState, type CSSProperties } from "react";
import { AvatarFigure } from "./AvatarFigure";
import { GrokBot3DFigure, isModdableGrokBot, useGrokBotMod } from "./GrokBot3DFigure";
import { FluffyFigure } from "./FluffyFigure";
import { VisiFigure } from "./VisiFigure";
import { TensionFigure } from "./TensionFigure";
import { WinkfoldFigure } from "./WinkfoldFigure";
import { InokFigure } from "./InokFigure";
import { CatCompanion } from "../components/orb/CatCompanion";
import { ReconFlameAura } from "../components/effects/ReconFlameAura";
import { entryFor, type Character, type Motion, type StateName } from "./registry";

/** Must match layout.rs / companion.ts: where the companion's feet rest in the window. */
const WINDOW = 192;
const FOOT = 158;
/** The orb slot: 180 px, offset 6 px from the window's top-left. */
const SLOT = 180;
const SLOT_TOP = 6;
/** Space kept clear inside the slot for the outline glow and the idle bob. */
const PAD = 10;

interface CharacterViewProps {
  character: Character;
  state: StateName;
  facing: "left" | "right";
  /** Hold the current frame: hidden, fullscreen autohide, or reduced motion. */
  paused: boolean;
  /** Error flash: reuse the aura in red. */
  error?: boolean;
  /** Reduced motion. Most companions hold their frame; Visi and Tension draw each state still instead. */
  reduced?: boolean;
}

/** True while the document is visible; flips on visibilitychange (no polling). */
function useVisible() {
  const [visible, setVisible] = useState(!document.hidden);
  useEffect(() => {
    const update = () => setVisible(!document.hidden);
    document.addEventListener("visibilitychange", update);
    return () => document.removeEventListener("visibilitychange", update);
  }, []);
  return visible;
}

export function CharacterView({ character, state, facing, paused, error = false, reduced = false }: CharacterViewProps) {
  const grokbotMod = useGrokBotMod();
  const entry = entryFor(character, state);
  const type = entry.type ?? character.type;
  const visible = useVisible();
  const running = visible && !paused && !reduced;
  const aura = error ? "error" : entry.aura;
  if (type === "visi") {
    return (
      <div className="char-stage" data-state={state}>
        <VisiFigure key={character.id} character={character} state={state} running={visible && !paused} still={reduced} error={error} />
      </div>
    );
  }
  if (type === "tension") {
    return (
      <div className="char-stage" data-state={state}>
        <TensionFigure key={character.id} character={character} state={state} running={visible && !paused} still={reduced} error={error} />
      </div>
    );
  }
  if (type === "inok") {
    return (
      <div className="char-stage" data-state={state}>
        <InokFigure key={character.id} character={character} state={state} running={visible && !paused} still={reduced} error={error} />
      </div>
    );
  }
  if (type === "cat") {
    return (
      <div className="char-stage" data-state={state}>
        <CatCompanion key={character.id} character={character} state={state} running={visible && !paused} still={reduced} error={error} />
      </div>
    );
  }
  if (type === "winkfold") {
    return (
      <div className="char-stage" data-state={state}>
        <WinkfoldFigure key={character.id} character={character} state={state} running={visible && !paused} still={reduced} error={error} />
      </div>
    );
  }
  if (type === "fluffy") {
    return (
      <div className="char-stage" data-state={state}>
        <FluffyFigure key={character.id} character={character} state={state} running={running} error={error} />
      </div>
    );
  }
  if (type === "avatar") {
    const showFlame = isModdableGrokBot(character.id);
    const figure =
      showFlame && grokbotMod !== "default" ? (
        <GrokBot3DFigure key={character.id} character={character} mod={grokbotMod} state={state} running={running} error={error} />
      ) : (
        <AvatarFigure
          key={character.id}
          character={character}
          state={state}
          running={running}
          error={error}
          splitEyesOverlay={false}
        />
      );
    return (
      <div className="char-stage" data-state={state}>
        {showFlame && (
          <ReconFlameAura
            state={state}
            facing={facing}
            running={running}
            error={error}
            enableFrontCanvas={false}
            sphereOverlayMode="off"
          />
        )}
        {figure}
      </div>
    );
  }
  if (type === "still") {
    return (
      <div className="char-stage" data-state={state}>
        <StillFigure key={character.id} character={character} state={state} facing={facing} running={running} error={error} />
      </div>
    );
  }
  return (
    <div className="char-stage" data-state={state}>
      {aura && <div className={`char-aura is-${aura}`} aria-hidden="true" />}
      {type === "lottie" && character.nativePlayback ? (
        <NativeLottieFigure character={character} facing={facing} running={running} hover={state === "idle" || state === "startup"} />
      ) : type === "lottie" ? (
        <LottieFigure key={`${character.id}-${state}`} character={character} state={state} running={running} />
      ) : (
        <SpriteFigure key={`${character.id}-${state}-${facing}`} character={character} state={state} facing={facing} running={running} />
      )}
    </div>
  );
}

function SpriteFigure({
  character,
  state,
  facing,
  running,
}: {
  character: Character;
  state: StateName;
  facing: "left" | "right";
  running: boolean;
}) {
  const entry = entryFor(character, state);
  const frames = Math.max(1, entry.frames ?? 1);
  const fps = Math.min(12, Math.max(1, entry.fps ?? 6));
  const [frame, setFrame] = useState(0);
  const cell = character.cell ?? 128;
  const scale = character.scale ?? 1;
  const size = cell * scale;
  const row = facing === "left" ? (entry.rowLeft ?? entry.row ?? 0) : (entry.rowRight ?? entry.row ?? 0);
  const url = entry.file ? character.url(entry.file) : undefined;

  useEffect(() => {
    if (!running || frames < 2) return;
    const timer = window.setInterval(() => {
      setFrame((current) => {
        const next = current + 1;
        if (next < frames) return next;
        return entry.loop === false ? current : 0;
      });
    }, 1000 / fps);
    return () => window.clearInterval(timer);
  }, [running, frames, fps, entry.loop]);

  const top = FOOT - (character.footY ?? cell) * scale;
  const style: CSSProperties = {
    width: size,
    height: size,
    left: (WINDOW - size) / 2,
    top,
    backgroundImage: url ? `url(${url})` : undefined,
    backgroundSize: `auto ${size * 8}px`,
    backgroundPosition: `${-frame * size}px ${-row * size}px`,
  };
  return <div className="char-sprite" style={style} aria-hidden="true" />;
}

type LottiePlayer = {
  goToAndStop: (value: number, isFrame?: boolean) => void;
  destroy: () => void;
  totalFrames: number;
  frameRate: number;
};

function LottieFigure({ character, state, running }: { character: Character; state: StateName; running: boolean }) {
  const entry = entryFor(character, state);
  const box = useRef<HTMLDivElement>(null);
  const player = useRef<LottiePlayer | null>(null);
  const [ready, setReady] = useState(false);
  const frame = useRef(0);
  const size = entry.size ?? 150;
  const fps = Math.min(15, Math.max(1, entry.fps ?? 12));

  // Load once per state: the light SVG player, autoplay off (we step it ourselves).
  useEffect(() => {
    let dead = false;
    const url = entry.file ? character.url(entry.file) : undefined;
    if (!url || !box.current) return;
    void (async () => {
      const [{ default: lottie }, data] = await Promise.all([
        import("lottie-web/build/player/lottie_light"),
        fetch(url).then((response) => response.json()),
      ]);
      if (dead || !box.current) return;
      const anim = lottie.loadAnimation({
        container: box.current,
        renderer: "svg",
        loop: false,
        autoplay: false,
        animationData: data,
        rendererSettings: { preserveAspectRatio: "xMidYMid meet", progressiveLoad: true },
      }) as unknown as LottiePlayer;
      player.current = anim;
      const [first] = entry.segment ?? [0, 0];
      frame.current = first;
      anim.goToAndStop(first, true);
      setReady(true);
    })().catch(() => undefined);
    return () => {
      dead = true;
      player.current?.destroy();
      player.current = null;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [character.id, state]);

  // Step the animation at a low rate; the file's own rate (about 30 fps) is sampled.
  useEffect(() => {
    const anim = player.current;
    if (!ready || !running || !anim) return;
    const [first, last] = entry.segment ?? [0, Math.max(1, anim.totalFrames - 1)];
    const step = (anim.frameRate || 30) / fps;
    const timer = window.setInterval(() => {
      let next = frame.current + step;
      if (next > last) next = entry.loop === false ? last : first;
      frame.current = next;
      anim.goToAndStop(Math.round(next), true);
    }, 1000 / fps);
    return () => window.clearInterval(timer);
  }, [ready, running, fps, entry.loop, entry.segment]);

  const style: CSSProperties = {
    width: size,
    height: size,
    left: (WINDOW - size) / 2,
    top: FOOT - size * (entry.footY ?? 1),
  };
  return <div ref={box} className="char-lottie" style={style} aria-hidden="true" />;
}

/** Per-motion timer rate and the transform at time t (seconds). Kept small and slow. */
const MOTION: Record<Exclude<Motion, "none">, { fps: number; at: (t: number) => { y: number; s: number; glow: number } }> = {
  bob: { fps: 8, at: (t) => ({ y: -3 * Math.sin((2 * Math.PI * t) / 2.4), s: 1, glow: 0.5 }) },
  breathe: {
    fps: 8,
    at: (t) => {
      const w = Math.sin((2 * Math.PI * t) / 4.2);
      return { y: 0, s: 1 + 0.022 * w, glow: 0.55 + 0.3 * w };
    },
  },
  bounce: { fps: 8, at: (t) => ({ y: -4 * Math.abs(Math.sin((Math.PI * t) / 1.1)), s: 1, glow: 0.5 }) },
  hop: { fps: 12, at: (t) => ({ y: -9 * Math.abs(Math.sin((Math.PI * t) / 0.42)), s: 1, glow: 0.5 }) },
  talk: { fps: 10, at: (t) => ({ y: -2.5 * Math.abs(Math.sin((Math.PI * t) / 0.32)), s: 1, glow: 0.8 }) },
};

/**
 * One still image (the Buddha, Pixel Guy). Continuous motion is a transform written
 * straight to the element from a 8 to 12 fps timer, so React doesn't re-render and nothing runs
 * while hidden, tucked away, or under reduced motion. One-shot moves (bump, coin) are short CSS
 * animations that end on their own.
 */
function StillFigure({
  character,
  state,
  facing,
  running,
  error,
}: {
  character: Character;
  state: StateName;
  facing: "left" | "right";
  running: boolean;
  error: boolean;
}) {
  const entry = entryFor(character, state);
  const img = useRef<HTMLImageElement>(null);
  const auraEl = useRef<HTMLDivElement>(null);
  const prev = useRef<StateName>(state);
  const [bump, setBump] = useState(0);
  const [coin, setCoin] = useState(0);
  const height = character.height ?? 110;
  const url = entry.file ? character.url(entry.file) : undefined;
  const motion = entry.motion ?? "none";
  const flip = state === "walking" && facing === "left" ? -1 : 1;
  const aura = error ? "error" : entry.aura;

  // One-shot moves on state changes: a bump when it starts listening, a coin when a reply ends.
  useEffect(() => {
    const before = prev.current;
    prev.current = state;
    if (before === state) return;
    if (entry.enter === "bump") setBump((n) => n + 1);
    const finished = (before === "thinking" || before === "talking") && state !== "thinking" && state !== "talking";
    if (finished && character.onFinish === "coin") setCoin((n) => n + 1);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [state]);
  useEffect(() => {
    if (!bump && !coin) return;
    const timer = window.setTimeout(() => {
      setBump(0);
      setCoin(0);
    }, 800);
    return () => window.clearTimeout(timer);
  }, [bump, coin]);

  // Continuous motion: a low-rate timer, only while running.
  useEffect(() => {
    const el = img.current;
    const write = (y: number, s: number, glow: number) => {
      if (el) el.style.transform = `translateY(${y.toFixed(1)}px) scale(${(s * flip).toFixed(3)}, ${s.toFixed(3)})`;
      if (auraEl.current && entry.auraBreathes) auraEl.current.style.opacity = glow.toFixed(2);
    };
    if (!running || motion === "none") {
      write(0, 1, 0.6);
      return;
    }
    const spec = MOTION[motion];
    const start = performance.now();
    const tick = () => {
      const { y, s, glow } = spec.at((performance.now() - start) / 1000);
      write(y, s, glow);
    };
    tick();
    const timer = window.setInterval(tick, 1000 / spec.fps);
    return () => window.clearInterval(timer);
  }, [running, motion, flip, entry.auraBreathes]);

  const style: CSSProperties = {
    height,
    left: "50%",
    top: FOOT - height,
    marginLeft: `-${height / 2}px`,
    width: height,
  };
  return (
    <>
      {aura && (
        <div
          ref={auraEl}
          className={`char-aura is-${aura}${entry.auraBreathes ? " is-breathing" : ""}`}
          aria-hidden="true"
        />
      )}
      <div className={`char-still-wrap${bump ? " is-bump" : ""}`} style={style}>
        {url && (
          <img
            ref={img}
            className={`char-still${character.pixelated ? " is-pixel" : ""}${entry.bright ? " is-bright" : ""}`}
            src={url}
            alt=""
            draggable={false}
          />
        )}
        {coin > 0 && <div key={coin} className="char-coin" aria-hidden="true" />}
      </div>
    </>
  );
}

/**
 * A Lottie companion played by lottie-web itself (SVG renderer, the file's own frame rate,
 * looping), for animations whose quality must stay exactly as authored. The composition may
 * have empty space around the art, so the container is sized and offset from the manifest's
 * `comp` and `artBox` to put the art at `artWidth` CSS px with its bottom on the floor line.
 * Playback pauses while hidden or tucked away, and resumes where it left off.
 *
 * Idle hover: a gentle slow bob and drift, a transform written from an 8 fps timer (no rAF).
 * Flying: flips horizontally when heading left.
 */
const HOVER_FPS = 8;

function NativeLottieFigure({
  character,
  facing,
  running,
  hover,
}: {
  character: Character;
  facing: "left" | "right";
  running: boolean;
  hover: boolean;
}) {
  const entry = entryFor(character, "idle");
  const box = useRef<HTMLDivElement>(null);
  const hoverEl = useRef<HTMLDivElement>(null);
  const player = useRef<(LottiePlayer & { play: () => void; pause: () => void }) | null>(null);

  useEffect(() => {
    let dead = false;
    const url = entry.file ? character.url(entry.file) : undefined;
    if (!url || !box.current) return;
    void (async () => {
      const [{ default: lottie }, data] = await Promise.all([
        import("lottie-web/build/player/lottie_light"),
        fetch(url).then((response) => response.json()),
      ]);
      if (dead || !box.current) return;
      player.current = lottie.loadAnimation({
        container: box.current,
        renderer: "svg",
        loop: true,
        autoplay: false,
        animationData: data,
        rendererSettings: { preserveAspectRatio: "xMidYMid meet", progressiveLoad: false },
      }) as unknown as LottiePlayer & { play: () => void; pause: () => void };
      setLoaded(true);
    })().catch(() => undefined);
    return () => {
      dead = true;
      player.current?.destroy();
      player.current = null;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [character.id]);

  const [loaded, setLoaded] = useState(false);
  useEffect(() => {
    const anim = player.current;
    if (!loaded || !anim) return;
    if (running) anim.play();
    else anim.pause();
  }, [loaded, running]);

  // Idle hover on a slow timer; still otherwise.
  useEffect(() => {
    const el = hoverEl.current;
    if (!el) return;
    if (!running || !hover) {
      el.style.transform = "";
      return;
    }
    const start = performance.now();
    const tick = () => {
      const t = (performance.now() - start) / 1000;
      const y = -3.5 * Math.sin((2 * Math.PI * t) / 3.2);
      const x = 2.5 * Math.sin((2 * Math.PI * t) / 5.3);
      el.style.transform = `translate(${x.toFixed(2)}px, ${y.toFixed(2)}px)`;
    };
    tick();
    const timer = window.setInterval(tick, 1000 / HOVER_FPS);
    return () => window.clearInterval(timer);
  }, [running, hover]);

  // Size by the art's own bounds (Jetpack Guy only fills the top-left half of his 1010x550
  // frame), and crop the container to those bounds plus room for the outline and the bob.
  // The JSON itself is untouched: the composition is just drawn larger and offset inside the clip.
  const [cw, ch] = character.comp ?? [1010, 550];
  const art = character.artBox ?? { x: 0, y: 0, w: cw, h: ch };
  const k = (SLOT - 2 * PAD) / art.w;
  const width = cw * k;
  const height = ch * k;
  const clipW = art.w * k + 2 * PAD;
  const clipH = art.h * k + 2 * PAD;
  const innerLeft = PAD - art.x * k;
  const artCenterX = (art.x + art.w / 2) * k;
  const style: CSSProperties = {
    width: clipW,
    height: clipH,
    left: (SLOT - clipW) / 2,
    top: FOOT - SLOT_TOP + PAD - clipH,
  };
  const inner: CSSProperties = {
    width,
    height,
    left: innerLeft,
    top: PAD - art.y * k,
  };
  return (
    <div className="char-native-clip" style={style} aria-hidden="true">
      <div ref={hoverEl} className="char-native-hover" style={inner}>
        <div
          ref={box}
          className="char-native-lottie"
          style={{
            transform: facing === "left" ? "scaleX(-1)" : undefined,
            transformOrigin: `${artCenterX.toFixed(1)}px 50%`,
          }}
        />
      </div>
    </div>
  );
}
