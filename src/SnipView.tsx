// Full-screen still of the monitor. Drag a rectangle, then send that crop
// back to the orb. Escape cancels.

import { useEffect, useRef, useState } from "react";
import { emitTo } from "@tauri-apps/api/event";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { endSnip, errorText, takeSnipImage } from "./api";

interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export function SnipView() {
  const imgRef = useRef<HTMLImageElement>(null);
  const [src, setSrc] = useState("");
  const [error, setError] = useState("");
  const [draft, setDraft] = useState<Rect | null>(null);
  const origin = useRef<{ x: number; y: number } | null>(null);

  useEffect(() => {
    void takeSnipImage()
      .then((png) => setSrc(`data:image/png;base64,${png}`))
      .catch((err: unknown) => setError(errorText(err)));
  }, []);

  async function close(dataUrl?: string) {
    if (dataUrl) {
      const target = await invoke<string>("snip_target").catch(() => "main");
      await emitTo(target, "snip-done", { dataUrl });
    }
    await endSnip();
    await getCurrentWindow().close();
  }

  function confirm() {
    const image = imgRef.current;
    if (!image || !draft || draft.w < 8 || draft.h < 8) return;
    const box = image.getBoundingClientRect();
    const scaleX = image.naturalWidth / box.width;
    const scaleY = image.naturalHeight / box.height;
    const canvas = document.createElement("canvas");
    canvas.width = Math.round(draft.w * scaleX);
    canvas.height = Math.round(draft.h * scaleY);
    const ctx = canvas.getContext("2d");
    if (!ctx) return;
    ctx.drawImage(
      image,
      draft.x * scaleX,
      draft.y * scaleY,
      canvas.width,
      canvas.height,
      0,
      0,
      canvas.width,
      canvas.height,
    );
    void close(canvas.toDataURL("image/png"));
  }

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") void close();
      if (event.key === "Enter") confirm();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  return (
    <div className="snip">
      {error && <p className="error">{error}</p>}
      {src && (
        <img
          ref={imgRef}
          src={src}
          alt="Screen capture. Drag to choose a region."
          draggable={false}
          onPointerDown={(event) => {
            const box = event.currentTarget.getBoundingClientRect();
            origin.current = { x: event.clientX - box.left, y: event.clientY - box.top };
            setDraft({ x: origin.current.x, y: origin.current.y, w: 0, h: 0 });
            event.currentTarget.setPointerCapture(event.pointerId);
          }}
          onPointerMove={(event) => {
            if (!origin.current) return;
            const box = event.currentTarget.getBoundingClientRect();
            const x = event.clientX - box.left;
            const y = event.clientY - box.top;
            setDraft({
              x: Math.min(origin.current.x, x),
              y: Math.min(origin.current.y, y),
              w: Math.abs(x - origin.current.x),
              h: Math.abs(y - origin.current.y),
            });
          }}
          onPointerUp={() => {
            origin.current = null;
          }}
        />
      )}
      {draft && draft.w > 2 && (
        <div className="snip-box" style={{ left: draft.x, top: draft.y, width: draft.w, height: draft.h }} />
      )}
      <div className="snip-bar">
        <p>Drag a region. Enter sends it. Escape cancels.</p>
        <button type="button" onClick={confirm} disabled={!draft || draft.w < 8}>
          Use selection
        </button>
        <button type="button" onClick={() => void close()}>
          Cancel
        </button>
      </div>
    </div>
  );
}
