import { useEffect, useRef } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { motionFx } from "../../companion";
import { liveLevel } from "../../voice";
import type { StateName } from "../../characters/registry";
import { useFlamePrefs } from "./flamePrefs";
import { ReconFluidEngine, type FlameMood, type SphereOverlayMode } from "./reconFluidEngine";
import "./reconFlame.css";

/**
 * 320x320 CSS px fluid canvas positioned at (-70, -92) inside .char-stage (180x180),
 * aligned 1:1 with the 320z x 320z collapsed OS window (0.0 px overhang on any edge).
 * AvatarFigure places Grok Bot's 96px sphere (R = 48px, viewBox -150..150) at
 * left = (192-120)/2 = 36, top = 158 - 0.905*120 = 49.4 => center (96.0, 109.4):
 *   centerX = (96.0  - (-70.0)) / 320 = 166.0 / 320 = 0.51875
 *   centerY = (109.4 - (-92.0)) / 320 = 201.4 / 320 = 0.629375 (4.20R above, 2.47R below)
 *   radius  = 48.0 / 320 = 0.15000
 */
const CANVAS_SIZE = 320;
const CENTER_X = 166 / CANVAS_SIZE;
const CENTER_Y = 201.4 / CANVAS_SIZE;
const RADIUS_UV = 48 / CANVAS_SIZE;

interface ReconFlameAuraProps {
  state: StateName;
  facing: "left" | "right" | number;
  running: boolean;
  error?: boolean;
  /** Mount frontCanvas at z-index: 2 (between sphere z=1 and split eyes z=3). */
  enableFrontCanvas?: boolean;
  sphereOverlayMode?: SphereOverlayMode;
}

function toFlameMood(state: StateName, error?: boolean): FlameMood {
  if (error) return "error";
  if (state === "thinking") return "thinking";
  if (state === "talking") return "talking";
  if (state === "listening") return "listening";
  return "idle";
}

