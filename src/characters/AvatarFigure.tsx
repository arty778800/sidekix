// A procedural 2D companion from Avatar Lab (avatars.bible-strong.app), drawn by the MIT
// licensed @bible-strong/avatar-web renderer as inline SVG. Sidekix's states pick the avatar's
// states; the avatar's own idle loop does the rest.
//
// CPU: the renderer runs a frame loop only while the avatar moves. While Sidekix is idle it is
// told to settle after a few seconds (the loop stops, eyes open), and a slow timer wakes it
// for a moment now and then, so the idle cost is close to zero. Hidden, tucked away for a
// fullscreen app, or reduced motion: paused.

import { useEffect, useRef } from "react";
import { createAvatar, type AvatarController } from "@bible-strong/avatar-web";
import { entryFor, type Character, type StateName } from "./registry";
import { GROK_BOT_SHAPES, isColouredGrokBot, watchGrokBotShape } from "./grokBotShapes";
import { isLightColor, isModdableGrokBot, useGrokBotColor } from "./GrokBot3DFigure";

/** Must match layout.rs / companion.ts: the window width and where the feet rest in it. */
const WINDOW = 192;
const FOOT = 158;


/** Sidekix state to avatar state (Avatar Lab's shared catalogue). A manifest can override one. */
const AVATAR_STATE: Record<StateName, string> = {
  startup: "waking",
  idle: "idle",
  listening: "listening",
  thinking: "thinking",
  talking: "streaming",
  walking: "idle",
  sitting: "idle",
};

