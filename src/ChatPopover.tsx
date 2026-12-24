import { useEffect, useRef, useState, type PointerEvent as ReactPointerEvent, type ReactNode } from "react";
import { LayoutGroup, AnimatePresence, motion } from "motion/react";
import { SpectrumBorder, type BorderState } from "@/components/orb/SpectrumBorder";
import { OrbTip } from "./OrbTip";
import { GrainGlow } from "@/components/GrainGlow";
import { AmbientBackground, type AmbientShape } from "@/components/AmbientBackground";
import { listen } from "@tauri-apps/api/event";
import { panelSize, type ActiveProviderMode, type PanelSize } from "./api";
import type { AttentionSummary } from "./compactPill";
import { beginChatDragOrClick } from "./drag";
import { HugeiconsIcon } from "@hugeicons/react";
import { Add01Icon, ArrowExpand01Icon, ArrowShrink01Icon, Cancel01Icon, Download04Icon, Settings01Icon } from "@hugeicons/core-free-icons";
import {
  GlassPopover,
  GlassPopoverClose,
  GlassPopoverContent,
  GlassPopoverDescription,
  GlassPopoverTitle,
  GlassPopoverTrigger,
} from "@/components/liquid-glass/glass-popover";
import {
  GlassDialog,
  GlassDialogContent,
  GlassDialogDescription,
  GlassDialogTitle,
} from "@/components/liquid-glass/glass-dialog";
import { GlassToaster } from "@/components/liquid-glass/glass-toast";

export interface ChatTabInfo {
  id: string;
  title: string;
}

export interface PopoverChange {
  reason: string;
  cancel: () => void;
  /** The DOM event behind the change (a press outside, a focus change), if any. */
  event?: Event;
}

interface ChatPopoverProps {
  /** The chat should be showing. It unfolds from the orb once the window has grown. */
  open: boolean;
  /** The orb sits at the bottom of the window, so the popover opens upward. */
  up: boolean;
  /** v0.8.8: browser-style chat tabs, each with its own messages. */
  tabs: ChatTabInfo[];
  activeTab: string;
  settingsOpen: boolean;
  onSelectTab: (id: string) => void;
  onCloseTab: (id: string) => void;
  onNewTab: () => void;
  onToggleSettings: () => void;
  onOpenChange: (open: boolean, change: PopoverChange) => void;
  onSettled: (open: boolean) => void;
  /** First-run wizard, shown in a dialog instead of the popover. */
  wizard: ReactNode | null;
  onWizardDismiss: () => void;
  /** The window or the app is hidden (fullscreen autohide), so the background stops. */
  hidden?: boolean;
  /** v0.8.16: "Hold Right Shift to talk", from the real binding. Empty: no hint. */
  talkHint?: string;
  /** v0.8.25: the thread has messages (or Settings is open): the background backs off so text stays readable. */
  calm?: boolean;
  /** v0.8.18: what the border does: calm at idle, quicker and brighter when Sidekix is busy. */
  borderState?: BorderState;
  /** Ambient dark-glass background (default on). Off brings back Grain glow. */
  glassBackground?: boolean;
  glassShape?: AmbientShape;
  /** v0.8.22: files are being dragged over Sidekix. */
  dropActive?: boolean;
  /** Phase 1 subscription-auth: active provider mode pill shown in the chat header. */
  providerMode?: ActiveProviderMode;
  providerFallbackReason?: string;
  /** Phase 2: label of the provider that answered (e.g. "Claude Code"). */
  providerLabel?: string;
  /** Phase 2: flavor id when a subscription CLI answered. */
  providerFlavor?: string;
  /** Full parity: a spawned companion's chat shows its own name instead of "Ask Grok". */
  title?: string;
  /** Full parity: a spawned companion's provider picker, right after the provider pill. */
  headerExtra?: ReactNode;
  /** Compact pill: the panel is a small single-bar pill (or a short reply above that bar). */
  compact?: boolean;
  /** Compact pill: no visible messages yet, so the pill is just the one bar. */
  compactEmpty?: boolean;
  /** Compact pill: the user expanded the panel by hand (show the shrink-to-pill button). */
  manualExpanded?: boolean;
  onToggleExpand?: () => void;
  /** Phase A3: unified attention summary across approvals, questions, and unread replies. */
  attention?: AttentionSummary;
  onAttentionClick?: () => void;
  children: ReactNode;
}

