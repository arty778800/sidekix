// Drag the frameless window, but let a small movement count as a click.
//
// `startDragging` gives the mouse to Windows. If we called it on every
// pointer-down, a click would never fire. So we wait until the pointer
// moves 6 pixels, and only then start the drag.

import type { PointerEvent as ReactPointerEvent } from "react";
import { dragWindow } from "./api";
import { invoke } from "@tauri-apps/api/core";


const DRAG_AFTER_PX = 6;

export function beginDragOrClick(
  event: ReactPointerEvent<HTMLElement>,
  onClick?: () => void,
  /** Return true to handle the drag yourself (the orb's toss physics). */
  onDragStart?: (vx: number, vy: number) => boolean | void,
): void {
  if (event.button !== 0) return;
  // Cancelling pointerdown also cancels the fake click that would follow,
  // so a drag cannot also open the chat.
  event.preventDefault();
  const el = event.currentTarget;
  el.focus();
  el.setPointerCapture(event.pointerId);
  const startX = event.screenX;
  const startY = event.screenY;
  let dragging = false;

  const stopListening = () => {
    el.removeEventListener("pointermove", onMove);
    el.removeEventListener("pointerup", onUp);
    el.removeEventListener("pointercancel", onUp);
  };

  const onUp = (ev: PointerEvent) => {
    stopListening();
    if (el.hasPointerCapture(ev.pointerId)) {
      el.releasePointerCapture(ev.pointerId);
    }
    if (!dragging) onClick?.();
  };

  const onMove = (ev: PointerEvent) => {
    if (dragging) return;
    const dx = ev.screenX - startX;
    const dy = ev.screenY - startY;
    if (dx * dx + dy * dy < DRAG_AFTER_PX * DRAG_AFTER_PX) return;
    dragging = true;
    stopListening();
    if (el.hasPointerCapture(ev.pointerId)) {
      el.releasePointerCapture(ev.pointerId);
    }
    const handled = onDragStart?.(ev.screenX - startX, ev.screenY - startY);
    if (!handled) void dragWindow();
  };

  el.addEventListener("pointermove", onMove);
  el.addEventListener("pointerup", onUp);
  el.addEventListener("pointercancel", onUp);
}

// Chat-open drag (the "Ask Grok" header, or the companion while the chat is open).
//
// The native OS drag moves the window to the cursor first and only then does Rust's
// Moved handler clamp it back inside the work area, so pushing past a screen edge
// while holding the button makes the window flicker between the two positions.
// Instead, follow the cursor ourselves: every frame Rust works out where the cursor
// wants the window, clamps that BEFORE moving, and skips the move when the clamped
// spot is where the window already is. An edge then feels like a solid wall.

interface ChatDragStep {
  x: number;
  y: number;
  down: boolean;
}

// Where the OS can be polled for the cursor and the button (the Rust mouse module). Elsewhere
// the native drag stays in use.
const CAN_FOLLOW_CURSOR = /Windows|Macintosh|Mac OS X/i.test(navigator.userAgent);

let chatDragId = 0;

function stopChatDrag(id?: number): void {
  if (id === undefined || id === chatDragId) chatDragId += 1;
}

function runChatDrag(id: number, releaseCapture?: () => void): void {
  let grab: { x: number; y: number } | null = null;
  let inFlight = false;
  let frame = 0;
  const end = () => {
    if (chatDragId === id) chatDragId += 1;
    releaseCapture?.();
    cancelAnimationFrame(frame);
    window.removeEventListener("pointerup", end, true);
    window.removeEventListener("pointercancel", end, true);
    window.removeEventListener("mouseup", end, true);
    window.removeEventListener("blur", end);
  };
  window.addEventListener("pointerup", end, true);
  window.addEventListener("pointercancel", end, true);
  window.addEventListener("mouseup", end, true);
  window.addEventListener("blur", end);

  const tick = () => {
    if (chatDragId !== id || !grab) return;
    frame = requestAnimationFrame(tick);
    if (inFlight) return;
    inFlight = true;
    void invoke<ChatDragStep>("chat_drag_step", { ox: grab.x, oy: grab.y })
      .then((step) => {
        if (!step.down) end();
      })
      .catch(() => end())
      .finally(() => {
        inFlight = false;
      });
  };

  // Grab offset: where the cursor is relative to the window's top-left, both in
  // physical screen pixels, read at the moment the drag starts.
  void Promise.all([
    invoke<{ x: number; y: number }>("orb_bounds"),
    invoke<{ x: number; y: number }>("orb_cursor"),
  ])
    .then(([bounds, cursor]) => {
      if (chatDragId !== id) return;
      grab = { x: Math.round(cursor.x - bounds.x), y: Math.round(cursor.y - bounds.y) };
      frame = requestAnimationFrame(tick);
    })
    .catch(() => end());
}

/**
 * Like beginDragOrClick, but once the pointer moves 6 px the window follows the cursor
 * through the pre-clamped chat drag instead of the native OS drag. A press that never
 * moves 6 px is still a click (onClick).
 */
export function beginChatDragOrClick(
  event: ReactPointerEvent<HTMLElement>,
  onClick?: () => void,
): void {
  if (event.button !== 0) return;
  if (!CAN_FOLLOW_CURSOR) {
    beginDragOrClick(event, onClick);
    return;
  }
  event.preventDefault();
  const el = event.currentTarget;
  el.focus();
  const pointerId = event.pointerId;
  try {
    el.setPointerCapture(pointerId);
  } catch {
    // Capture is best effort; the window listeners below still see the release.
  }
  const startX = event.screenX;
  const startY = event.screenY;
  let dragging = false;

  const release = () => {
    try {
      if (el.hasPointerCapture(pointerId)) el.releasePointerCapture(pointerId);
    } catch {
      // ignore
    }
  };

  const stopListening = () => {
    el.removeEventListener("pointermove", onMove);
    el.removeEventListener("pointerup", onUp);
    el.removeEventListener("pointercancel", onUp);
    window.removeEventListener("blur", onBlur);
  };

  const onBlur = () => {
    stopListening();
    release();
    if (dragging) stopChatDrag();
  };

  const onUp = () => {
    stopListening();
    release();
    if (!dragging) onClick?.();
  };

  const onMove = (ev: PointerEvent) => {
    if (dragging) return;
    // The button came up without us seeing the release: treat it as a finished press.
    if ((ev.buttons & 1) === 0) {
      onUp();
      return;
    }
    const dx = ev.screenX - startX;
    const dy = ev.screenY - startY;
    if (dx * dx + dy * dy < DRAG_AFTER_PX * DRAG_AFTER_PX) return;
    dragging = true;
    stopListening();
    // Keep pointer capture so the moves keep coming while the cursor is past the
    // screen edge or outside the window; the drag loop ends itself on release.
    chatDragId += 1;
    runChatDrag(chatDragId, release);
  };

  el.addEventListener("pointermove", onMove);
  el.addEventListener("pointerup", onUp);
  el.addEventListener("pointercancel", onUp);
  window.addEventListener("blur", onBlur);
}