export function ReconFlameAura({ state, running, error, enableFrontCanvas = false, sphereOverlayMode = "off" }: ReconFlameAuraProps) {
  const frontCanvasRef = useRef<HTMLCanvasElement | null>(null);
  const [prefs] = useFlamePrefs();
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const engineRef = useRef<ReconFluidEngine | null>(null);
  const stateRef = useRef(state);
  const errorRef = useRef(Boolean(error));
  const runningRef = useRef(running);
  const prefsRef = useRef(prefs);

  stateRef.current = state;
  errorRef.current = Boolean(error);
  runningRef.current = running;
  prefsRef.current = prefs;

  // Create & tear down the WebGL2 Navier-Stokes fluid engine cleanly
  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas || !prefs.enabled) return;

    let engine: ReconFluidEngine | null = null;
    try {
      engine = new ReconFluidEngine({
        canvas,
        frontCanvas: enableFrontCanvas ? frontCanvasRef.current : null,
        enableFrontCanvas,
        sphereOverlayMode: enableFrontCanvas ? sphereOverlayMode : "off",
        centerX: CENTER_X,
        centerY: CENTER_Y,
        radius: RADIUS_UV,
        palette: prefsRef.current.style,
        mood: toFlameMood(stateRef.current, errorRef.current),
        intensity: runningRef.current ? prefsRef.current.intensity : 0,
      });
      engineRef.current = engine;
    } catch (err) {
      console.warn("[ReconFlameAura] ReconFluidEngine init failed:", err);
      return;
    }

    // Track real OS window drag velocity (dx/dt, dy/dt in CSS px/s, +x right, +y down)
    let stopped = false;
    let lastPosX = window.screenX;
    let lastPosY = window.screenY;
    let lastMoveTs = performance.now();
    let dragVx = 0;
    let dragVy = 0;
    let lastMovedEventTs = 0;

    let unlistenMove: (() => void) | null = null;
    try {
      const appWin = getCurrentWindow();
      void appWin
        .onMoved(({ payload }) => {
          if (stopped) return;
          const now = performance.now();
          const dpr = Math.max(window.devicePixelRatio || 1, 1);
          const curX = payload.x / dpr;
          const curY = payload.y / dpr;
          const dt = Math.max((now - lastMoveTs) / 1000, 0.008);
          if (lastMovedEventTs > 0 && now - lastMovedEventTs < 250) {
            const ivx = (curX - lastPosX) / dt;
            const ivy = (curY - lastPosY) / dt;
            if (Number.isFinite(ivx) && Number.isFinite(ivy)) {
              dragVx = Math.max(-2400, Math.min(2400, ivx));
              dragVy = Math.max(-2400, Math.min(2400, ivy));
            }
          }
          lastPosX = curX;
          lastPosY = curY;
          lastMoveTs = now;
          lastMovedEventTs = now;
        })
        .then((stop) => {
          if (stopped) stop();
          else unlistenMove = stop;
        })
        .catch(() => undefined);
    } catch {
      // Fallback to screenX/screenY polling below
    }

    let prevScreenX = window.screenX;
    let prevScreenY = window.screenY;
    let prevSampleTs = performance.now();
    let raf = 0;

    const sampleLoop = (now: number) => {
      if (stopped || !engine) return;
      const dt = Math.max((now - prevSampleTs) / 1000, 0.008);
      prevSampleTs = now;

      // Fallback screenX/screenY delta if onMoved hasn't fired recently
      const sx = window.screenX;
      const sy = window.screenY;
      if (now - lastMovedEventTs > 120) {
        if (sx !== prevScreenX || sy !== prevScreenY) {
          dragVx = Math.max(-2400, Math.min(2400, (sx - prevScreenX) / dt));
          dragVy = Math.max(-2400, Math.min(2400, (sy - prevScreenY) / dt));
        } else {
          // Decay smoothly back to (0, 0) when stationary
          const decay = Math.exp(-10 * dt);
          dragVx *= decay;
          dragVy *= decay;
          if (Math.abs(dragVx) < 1) dragVx = 0;
          if (Math.abs(dragVy) < 1) dragVy = 0;
        }
      }
      prevScreenX = sx;
      prevScreenY = sy;

      // Combine real OS drag velocity with companion toss/fly physics (motionFx)
      const mvx = Number.isFinite(motionFx.vx) ? motionFx.vx : 0;
      const mvy = Number.isFinite(motionFx.vy) ? motionFx.vy : 0;
      const vx = Math.abs(mvx) > Math.abs(dragVx) ? mvx : dragVx;
      const vy = Math.abs(mvy) > Math.abs(dragVy) ? mvy : dragVy;

      engine.setVelocity(vx, vy);
      const voice = stateRef.current === "talking" ? Math.min(1, liveLevel() * 1.4) : 0;
      engine.setVoiceLevel(voice);

      raf = window.requestAnimationFrame(sampleLoop);
    };
    raf = window.requestAnimationFrame(sampleLoop);

    return () => {
      stopped = true;
      window.cancelAnimationFrame(raf);
      if (unlistenMove) {
        try {
          unlistenMove();
        } catch {
          // ignore
        }
      }
      engineRef.current = null;
      try {
        engine?.destroy();
      } catch {
        // ignore teardown errors
      }
    };
  }, [prefs.enabled, enableFrontCanvas, sphereOverlayMode]);

  // Sync palette, mood, and running intensity live without recreating WebGL context
  useEffect(() => {
    const engine = engineRef.current;
    if (!engine) return;
    engine.setPalette(prefs.style);
    engine.setMood(toFlameMood(state, error));
    engine.setIntensity(prefs.enabled && running ? prefs.intensity : 0);
  }, [prefs.enabled, prefs.style, prefs.intensity, state, error, running]);

  if (!prefs.enabled) return null;

  return (
    <>
      <canvas ref={canvasRef} aria-hidden="true" className="recon-flame-aura" />
      {enableFrontCanvas && (
        <canvas ref={frontCanvasRef} aria-hidden="true" className="recon-flame-aura-front" />
      )}
    </>
  );
}
