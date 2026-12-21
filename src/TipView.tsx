// The status tip window. Rust shows it beside the orb (flipping near screen edges) once
// this view has measured the bubble. It never takes a click; clicking the orb opens chat.

import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { APP_VERSION, displayVersion } from "./version";

/** Room around the bubble for its shadow, in CSS px. Must match .tip-root padding. */
const MARGIN = 8;

export function TipView() {
  const [lines, setLines] = useState<string[]>([]);
  const [clipped, setClipped] = useState(false);
  const bubbleRef = useRef<HTMLDivElement>(null);
  const noteRef = useRef<HTMLParagraphElement>(null);
  const [appVersion, setAppVersion] = useState(APP_VERSION);
  const version = appVersion ? "v" + appVersion : "";

  useEffect(() => {
    void invoke<string>("app_version")
      .then((live) => live && setAppVersion(displayVersion(live)))
      .catch(() => undefined);
  }, []);

  useEffect(() => {
    document.documentElement.classList.add("tip-window");
    void invoke<string[] | null>("tip_current")
      .then((current) => current && setLines(current))
      .catch(() => undefined);
    const stop = listen<string[]>("tip-text", (event) => setLines(event.payload));
    return () => {
      void stop.then((unlisten) => unlisten());
    };
  }, []);

  useLayoutEffect(() => {
    const note = noteRef.current;
    setClipped(!!note && note.scrollHeight > note.clientHeight + 1);
  }, [lines]);

  useLayoutEffect(() => {
    const bubble = bubbleRef.current;
    if (!bubble || lines.length === 0) return;
    const rect = bubble.getBoundingClientRect();
    void invoke("tip_place", {
      width: Math.ceil(rect.width) + MARGIN * 2,
      height: Math.ceil(rect.height) + MARGIN * 2,
    }).catch(() => undefined);
  }, [lines, clipped, version]);

  if (lines.length === 0) return null;
  const [head, ...rest] = lines;
  return (
    <div className="tip-root">
      <div ref={bubbleRef} className="tip-bubble" role="status">
        <p className="tip-head">{head}</p>
        {rest.length > 0 && (
          <p ref={noteRef} className="tip-note">
            {rest.join(" ")}
          </p>
        )}
        {clipped && <p className="tip-more">Click the orb to read it all in the chat.</p>}
        {version && <p className="tip-version">SIDEKIX {version}</p>}
      </div>
    </div>
  );
}
