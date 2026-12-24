import { isValidElement, useEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import { motion } from "motion/react";
import ReactMarkdown from "react-markdown";
import { openUrl } from "@tauri-apps/plugin-opener";
import { HugeiconsIcon } from "@hugeicons/react";
import { FileExportIcon } from "@hugeicons/core-free-icons";
import { GlassPopoverClose } from "@/components/liquid-glass/glass-popover";
import { toast } from "@/components/liquid-glass/glass-toast";
import type { ChatInstantHit, ChatMessage, LivePreviewPayload, SourceLink } from "./api";
import { LivePreviewCard } from "./components/LivePreviewCard";
import { TaskChecklist, formatThinkingElapsed } from "./TaskChecklist";
import {
  QuestionCard,
  formatQuestionAnswersText,
  parseInlineQuestions,
  type ActiveQuestionPrompt,
  type QuestionAnswerItem,
} from "./QuestionCard";
import { CodeBlock, CopyButton, textOf } from "./CodeBlock";
import { Composer } from "./Composer";
import { BlurFade } from "@/components/magicui/blur-fade";
import type { Job } from "./job";
import type { AbilityIcon } from "./abilities";
import { DocTray, type DocTrayActions } from "./DocTray";
import { PermissionCards } from "./PermissionCard";
import { TaskPermsPill } from "./TaskPerms";
import type { TimedAsk } from "./PermissionCard";
import { LONG_ANSWER, type Tray } from "./trayTypes";


/** The pointer position goes into --mx / --my: the quick buttons light up under the cursor. */
function spot(event: ReactPointerEvent<HTMLElement>) {
  const el = event.currentTarget;
  const rect = el.getBoundingClientRect();
  const k = el.offsetWidth > 0 && rect.width > 0 ? rect.width / el.offsetWidth : 1;
  el.style.setProperty("--mx", `${((event.clientX - rect.left) / k).toFixed(1)}px`);
  el.style.setProperty("--my", `${((event.clientY - rect.top) / k).toFixed(1)}px`);
}

/** Opens a link in the browser and says so. */
function openLink(href: string) {
  void openUrl(href);
  toast("Opened in your browser");
}

/** A quick button in the empty chat: an action from the registry that is switched on. */
export interface QuickAction {
  id: string;
  label: string;
  icon: AbilityIcon;
  /** The panel closes first (a snip needs the screen clear). */
  closePanel?: boolean;
}

export interface UiMessage extends ChatMessage {
  pending?: boolean;
  sources?: SourceLink[];
  previews?: LivePreviewPayload[];
  /** What Grok was actually sent for this turn, when it differs from what the chat shows. */
  apiContent?: string;
  /** Set on a turn that carries a captured window: that window's title. */
  shotTitle?: string;
  /** v0.8.21: the context-tray card this turn's picture belongs to (removing the card drops the picture). */
  ctxId?: string;
  instant?: ChatInstantHit;
}

interface ChatPanelProps {
  messages: UiMessage[];
  draft: string;
  busy: boolean;
  error: string | null;
  attachment: string | null;
  muted: boolean;
  status: string;
  onDraft: (value: string) => void;
  onSend: () => void;
  onClearAttachment: () => void;
  onToggleMute: () => void;
  /** The quick buttons (v0.8.20: from the action list, so Settings > Actions & Shortcuts decides them). */
  quick: QuickAction[];
  onQuick: (id: string) => void;
  /** The steps of what Sidekix is doing now, shown as a checklist above the conversation. */
  job: Job | null;
  onStop: () => void;
  /** Hovering "Analyze window": outline the window it would capture. */
  onPreview: (on: boolean) => void;
  /** Grok is still answering (not just speaking afterwards): show Stop instead of Send. */
  streaming?: boolean;
  /** v0.8.16: the mic is recording. */
  listening?: boolean;
  /** v0.8.16: Grok's voice is playing. */
  speaking?: boolean;
  /** v0.8.16: click-to-talk from the mic button. */
  onMic: () => void;
  /** v0.8.21: this tab's document tray and what its cards do. */
  tray: Tray;
  trayKey: string;
  trayActions: DocTrayActions;
  /** v0.8.23: Grok's waiting Allow / Deny requests. */
  permissions: TimedAsk[];
  onPermission: (key: number, decision: "allow" | "always" | "deny") => void;
  /** v0.9.5.3: Allow all / Deny all on a collapsed stack of cards. */
  onPermissionAll?: (decision: "allow" | "deny") => void;
  /** Save a code block as a file, or a long reply as a .md file (both become Output cards). */
  onSaveCode: (lang: string, code: string) => void;
  onSavePreview?: (filename: string, content: string) => void;
  onSaveReply: (content: string) => void;
  /** Compact pill: hide the empty "Ask Grok anything" hero and quick buttons. */
  hideEmpty?: boolean;
  /** Phase A6: active question prompts from the agent/runtime. */
  questions?: ActiveQuestionPrompt[];
  onAnswerQuestion?: (key: number, answers: QuestionAnswerItem[]) => void;
  onSkipQuestion?: (key: number) => void;
  /** Phase A6: submit an inline question card answer as the next chat turn. */
  onSendInlineQuestionAnswer?: (text: string) => void;
}


export function ChatPanel({
  messages,
  draft,
  busy,
  error,
  attachment,
  muted,
  status: _status,
  onDraft,
  onSend,
  onClearAttachment,
  onToggleMute,
  quick,
  onQuick,
  job,
  onStop,
  onPreview,
  streaming = false,
  listening = false,
  speaking = false,
  onMic,
  tray,
  trayKey,
  trayActions,
  permissions,
  onPermission,
  onPermissionAll,
  onSaveCode,
  onSavePreview,
  onSaveReply,
  hideEmpty = false,
  questions = [],
  onAnswerQuestion,
  onSkipQuestion,
  onSendInlineQuestionAnswer,
}: ChatPanelProps) {
  const threadRef = useRef<HTMLOListElement>(null);
  const [zoom, setZoom] = useState<{ src: string; title: string } | null>(null);
  const [moreOpenIdx, setMoreOpenIdx] = useState<number | null>(null);
  const [dismissedInline, setDismissedInline] = useState<Record<number, boolean>>({});
  const [busyStartedAt, setBusyStartedAt] = useState<number | null>(null);
  const [tickNow, setTickNow] = useState(Date.now());

  useEffect(() => {
    if (busy) {
      setBusyStartedAt((prev) => prev ?? Date.now());
      const timer = window.setInterval(() => setTickNow(Date.now()), 500);
      return () => window.clearInterval(timer);
    }
    setBusyStartedAt(null);
  }, [busy]);

  const busyElapsedMs = busyStartedAt ? Math.max(0, tickNow - busyStartedAt) : 0;
  const showStandaloneElapsed = busy && (!job || job.steps.length === 0) && busyElapsedMs >= 5000;

  function quoteIntoComposer(text: string) {
    const snippet = text.trim().replace(/\s+/g, " ").slice(0, 140);
    const quote = `> ${snippet}${text.trim().length > 140 ? "…" : ""}\n\n`;
    onDraft(draft ? `${quote}${draft}` : quote);
    window.setTimeout(() => document.getElementById("composer")?.focus(), 20);
  }

  const canSend = !busy && (draft.trim().length > 0 || !!attachment);
  const working = !!job && !job.finished;
  const previewProps = {
    onPointerEnter: () => onPreview(true),
    onPointerLeave: () => onPreview(false),
    onFocus: () => onPreview(true),
    onBlur: () => onPreview(false),
  };

  useEffect(() => {
    const thread = threadRef.current;
    if (thread) thread.scrollTop = thread.scrollHeight;
  }, [messages]);

  return (
    <>
      {job && <TaskChecklist job={job} onStop={onStop} />}
      {showStandaloneElapsed && (
        <div className="thinking-activity-row" aria-live="polite">
          <span className="thinking-activity-label">Thinking…</span>
          <span className="thinking-elapsed">{formatThinkingElapsed(busyElapsedMs)}</span>
        </div>
      )}
      <TaskPermsPill />
      <ol className="thread" ref={threadRef} aria-label="Conversation">
        {messages.length === 0 && !working && !hideEmpty && (
          <li className="empty">
            <BlurFade delay={0.04} offset={8}>
              <p>Ask Grok anything. Say “research …” and it searches with sources. Highlight text anywhere and use the highlighted-text shortcut (in Settings, Actions and Shortcuts) to explain, summarize, translate or rewrite it.</p>
            </BlurFade>
            <div className="quick">
              {quick.map((action, index) => (
                <BlurFade key={action.id} delay={0.1 + index * 0.07} offset={10}>
                  {action.closePanel ? (
                    <GlassPopoverClose className="quick-btn" onPointerMove={spot} onClick={() => onQuick(action.id)}>
                      <HugeiconsIcon icon={action.icon} />
                      {action.label}
                    </GlassPopoverClose>
                  ) : (
                    <button
                      type="button"
                      className="orb-plain quick-btn"
                      {...(action.id === "analyze" ? previewProps : {})}
                      onPointerMove={spot}
                      onClick={() => {
                        if (action.id === "analyze") onPreview(false);
                        onQuick(action.id);
                      }}
                    >
                      <HugeiconsIcon icon={action.icon} />
                      {action.label}
                    </button>
                  )}
                </BlurFade>
              ))}
            </div>
          </li>
        )}
        {messages.map((message, index) =>
          message.role === "assistant" && message.pending && !message.content && !(message.previews && message.previews.length > 0) ? null : (
          <motion.li
            className={`turn ${message.role}`}
            key={index}
            initial={index >= messages.length - 2 ? { opacity: 0, y: 14, scale: 0.97 } : false}
            animate={{ opacity: 1, y: 0, scale: 1 }}
            transition={{ type: "spring", stiffness: 420, damping: 32, mass: 0.8 }}
            style={{ transformOrigin: message.role === "user" ? "100% 100%" : "0% 100%" }}
          >
            <span className="who">{message.role === "user" ? "You" : "Grok"}</span>
            {message.imageDataUrl &&
              (message.shotTitle ? (
                <button
                  type="button"
                  className="shot orb-plain"
                  title="Open larger"
                  onClick={() => setZoom({ src: message.imageDataUrl!, title: message.shotTitle! })}
                >
                  <img className="thumb" src={message.imageDataUrl} alt={`Captured window: ${message.shotTitle}`} />
                  <span className="shot-title">{message.shotTitle}</span>
                </button>
              ) : (
                <img className="thumb" src={message.imageDataUrl} alt="Attached" />
              ))}
            {message.role === "assistant" ? (
              <div className="bubble markdown" aria-busy={message.pending && !message.content ? true : undefined}>
                {message.content ? (
                  <ReactMarkdown
                    components={{
                      pre: ({ children }) => {
                        const child = Array.isArray(children) ? children[0] : children;
                        let lang = "";
                        if (isValidElement<{ className?: string }>(child)) {
                          lang = /language-([\w+#-]+)/.exec(child.props.className ?? "")?.[1] ?? "";
                        }
                        return <CodeBlock code={textOf(children)} lang={lang.toLowerCase()} onSave={onSaveCode} />;
                      },
                      a: ({ href, children }) => (
                        <a
                          href={href}
                          onClick={(event) => {
                            event.preventDefault();
                            if (href && /^https?:/i.test(href)) openLink(href);
                          }}
                        >
                          {children}
                        </a>
                      ),
                    }}
                  >
                    {message.content}
                  </ReactMarkdown>
                ) : null}
                {message.previews && message.previews.length > 0 && (
                  <div className="lpc-stack">
                    {message.previews.map((item, pIdx) => (
                      <LivePreviewCard key={`${item.title}-${pIdx}`} preview={item} onSaveFile={onSavePreview} />
                    ))}
                  </div>
                )}
                {message.sources && message.sources.length > 0 && (
                  <ul className="sources">
                    {message.sources.map((source) => (
                      <li key={source.url}>
                        <a
                          href={source.url}
                          onClick={(event) => {
                            event.preventDefault();
                            if (/^https?:/i.test(source.url)) openLink(source.url);
                          }}
                        >
                          {source.title || source.url}
                        </a>
                      </li>
                    ))}
                  </ul>
                )}
              </div>
            ) : (
              <p className="bubble">{message.content}</p>
            )}
            {message.role === "assistant" && !message.pending && !dismissedInline[index] && (() => {
              const inlineQ = parseInlineQuestions(message.content);
              if (!inlineQ) return null;
              return (
                <QuestionCard
                  prompt={inlineQ}
                  compact={hideEmpty}
                  onSubmit={(answers) => {
                    setDismissedInline((prev) => ({ ...prev, [index]: true }));
                    const formatted = formatQuestionAnswersText(inlineQ, answers);
                    if (onSendInlineQuestionAnswer) onSendInlineQuestionAnswer(formatted);
                  }}
                  onSkipAll={() => setDismissedInline((prev) => ({ ...prev, [index]: true }))}
                />
              );
            })()}
            {message.role === "assistant" && message.instant && (
              <div className="instant-chat-chip" title="Ran locally with zero LLM tokens">
                ⚡ Instant{(message.instant.stepCount ?? 1) > 1 ? " (" + message.instant.stepCount + " steps)" : ""}{message.instant.title ? " · " + message.instant.title : ""} · {message.instant.elapsedMs} ms · Saved ~{(message.instant.estMsSaved / 1000).toFixed(1)}s
              </div>
            )}
            {!message.pending && message.content.trim() && (
              <div className="reply-actions msg-actions-hover">
                <CopyButton text={message.content} label="Copy message" />
                <button
                  type="button"
                  className="msg-act-btn orb-plain"
                  title="Reply / quote into composer"
                  aria-label="Reply to message"
                  onClick={() => quoteIntoComposer(message.content)}
                >
                  Reply
                </button>
                {message.role === "assistant" && (
                  <div className="msg-more-wrap">
                    <button
                      type="button"
                      className="msg-act-btn orb-plain"
                      title="More actions"
                      aria-label="More message actions"
                      aria-expanded={moreOpenIdx === index}
                      onClick={() => setMoreOpenIdx((cur) => (cur === index ? null : index))}
                    >
                      ···
                    </button>
                    {moreOpenIdx === index && (
                      <div className="msg-more-menu" role="menu">
                        <button
                          type="button"
                          className="orb-plain msg-more-item"
                          role="menuitem"
                          onClick={() => {
                            onSaveReply(message.content);
                            setMoreOpenIdx(null);
                          }}
                        >
                          <HugeiconsIcon icon={FileExportIcon} size={13} />
                          Save as .md
                        </button>
                        <button
                          type="button"
                          className="orb-plain msg-more-item"
                          role="menuitem"
                          onClick={() => {
                            void navigator.clipboard?.writeText(message.content);
                            toast("Copied");
                            setMoreOpenIdx(null);
                          }}
                        >
                          Copy raw text
                        </button>
                      </div>
                    )}
                  </div>
                )}
                {message.role === "assistant" && message.content.length >= LONG_ANSWER && (
                  <button
                    type="button"
                    className="copy-btn orb-plain"
                    title="Save as a .md file"
                    aria-label="Save this reply as a .md file"
                    onClick={() => onSaveReply(message.content)}
                  >
                    <span className="copy-ico" aria-hidden="true">
                      <HugeiconsIcon icon={FileExportIcon} size={14} />
                    </span>
                  </button>
                )}
              </div>
            )}
          </motion.li>
        ))}
      </ol>
      {attachment && (
        <div className="attach">
          <img src={attachment} alt="Ready to send" />
          <button type="button" onClick={onClearAttachment}>
            Remove
          </button>
        </div>
      )}
      {questions.map((q) => (
        <QuestionCard
          key={q.key}
          prompt={q.prompt}
          compact={hideEmpty}
          onSubmit={(answers) => onAnswerQuestion?.(q.key, answers)}
          onSkipAll={() => onSkipQuestion?.(q.key)}
        />
      ))}
      <PermissionCards asks={permissions} onAnswer={onPermission} onAnswerAll={onPermissionAll} />
      <DocTray key={trayKey} tray={tray} actions={trayActions} />
      <Composer
        draft={draft}
        placeholder={attachment ? "Ask about this image" : "Message Grok"}
        busy={busy}
        working={working}
        streaming={streaming}
        listening={listening}
        speaking={speaking}
        muted={muted}
        canSend={canSend}
        onDraft={onDraft}
        onSend={onSend}
        onStop={onStop}
        onMic={onMic}
        onToggleMute={onToggleMute}
        onQuick={onQuick}
        preview={previewProps}
        onPreview={onPreview}
      />
      {error && (
        <p className="error" role="alert">
          {error}
        </p>
      )}
      {zoom && (
        <div className="shot-zoom" role="dialog" aria-label={`Captured window: ${zoom.title}`}>
          <button type="button" className="orb-plain" onClick={() => setZoom(null)} aria-label="Close the larger picture">
            <img src={zoom.src} alt={`Captured window: ${zoom.title}`} />
          </button>
          <p>{zoom.title}. Click to close.</p>
        </div>
      )}
    </>
  );
}