export function AvatarFigure({
  character,
  state,
  running,
  error,
  splitEyesOverlay = false,
}: {
  character: Character;
  state: StateName;
  running: boolean;
  error: boolean;
  /** Mirror white eyes into a z-index: 3 SVG overlay so a z-index: 2 frontCanvas never tints eyes. */
  splitEyesOverlay?: boolean;
}) {
  const host = useRef<HTMLDivElement>(null);
  const eyesOverlayRef = useRef<SVGSVGElement>(null);
  const avatar = useRef<AvatarController | null>(null);
  const prev = useRef<StateName>(state);
  const grokbotColor = useGrokBotColor();
  const usesCustomColor = isModdableGrokBot(character.id);
  const size = character.avatarSize ?? 120;
  // Where the body's bottom edge sits in the square, 0..1 from the top (measured per character).
  const foot = character.footY ?? 0.92;

  const target = (s: StateName, failed: boolean, before: StateName) => {
    if (failed) return "failed";
    if (s === "idle" && (before === "thinking" || before === "talking")) return "finished";
    return entryFor(character, s).avatarState ?? AVATAR_STATE[s];
  };

  // Mount once per character and size.
  useEffect(() => {
    const el = host.current;
    if (!el || !character.avatarData) return;
    const first = target(state, error, state);
    const rawData = character.avatarData as Record<string, unknown>;
    const tintedData = usesCustomColor
      ? { ...rawData, colors: { body: grokbotColor.toLowerCase(), eyes: isLightColor(grokbotColor) ? "#111318" : "#ffffff" } }
      : rawData;
    const a = createAvatar(el, {
      character: tintedData as never,
      state: first,
      size,
      ariaLabel: character.name,
      paused: !running,
      settleAfterMs: 0,
    });
    avatar.current = a;
    prev.current = state;
    // Coloured Grok Bot models: swap the round head for the model's silhouette.
    const shape = GROK_BOT_SHAPES[character.id];
    const stopShape = shape ? watchGrokBotShape(el, shape) : null;

    // Eye-safe layer split: mirror only the head clipPath + body group transform + face/eyes <g>
    // into the z-index: 3 overlay SVG so a z-index: 2 sphere-lighting canvas stays strictly below
    // the white oval eyes.
    let eyesObserver: MutationObserver | null = null;
    const overlaySvg = eyesOverlayRef.current;
    if (splitEyesOverlay && overlaySvg) {
      const syncEyes = () => {
        const srcSvg = el.querySelector("svg");
        if (!srcSvg) return;
        const srcClip = srcSvg.querySelector<SVGClipPathElement>('clipPath[id$="-head"]');
        const srcBodyGroup = srcSvg.querySelector<SVGGElement>(":scope > g");
        const srcFaceGroup = srcBodyGroup?.querySelector<SVGGElement>('g[clip-path]');
        if (!srcClip || !srcBodyGroup || !srcFaceGroup) return;

        const overlayClipId = srcClip.id + "-eyes-overlay";
        let defs = overlaySvg.querySelector("defs");
        if (!defs) {
          defs = document.createElementNS("http://www.w3.org/2000/svg", "defs");
          overlaySvg.appendChild(defs);
        }
        let dstClip = defs.querySelector("clipPath");
        if (!dstClip) {
          dstClip = document.createElementNS("http://www.w3.org/2000/svg", "clipPath");
          defs.appendChild(dstClip);
        }
        dstClip.setAttribute("id", overlayClipId);
        const srcClipPath = srcClip.querySelector("path");
        let dstClipPath = dstClip.querySelector("path");
        if (!dstClipPath) {
          dstClipPath = document.createElementNS("http://www.w3.org/2000/svg", "path");
          dstClip.appendChild(dstClipPath);
        }
        if (srcClipPath) {
          const d = srcClipPath.getAttribute("d") ?? "";
          if (dstClipPath.getAttribute("d") !== d) dstClipPath.setAttribute("d", d);
        }

        let dstBody = overlaySvg.querySelector<SVGGElement>(":scope > g");
        if (!dstBody) {
          dstBody = document.createElementNS("http://www.w3.org/2000/svg", "g");
          overlaySvg.appendChild(dstBody);
        }
        const tr = srcBodyGroup.getAttribute("transform") ?? "";
        if ((dstBody.getAttribute("transform") ?? "") !== tr) {
          if (tr) dstBody.setAttribute("transform", tr);
          else dstBody.removeAttribute("transform");
        }

        const faceClone = srcFaceGroup.cloneNode(true) as SVGGElement;
        faceClone.setAttribute("clip-path", "url(#" + overlayClipId + ")");
        dstBody.replaceChildren(faceClone);
      };
      syncEyes();
      const srcSvg = el.querySelector("svg");
      if (srcSvg) {
        eyesObserver = new MutationObserver(syncEyes);
        eyesObserver.observe(srcSvg, {
          attributes: true,
          childList: true,
          subtree: true,
          attributeFilter: ["d", "transform", "opacity", "visibility", "fill"],
        });
      }
    }

    return () => {
      eyesObserver?.disconnect();
      if (overlaySvg) overlaySvg.replaceChildren();
      stopShape?.();
      a.destroy();
      avatar.current = null;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [character.id, size, usesCustomColor ? grokbotColor : "", splitEyesOverlay]);

  // Follow Sidekix's state.
  useEffect(() => {
    const a = avatar.current;
    if (!a) return;
    const before = prev.current;
    prev.current = state;
    a.setSettleAfterMs(0);
    a.setState(target(state, error, before));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [state, error]);

  // Pause with the window.
  useEffect(() => {
    const a = avatar.current;
    if (!a) return;
    if (running) a.resume();
    else a.pause();
  }, [running]);

  const boxStyle = { width: size, height: size, left: (WINDOW - size) / 2, top: FOOT - foot * size };
  return (
    <>
      <div
        ref={host}
        className={isColouredGrokBot(character.id) || usesCustomColor ? "char-avatar is-grokbot-colour" : "char-avatar"}
        aria-hidden="true"
        style={{ ...boxStyle, zIndex: 1 }}
      />
      {splitEyesOverlay && (
        <svg
          ref={eyesOverlayRef}
          className="char-avatar-eyes-overlay"
          viewBox="-150 -150 300 300"
          aria-hidden="true"
          style={boxStyle}
        />
      )}
    </>
  );
}