/**
 * The chat popup, built from Liquid Glass UI's GlassPopover. The orb is the trigger:
 * an invisible 132 px button over it, so the popover's glass grows out of the orb itself.
 * The panel stands 4 px clear of the orb, 404 by 520 px, where the old panel was.
 */
export function ChatPopover({
  open,
  up,
  tabs,
  activeTab,
  settingsOpen,
  onSelectTab,
  onCloseTab,
  onNewTab,
  onToggleSettings,
  onOpenChange,
  onSettled,
  wizard,
  onWizardDismiss,
  hidden = false,
  talkHint = "",
  calm = false,
  borderState = "idle",
  glassBackground = true,
  glassShape = "drops",
  dropActive = false,
  providerMode = "api_key",
  providerFallbackReason,
  providerLabel,
  providerFlavor,
  title,
  headerExtra,
  compact = false,
  compactEmpty = false,
  manualExpanded = false,
  onToggleExpand,
  attention,
  onAttentionClick,
  children,
}: ChatPopoverProps) {
  // Mounted closed first, so the popover has an orb-sized button to unfold from.
  const [ready, setReady] = useState(false);
  useEffect(() => {
    let second = 0;
    const first = requestAnimationFrame(() => {
      second = requestAnimationFrame(() => setReady(true));
    });
    return () => {
      cancelAnimationFrame(first);
      cancelAnimationFrame(second);
    };
  }, []);

  // The popover takes its anchor from the press that opens it, so a controlled `open` alone
  // has nothing to unfold from. Pressing the trigger ourselves gives it the orb.
  const [pressed, setPressed] = useState(false);
  const wanted = ready && open && !wizard;
  useEffect(() => {
    if (!wanted) {
      setPressed(false);
      return;
    }
    if (pressed) return;
    document.querySelector<HTMLButtonElement>("[data-orb-trigger]")?.click();
  }, [wanted, pressed]);
  const showPopover = wanted && pressed;

  // The panel is placed by the layout and never scrolls as a whole (its thread scrolls inside).
  // WebKit can still scroll a clipped box to reveal the focused composer, which slides the panel's
  // content up out of its own frame; put it back whenever that happens.
  useEffect(() => {
    const onScroll = (event: Event) => {
      const el = event.target;
      if (!(el instanceof HTMLElement) || !el.classList.contains("orb-panel")) return;
      if (el.scrollTop !== 0) el.scrollTop = 0;
      if (el.scrollLeft !== 0) el.scrollLeft = 0;
    };
    document.addEventListener("scroll", onScroll, true);
    return () => document.removeEventListener("scroll", onScroll, true);
  }, []);

  // v0.8.3: panel size (logical px), remembered in settings. Default 520x680, min 420x520.
  const [panel, setPanel] = useState({ width: 520, height: 680 });
  const panelRef = useRef(panel);
  panelRef.current = panel;
  useEffect(() => {
    let alive = true;
    panelSize()
      .then((size) => {
        if (alive && size.width > 0 && size.height > 0) setPanel(size);
      })
      .catch(() => undefined);
    // v0.8.4: Rust shrinks the shown panel when the screen cannot fit it (e.g. big companion).
    const unlisten = listen<PanelSize>("panel-size", (event) => {
      const size = event.payload;
      if (size.width > 0 && size.height > 0) setPanel(size);
    });
    return () => {
      alive = false;
      void unlisten.then((off) => off());
    };
  }, []);

  const drag = useRef<{ x: number; y: number; w: number; h: number; cx: number; cy: number; sent: number } | null>(null);
  const onResizeDown = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (event.button !== 0) return;
    event.preventDefault();
    event.stopPropagation();
    event.currentTarget.setPointerCapture(event.pointerId);
    drag.current = {
      x: event.screenX,
      y: event.screenY,
      w: panelRef.current.width,
      h: panelRef.current.height,
      cx: event.currentTarget.dataset.cx === "w" ? -1 : 1,
      cy: event.currentTarget.dataset.cy === "n" ? -1 : 1,
      sent: 0,
    };
  };
  const onResizeMove = (event: ReactPointerEvent<HTMLDivElement>) => {
    const d = drag.current;
    if (!d) return;
    // The panel is centred on the orb sideways and grows away from it vertically,
    // so the dragged corner follows the pointer when the size changes by twice the move.
    const width = Math.max(420, Math.round(d.w + 2 * d.cx * (event.screenX - d.x)));
    const height = Math.max(520, Math.round(d.h + d.cy * (event.screenY - d.y)));
    const now = performance.now();
    if (now - d.sent < 32) return;
    d.sent = now;
    void panelSize(width, height, false)
      .then((size) => setPanel(size))
      .catch(() => undefined);
  };
  const onResizeUp = (event: ReactPointerEvent<HTMLDivElement>) => {
    const d = drag.current;
    if (!d) return;
    drag.current = null;
    const width = Math.max(420, Math.round(d.w + 2 * d.cx * (event.screenX - d.x)));
    const height = Math.max(520, Math.round(d.h + d.cy * (event.screenY - d.y)));
    void panelSize(width, height, true)
      .then((size) => setPanel(size))
      .catch(() => undefined);
  };
  // Drag the whole window (chat panel and companion together) by the "Ask Grok" header.
  // The window is one Tauri window holding both, so moving it moves everything at once, and
  // Rust's Moved handler clamps it and remembers the companion's new foot (no snap back).
  // Same path as dragging the companion with the chat open: a cursor-following drag that
  // clamps to the screen edges before moving, so the edge is a solid wall. The +,
  // settings and close buttons keep their own clicks.
  const [headDragging, setHeadDragging] = useState(false);
  const onHeadPointerDown = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (event.button !== 0) return;
    const target = event.target as HTMLElement | null;
    if (target?.closest("button, a, input, textarea, select, [role='button'], .chat-head-btns")) return;
    setHeadDragging(true);
    const end = () => {
      setHeadDragging(false);
      window.removeEventListener("pointerup", end, true);
      window.removeEventListener("pointercancel", end, true);
      window.removeEventListener("mouseup", end, true);
      window.removeEventListener("blur", end);
    };
    window.addEventListener("pointerup", end, true);
    window.addEventListener("pointercancel", end, true);
    window.addEventListener("mouseup", end, true);
    window.addEventListener("blur", end);
    beginChatDragOrClick(event);
  };

  const corner = (cx: "w" | "e", cy: "n" | "s") => (
    <div
      key={cx + cy}
      className={`panel-resize panel-resize-${cy}${cx}`}
      data-cx={cx}
      data-cy={cy}
      title="Drag to resize"
      aria-hidden="true"
      onPointerDown={onResizeDown}
      onPointerMove={onResizeMove}
      onPointerUp={onResizeUp}
      onPointerCancel={onResizeUp}
    />
  );

  return (
    <>
      <div className="orb-anchor">
        <GlassPopover
          open={showPopover}
          tempo="quick"
          from={up ? "bottom" : "top"}
          onOpenChange={(next, details) => {
            if (next) setPressed(true);
            onOpenChange(next, { reason: String(details.reason), cancel: () => details.cancel(), event: details.event });
          }}
          onOpenChangeComplete={onSettled}
        >
          <GlassPopoverTrigger
            aria-label="Ask Grok"
            data-orb-trigger=""
            className="pointer-events-none absolute! top-6! left-6! size-[132px]! h-[132px]! rounded-full! border-0! bg-transparent! p-0! opacity-0! shadow-none! outline-none!"
          />
          <GlassPopoverContent
            side={up ? "top" : "bottom"}
            sideOffset={4}
            initialFocus="#composer"
            data-laid="1"
            className={`orb-ui orb-panel rounded-[22px] p-3 text-white!${calm ? " is-calm" : ""}`}
            data-compact={compact ? "1" : undefined}
            data-compact-empty={compact && compactEmpty ? "1" : undefined}
            style={{ width: panel.width, height: panel.height }}
          >
            {glassBackground ? (
              <AmbientBackground active={showPopover && !hidden} shape={glassShape} />
            ) : (
              <GrainGlow active={showPopover && !hidden} />
            )}
            <div className="orb-panel-content relative z-[1] flex h-full min-h-0 flex-col gap-2">
              <div
                className={`chat-head chat-head-drag${headDragging ? " is-dragging" : ""}`}
                title="Drag to move"
                onPointerDown={onHeadPointerDown}
              >
                <div className="chat-head-text">
                  <div className="chat-title-row">
                    <GlassPopoverTitle className="chat-title">{title ?? "Ask Grok"}</GlassPopoverTitle>
                    <OrbTip
                      text={providerPillTip(providerMode, providerFallbackReason, providerLabel)}
                    >
                      <span className={`provider-pill is-${providerPillTone(providerMode, providerFlavor)}`}>
                        {providerMode === "api_key_fallback"
                          ? "API Fallback"
                          : providerMode === "subscription_cli"
                            ? providerLabel ?? "SuperGrok CLI"
                            : providerMode === "local"
                              ? "Local"
                              : "API"}
                      </span>
                    </OrbTip>
                    {headerExtra}
                  </div>
                  {talkHint ? <GlassPopoverDescription className="talk-hint">{talkHint}</GlassPopoverDescription> : null}
                </div>
                <div className="chat-head-btns">
                  {attention && attention.total > 0 && (
                    <OrbTip
                      text={[
                        attention.pendingApprovals ? `${attention.pendingApprovals} approval${attention.pendingApprovals > 1 ? "s" : ""}` : "",
                        attention.waitingQuestions ? `${attention.waitingQuestions} question${attention.waitingQuestions > 1 ? "s" : ""}` : "",
                        attention.unreadReplies ? `${attention.unreadReplies} unread repl${attention.unreadReplies > 1 ? "ies" : "y"}` : "",
                      ]
                        .filter(Boolean)
                        .join(" · ")}
                    >
                      <button
                        type="button"
                        className="attention-pill orb-plain"
                        aria-label={`${attention.total} items need attention`}
                        onClick={onAttentionClick}
                      >
                        <span className="attention-dot" aria-hidden="true" />
                        <span>{attention.total}</span>
                      </button>
                    </OrbTip>
                  )}
                  {onToggleExpand && (compact || manualExpanded) && (
                    <OrbTip text={compact ? "Expand to the full chat" : "Shrink to the small pill"}>
                      <button
                        type="button"
                        className="chat-hdr-btn chat-expand-btn"
                        aria-label={compact ? "Expand to the full chat" : "Shrink to the small pill"}
                        aria-pressed={!compact}
                        onClick={onToggleExpand}
                      >
                        <HugeiconsIcon icon={compact ? ArrowExpand01Icon : ArrowShrink01Icon} size={16} />
                      </button>
                    </OrbTip>
                  )}
                  <OrbTip text="New chat tab">
                    <button type="button" className="chat-hdr-btn" aria-label="New chat tab" onClick={onNewTab}>
                      <HugeiconsIcon icon={Add01Icon} size={18} />
                    </button>
                  </OrbTip>
                  <OrbTip text="Settings">
                    <button
                      type="button"
                      className={`chat-hdr-btn${settingsOpen ? " on" : ""}`}
                      aria-label="Settings"
                      aria-pressed={settingsOpen}
                      onClick={onToggleSettings}
                    >
                      <HugeiconsIcon icon={Settings01Icon} size={18} />
                    </button>
                  </OrbTip>
                  <OrbTip text="Shrink to the orb" align="end">
                    <GlassPopoverClose aria-label="Shrink to the orb" className="hdr-close size-8 h-8 w-8 px-0!">
                      <HugeiconsIcon icon={Cancel01Icon} size={18} />
                    </GlassPopoverClose>
                  </OrbTip>
                </div>
              </div>
              <LayoutGroup id="chat-tabs">
                <div className="chat-tabs" role="tablist" aria-label="Chats">
                  <AnimatePresence initial={false}>
                    {tabs.map((tab) => {
                      const active = tab.id === activeTab && !settingsOpen;
                      return (
                        <motion.div
                          key={tab.id}
                          layout="position"
                          className={`chat-tab${active ? " active" : ""}`}
                          initial={{ opacity: 0, scale: 0.8 }}
                          animate={{ opacity: 1, scale: 1 }}
                          exit={{ opacity: 0, scale: 0.8 }}
                          transition={{ type: "spring", stiffness: 520, damping: 34 }}
                        >
                          {active && (
                            <motion.span
                              layoutId="chat-tab-pill"
                              className="chat-tab-pill"
                              transition={{ type: "spring", stiffness: 520, damping: 38 }}
                            />
                          )}
                          <button
                            type="button"
                            role="tab"
                            aria-selected={active}
                            className="chat-tab-main orb-plain"
                            title={tab.title}
                            onClick={() => onSelectTab(tab.id)}
                          >
                            {tab.title}
                          </button>
                          <button
                            type="button"
                            className="chat-tab-x orb-plain"
                            aria-label={`Close ${tab.title}`}
                            onClick={() => onCloseTab(tab.id)}
                          >
                            <HugeiconsIcon icon={Cancel01Icon} size={12} />
                          </button>
                        </motion.div>
                      );
                    })}
                  </AnimatePresence>
                </div>
              </LayoutGroup>
              <div className="panel-body">{children}</div>
            </div>
            {dropActive && (
              <div className="drop-hint" role="status" aria-live="polite">
                <div className="drop-hint-card">
                  <HugeiconsIcon icon={Download04Icon} size={26} />
                  <span>Drop to add to chat</span>
                </div>
              </div>
            )}
            <SpectrumBorder active={showPopover && !hidden} state={borderState} />
            {compact ? null : up ? (
              <>
                {corner("w", "n")}
                {corner("e", "n")}
              </>
            ) : (
              <>
                {corner("w", "s")}
                {corner("e", "s")}
              </>
            )}
          </GlassPopoverContent>
        </GlassPopover>
      </div>
      <GlassDialog
        open={!!wizard}
        onOpenChange={(next) => {
          if (!next) onWizardDismiss();
        }}
      >
        <GlassDialogContent className="orb-ui w-[380px] max-h-[600px] overflow-y-auto rounded-[22px] p-4 text-white!">
          <GlassDialogTitle>Welcome to Sidekix</GlassDialogTitle>
          <GlassDialogDescription>Two quick steps and Grok is on your desktop.</GlassDialogDescription>
          {wizard}
        </GlassDialogContent>
      </GlassDialog>
      <GlassToaster gather={false} side="top" align="center" shortcut={null} />
    </>
  );
}

/** Phase 2: color tone for the chat header provider pill. */
function providerPillTone(mode: ActiveProviderMode, flavor?: string): string {
  if (mode === "api_key_fallback") return "fallback";
  if (mode === "local") return "local";
  if (mode === "subscription_cli") {
    switch (flavor) {
      case "claude":
        return "cli is-claude";
      case "codex":
        return "cli is-codex";
      case "gemini":
        return "cli is-gemini";
      case "custom":
        return "cli is-custom";
      default:
        return "cli";
    }
  }
  return "api";
}

function providerPillTip(mode: ActiveProviderMode, reason?: string, label?: string): string {
  if (mode === "api_key_fallback") return `Fell back to xAI API key${reason ? `: ${reason}` : ""}`;
  if (mode === "subscription_cli") return `Using your ${label ?? "SuperGrok CLI"} subscription via a warm CLI session`;
  if (mode === "local") return "Using your local OpenAI-compatible model";
  return "Using direct xAI API key";
}

