import { useEffect, useState } from "react";
import { emit, listen } from "@tauri-apps/api/event";

export type FlameStyle = "recon" | "solar" | "plasma";

export interface FlamePrefs {
  enabled: boolean;
  style: FlameStyle;
  intensity: number;
}

const STORAGE_KEY = "sidekix.flameAura.v1";
const LOCAL_EVENT = "sidekix-flame-prefs";
const TAURI_EVENT = "flame-prefs-changed";

export const DEFAULT_FLAME_PREFS: FlamePrefs = {
  enabled: true,
  style: "recon",
  intensity: 1.0,
};

function normalize(raw: unknown): FlamePrefs {
  if (!raw || typeof raw !== "object") return { ...DEFAULT_FLAME_PREFS };
  const obj = raw as Record<string, unknown>;
  const enabled = typeof obj.enabled === "boolean" ? obj.enabled : DEFAULT_FLAME_PREFS.enabled;
  const style: FlameStyle =
    obj.style === "recon" || obj.style === "solar" || obj.style === "plasma"
      ? obj.style
      : DEFAULT_FLAME_PREFS.style;
  const num = typeof obj.intensity === "number" && Number.isFinite(obj.intensity) ? obj.intensity : DEFAULT_FLAME_PREFS.intensity;
  const intensity = Math.min(1.4, Math.max(0.5, num));
  return { enabled, style, intensity };
}

export function loadFlamePrefs(): FlamePrefs {
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY);
    if (!raw) return { ...DEFAULT_FLAME_PREFS };
    return normalize(JSON.parse(raw));
  } catch {
    return { ...DEFAULT_FLAME_PREFS };
  }
}

export function saveFlamePrefs(patch: Partial<FlamePrefs>): FlamePrefs {
  const next = normalize({ ...loadFlamePrefs(), ...patch });
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(next));
  } catch {
    // ignore storage quota errors
  }
  try {
    window.dispatchEvent(new CustomEvent<FlamePrefs>(LOCAL_EVENT, { detail: next }));
  } catch {
    // ignore
  }
  void emit(TAURI_EVENT, next).catch(() => undefined);
  return next;
}

export function useFlamePrefs(): [FlamePrefs, (patch: Partial<FlamePrefs>) => void] {
  const [prefs, setPrefs] = useState<FlamePrefs>(() => loadFlamePrefs());

  useEffect(() => {
    const onLocal = (e: Event) => {
      const detail = (e as CustomEvent<FlamePrefs>).detail;
      setPrefs(detail ? normalize(detail) : loadFlamePrefs());
    };
    const onStorage = (e: StorageEvent) => {
      if (e.key === STORAGE_KEY) setPrefs(loadFlamePrefs());
    };
    window.addEventListener(LOCAL_EVENT, onLocal);
    window.addEventListener("storage", onStorage);
    const unlisten = listen<FlamePrefs>(TAURI_EVENT, (event) => {
      if (event.payload) setPrefs(normalize(event.payload));
    });
    return () => {
      window.removeEventListener(LOCAL_EVENT, onLocal);
      window.removeEventListener("storage", onStorage);
      void unlisten.then((stop) => stop()).catch(() => undefined);
    };
  }, []);

  const update = (patch: Partial<FlamePrefs>) => {
    const next = saveFlamePrefs(patch);
    setPrefs(next);
  };

  return [prefs, update];
}
