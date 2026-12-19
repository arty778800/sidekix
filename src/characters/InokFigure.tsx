// Inok 3D companions powered by Alan O's real interactive 3D Rive character
// (bot_inok_demo.riv) via @rive-app/webgl2 with GPU Canvas enabled and local
// offline-bundled rive.wasm (no external CDN dependency).

import { useEffect, useRef } from "react";
import { Alignment, Fit, Layout, Rive, RuntimeLoader } from "@rive-app/webgl2";
import riveWasmUrl from "@rive-app/webgl2/rive.wasm?url";
import riveFallbackWasmUrl from "@rive-app/webgl2/rive_fallback.wasm?url";
import botInokRivUrl from "../assets/characters/inok/bot_inok_demo.riv?url";
import type { Character, StateName } from "./registry";

// Bundle Rive WASM locally so Tauri (WKWebView on macOS / WebView2 on Windows)
// works 100% offline without ever hitting an external CDN.
RuntimeLoader.setWasmUrl(riveWasmUrl);
RuntimeLoader.setWasmFallbackUrl(riveFallbackWasmUrl);

/** Must match layout.rs / companion.ts: the window width and where the feet rest in it. */
const WINDOW = 192;
const FOOT = 158;

type InokVariant = "blue" | "coral" | "purple";

const VARIANT_PROPS: Record<
  InokVariant,
  { headShape: "Circle" | "Square"; botColor: "Blue" | "Coral" | "Violet"; glowSwitch: boolean }
> = {
  blue: { headShape: "Circle", botColor: "Blue", glowSwitch: true },
  coral: { headShape: "Square", botColor: "Coral", glowSwitch: true },
  purple: { headShape: "Square", botColor: "Violet", glowSwitch: true },
};

function mapSidekixState(state: StateName): "Idle" | "Search" {
  if (state === "thinking" || state === "listening" || state === "talking") {
    return "Search";
  }
  return "Idle";
}

export function InokFigure({
  character,
  state,
  running,
  still,
  error,
}: {
  character: Character;
  state: StateName;
  running: boolean;
  still: boolean;
  error: boolean;
}) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const riveRef = useRef<Rive | null>(null);
  const loadedRef = useRef(false);

  const variant: InokVariant = character.inokVariant ?? "blue";
  const size = character.inokSize ?? 168;
  const foot = character.footY ?? 0.87;

  const live = useRef({ state, running, still, error, variant });
  live.current = { state, running, still, error, variant };
  const prevState = useRef<StateName>(state);

  const applyViewModel = (r: Rive) => {
    const vm = r.viewModelInstance;
    if (!vm) return;
    const cfg = VARIANT_PROPS[live.current.variant];
    const headShape = vm.enum("headShape");
    if (headShape) headShape.value = cfg.headShape;
    const botColor = vm.enum("botColor");
    if (botColor) botColor.value = cfg.botColor;
    const glowSwitch = vm.boolean("glowSwitch");
    if (glowSwitch) glowSwitch.value = cfg.glowSwitch;
    const isState = vm.enum("isState");
    if (isState) isState.value = mapSidekixState(live.current.state);
  };

  // Instantiate Rive WebGL2 GPU Canvas player for bot_inok_demo.riv.
  useEffect(() => {
    const el = canvasRef.current;
    if (!el) return;

    loadedRef.current = false;
    let disposed = false;

    const r = new Rive({
      src: botInokRivUrl,
      canvas: el,
      artboard: "Bot Inok",
      stateMachine: "State Machine 1",
      autoplay: true,
      autoBind: true,
      enableGPUCanvas: true,
      layout: new Layout({
        fit: Fit.Contain,
        alignment: Alignment.Center,
      }),
      onLoad: () => {
        if (disposed) return;
        loadedRef.current = true;
        r.resizeDrawingSurfaceToCanvas();
        applyViewModel(r);
        if (!live.current.running || live.current.still) {
          r.pause();
        }
      },
    });

    riveRef.current = r;

    const handleResize = () => {
      if (!disposed && loadedRef.current) {
        r.resizeDrawingSurfaceToCanvas();
      }
    };
    const ro = new ResizeObserver(handleResize);
    ro.observe(el);
    window.addEventListener("resize", handleResize);

    return () => {
      disposed = true;
      loadedRef.current = false;
      ro.disconnect();
      window.removeEventListener("resize", handleResize);
      riveRef.current = null;
      r.cleanup();
    };
  }, [variant]);

  // Sync SIDEKIX state -> Rive ViewModel `isState` and spin on reply-complete / startup.
  useEffect(() => {
    const prev = prevState.current;
    prevState.current = state;

    const r = riveRef.current;
    if (!r || !loadedRef.current) return;

    const vm = r.viewModelInstance;
    if (!vm) return;

    const isState = vm.enum("isState");
    if (isState) isState.value = mapSidekixState(state);

    if (!error) {
      const replyFinished =
        state === "idle" && (prev === "thinking" || prev === "talking" || prev === "listening");
      if (state === "startup" || replyFinished) {
        vm.trigger("isSpin")?.trigger();
      }
    }
  }, [state, error]);

  // Pause / resume playback with visibility & reduced-motion settings.
  useEffect(() => {
    const r = riveRef.current;
    if (!r || !loadedRef.current) return;
    if (running && !still) {
      r.play();
    } else {
      r.pause();
    }
  }, [running, still]);

  // Window-level tap detector so .orb-hit keeps full native dragging, chat-open, and right-click
  // while clicking/tapping the companion fires the Rive `isSpin` trigger.
  useEffect(() => {
    let downInfo: { x: number; y: number; t: number } | null = null;

    const onDown = (e: PointerEvent) => {
      if (e.button !== 0) return;
      const el = canvasRef.current;
      if (!el) return;
      const rect = el.getBoundingClientRect();
      if (
        e.clientX >= rect.left &&
        e.clientX <= rect.right &&
        e.clientY >= rect.top &&
        e.clientY <= rect.bottom
      ) {
        downInfo = { x: e.clientX, y: e.clientY, t: performance.now() };
      }
    };

    const onUp = (e: PointerEvent) => {
      if (!downInfo) return;
      const d = downInfo;
      downInfo = null;
      const dt = performance.now() - d.t;
      const dist = Math.hypot(e.clientX - d.x, e.clientY - d.y);
      if (dt < 340 && dist < 6) {
        const vm = riveRef.current?.viewModelInstance;
        vm?.trigger("isSpin")?.trigger();
      }
    };

    window.addEventListener("pointerdown", onDown, { passive: true });
    window.addEventListener("pointerup", onUp, { passive: true });
    return () => {
      window.removeEventListener("pointerdown", onDown);
      window.removeEventListener("pointerup", onUp);
    };
  }, []);

  return (
    <div
      className="char-inok"
      aria-hidden="true"
      data-running={running ? "1" : "0"}
      style={{
        position: "absolute",
        width: size,
        height: size,
        left: (WINDOW - size) / 2,
        top: FOOT - foot * size,
        pointerEvents: "none",
      }}
    >
      <canvas
        ref={canvasRef}
        aria-label={character.name}
        style={{
          width: "100%",
          height: "100%",
          display: "block",
          background: "transparent",
          filter: "drop-shadow(0 8px 14px rgba(0, 0, 0, 0.22))",
        }}
      />
    </div>
  );
}
