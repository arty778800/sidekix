import { useEffect, useMemo, useRef, useState } from "react";
import { startClickThroughReporter } from "./clickThrough";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import {
  BUDDY_ID,
  IS_BUDDY_CHAT,
  PROVIDER_CHOICES,
  REQUEST_BASE,
  WINDOW_LABEL,
  buddyChainGet,
  buddyChainSet,
  buddyChatInfo,
  expectedProvider,
  requestBelongsHere,
  type BuddyChatInfo,
} from "./buddyScope";
import { emit, listen, type UnlistenFn } from "@tauri-apps/api/event";
import {
  analyzeWindow,
  askGrok,
  answerPermission,
  fileInfo,
  docToMarkdown,
  type PermissionAsk,
  cancelRequest,
  copySelection,
  STOPPED,
  errorText,
  getMedia,
  getSettings,
  loadTabs,
  buddyTakeHandoff,
  instantActionsTryRun,
  type ChatInstantHit,
  mediaControl,
  notifyUser,
  orbReady,
  orbLayout,
  applyPageLayout,
  type PageLayout,
  pickAction,
  previewTarget,
  readDrop,
  dropLog,
  requestSnip,
  saveTabs,
  saveSettings,
  revealWindow,
  setWindowMode,
  speak,
  transcribe,
  type ChatMessage,
  type MediaInfo,
  type PickAction,
  type PcStatus,
  type WindowShot, progressLabel } from "./api";
import { matchAction } from "./intents";
import { open as openFileDialog } from "@tauri-apps/plugin-dialog";
import { characterById, CHARACTERS, DEFAULT_CHARACTER } from "./characters/registry";
import { fluffyWriting } from "./characters/FluffyFigure";
import { setVisiFigure } from "./characters/VisiFigure";
import { setGrokBotColor, setGrokBotMod } from "./characters/GrokBot3DFigure";
import { setCatMuted, setCatShowRig, setCatSounds } from "./components/orb/CatCompanion";
import { invoke } from "@tauri-apps/api/core";
import { finishJob, newJob, pushStep, relabel, type Job } from "./job";
import { toast } from "@/components/liquid-glass/glass-toast";
import { ChatPanel, type QuickAction, type UiMessage } from "./ChatPanel";
import { type TimedAsk } from "./PermissionCard";
import { APPROVAL_TIMEOUT_MS } from "./approvalStack";
import { ChatPopover } from "./ChatPopover";
import { LaunchFace, shouldPlayLaunchFace } from "./LaunchFace";
import { MediaCard } from "./MediaCard";
import type { MediaIntent } from "./mediaIntent";
import { OrbStage, type Mood } from "./OrbStage";
import { RadialMenu } from "./RadialMenu";
import { SettingsForm, type SettingsSectionId } from "./SettingsForm";
import { CommandPalette } from "./CommandPalette";
import { buildAbilities, chordOf, isShown, type Ability, type ActionRunner } from "./abilities";
import {
  effectiveProviderMode,
  quitApp,
  type ActiveProviderMode,
  type ProviderModeStatus,
  islandBuddyEvent,
  islandUpdateAttention,
  type Settings,
} from "./api";
import { wantsResearch } from "./research";
import { imagePrompt, pickLabel, textPrompt } from "./pickActions";
import type { DocTrayActions } from "./DocTray";
import { copyDoc, openDoc, revealDoc, saveDocTo, saveDocument } from "./docActions";
import {
  EMPTY_TRAY,
  TRAY_MAX,
  answerFileName,
  codeBlocksOf,
  codeFileName,
  dataUrlBytes,
  newItemId,
  persistable,
  preview as textPreview,
  type Tray,
  type TrayItem,
} from "./trayTypes";
import { Wizard } from "./Wizard";
import { playMp3, startMic, stopMic, stopSpeech } from "./voice";
import { setCompanionMotion, setLatched, setLatchHooks, setOrbMode, settle } from "./companion";
import {
  buildChainContext,
  cdpLaunchChrome,
  cdpRebind,
  cdpWebLinkStatus,
  latchAttach,
  latchDetach,
  latchHold,
  latchNextTarget,
  latchPreviewOff,
  latchProbe,
  latchRead,
  latchWatch,
  meldPalette,
  setMeldLook,
  STALE_MS,
  type ChainItem,
  type WebLinkStatus,
} from "./latch";
import { LatchStrip } from "./LatchStrip";
import { usePeekMorph } from "./peekMorph";
import { anchorSlotForChat, anchorSlotBottom, waitForResizePaint } from "./slotAnchor";
import { buildDocContext, DocChips, type DocChip } from "./DocChips";
import { setPanelOverride } from "./api";
import { COMPACT_EMPTY_H, COMPACT_MAX_H, COMPACT_QUESTION_MAX_H, COMPACT_W, isVisibleMessage, needsLargeWindow, summarizeAttention } from "./compactPill";
import type { ActiveQuestionPrompt, QuestionAnswerItem, QuestionPromptPayload } from "./QuestionCard";
import { answerQuestion } from "./api";

type Mode = "orb" | "chat" | "menu";

/** What Grok is asked about a captured window. `question` is the user's own, if they asked one. */
function analysisPrompt(shot: WindowShot, question: string | null) {
  const lines = [
    "This is a screenshot of the window I'm using right now.",
    `Window title: ${shot.title || "(none)"}`,
    `App: ${shot.process || "unknown"}`,
  ];
  if (shot.url) lines.push(`Address bar: ${shot.url}`);
  lines.push("");
  lines.push(
    question
      ? `My question about it: ${question}\nAnswer that, using what's on screen.`
      : "Explain what's on screen, the key points, and what I might want to do next. Keep it concise.",
  );
  return lines.join("\n");
}

/** What Grok is asked about a circled area of the screen. */
const AREA_PROMPT = "What's in this area? Help me with it.";
/** What Grok is asked when the user accepts help with an error dialog. */
const ERROR_QUESTION = "This window just showed an error. What went wrong, and how do I fix it?";

function forVoice(text: string) {
  const plain = text.replace(/\[([^\]]+)\]\([^)]+\)/g, "$1");
  const first = plain.split(/\n\s*\n/)[0] ?? plain;
  return first.slice(0, 420);
}

/** Companion size from Settings, as the CSS variable the orb slot scales by. */
function applyCompanionScale(percent: number | undefined) {
  const scale = Math.min(200, Math.max(50, percent || 100)) / 100;
  document.documentElement.style.setProperty("--companion-scale", String(scale));
}

/** "Hold Right Shift to talk": says the real push-to-talk binding, nothing when there is none. */
/** "Hold Right Shift or Ctrl+Shift+V to talk": the talk ways that are on, from the action list and Settings. */
function talkHintFor(settings: Settings): string {
  const chord = chordOf("talk", settings).trim();
  const verb = settings.talkMode === "toggle" ? "press" : "hold";
  const ways: { verb: string; keys: string }[] = [];
  if (settings.pttRightShift !== false) ways.push({ verb: "hold", keys: "Right Shift" });
  if (chord) ways.push({ verb, keys: chord });
  if (ways.length === 0) return "";
  const text = ways.map((way, index) => (index > 0 && way.verb === ways[0].verb ? way.keys : `${way.verb} ${way.keys}`)).join(" or ");
  return `${text.charAt(0).toUpperCase()}${text.slice(1)} to talk`;
}

export default function App() {
  useEffect(() => startClickThroughReporter(), []);
  const [mode, setMode] = useState<Mode>("orb");
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [messages, setMessages] = useState<UiMessage[]>([]);
  const [draft, setDraft] = useState("");
  const [attachment, setAttachment] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [listening, setListening] = useState(false);
  const [speaking, setSpeaking] = useState(false);
  const [errorFlash, setErrorFlash] = useState(false);
  const [error, setError] = useState<string | null>(null);
  /** v0.8.22: files are being dragged over Sidekix: the chat panel shows "Drop to add to chat". */
  const [dropActive, setDropActive] = useState(false);
  const [notice, setNotice] = useState("");
  const [away, setAway] = useState(false);
  const [alertOn, setAlertOn] = useState(false);
  const [stats, setStats] = useState<PcStatus | null>(null);
  /** v0.8.21: each tab's document tray, by tab id. */
  const [trays, setTrays] = useState<Record<string, Tray>>({});
  const traysRef = useRef<Record<string, Tray>>({});
  /** The context card of the picture waiting in the message box. */
  const attachCtxRef = useRef<string | null>(null);
  const statsRef = useRef<PcStatus | null>(null);
  statsRef.current = stats;
  /** v0.8.20: which quick buttons are on (Settings > Actions & Shortcuts). */
  const [actionShow, setActionShow] = useState<Record<string, boolean>>({});
  const [ripple, setRipple] = useState(0);
  const [muted, setMuted] = useState(false);
  // v0.8.6: command palette, the settings section it asked for, the shortcuts shown in it,
  // and whether Grok is still answering (the composer's Stop button).
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [settingsSection, setSettingsSection] = useState<SettingsSectionId | undefined>(undefined);
  const [shortcutSettings, setShortcutSettings] = useState<Settings | null>(null);
  const [streaming, setStreaming] = useState(false);
  const [talkHint, setTalkHint] = useState("");
  const voiceCtl = useRef<{ begin: () => boolean; end: (send: boolean) => void } | null>(null);
  const [statusLine, setStatusLine] = useState("");
  const [wizard, setWizard] = useState(false);
  const [chatUp, setChatUp] = useState(false);
  // What Windows says is playing; `stamp` changes with each update from it.
  const [media, setMedia] = useState<{ info: MediaInfo | null; stamp: number }>({ info: null, stamp: 0 });
  const [launchFace, setLaunchFace] = useState(false);
  const [showEyes, setShowEyes] = useState(false);
  // v0.8.11: ambient background in the chat panel (Sidekix's own dark-glass orbs since v0.8.33).
  const [glassBackground, setGlassBackground] = useState(true);
  const [glassShape, setGlassShape] = useState<"drops" | "egg">("drops");
  const [providerMode, setProviderMode] = useState<ActiveProviderMode>("api_key");
  const [providerFallbackReason, setProviderFallbackReason] = useState<string | undefined>(undefined);
  const [providerLabel, setProviderLabel] = useState<string | undefined>(undefined);
  const [providerFlavor, setProviderFlavor] = useState<string | undefined>(undefined);
  const [skin, setSkin] = useState(DEFAULT_CHARACTER);
  const skinRef = useRef(skin);
  skinRef.current = skin;
  // The steps of the current job (capture, send, research, write), shown as a checklist.
  const [job, setJobState] = useState<Job | null>(null);
  const jobRef = useRef<Job | null>(null);
  const previewing = useRef(false);
  // The chat is a popover that unfolds from the orb. `wantOpen` is what we ask of it;
  // the window grows before it opens and shrinks after it has folded away.
  const [wantOpen, setWantOpen] = useState(false);
  const popoverOpen = useRef(false);
  const showToken = useRef(0);
  const messagesRef = useRef<UiMessage[]>([]);
  // v0.8.8: chat tabs. `messages` / `messagesRef` are the active tab's; the others wait in
  // `tabStore`. A request keeps writing into the tab it started in (`streamTab`).
  const [tabIds, setTabIds] = useState<string[]>(["t1"]);
  const [activeTab, setActiveTab] = useState("t1");
  const [tabTick, setTabTick] = useState(0);
  // v0.9.1 snap to window: the windows this companion is stuck to (oldest first) and its anchor.
  const [chain, setChainState] = useState<ChainItem[]>([]);
  // v0.9.4: documents converted to Markdown by MarkItDown, sent with each question until removed.
  const [docs, setDocs] = useState<DocChip[]>([]);
  const docsRef = useRef<DocChip[]>([]);
  const writeDocs = (next: DocChip[]) => {
    docsRef.current = next;
    setDocs(next);
  };
  const patchDoc = (id: string, patch: Partial<DocChip>) => writeDocs(docsRef.current.map((doc) => (doc.id === id ? { ...doc, ...patch } : doc)));
  const chainRef = useRef<ChainItem[]>([]);
  const anchorRef = useRef(0);
  // Full parity: which spawned companion this chat window belongs to (null in the main window).
  const [buddyInfo, setBuddyInfo] = useState<BuddyChatInfo | null>(null);
  const [buddyOverride, setBuddyOverride] = useState("");
  const buddyAnswered = useRef(false);
  const readsRef = useRef(new Map<number, Promise<void>>());
  const titleTimers = useRef(new Map<number, number>());
  const latchApi = useRef<{
    drop: () => Promise<boolean>;
    lost: (hwnd: number) => void;
    gone: (hwnd: number) => void;
    title: (hwnd: number, title: string) => void;
    stackAdd: (target: { hwnd: number; title: string; process: string }) => void;
    stackRemove: (hwnd: number) => void;
  } | null>(null);
  const tabIdsRef = useRef<string[]>(["t1"]);
  const activeTabRef = useRef("t1");
  const tabStore = useRef(new Map<string, UiMessage[]>());
  const streamTab = useRef<string | null>(null);
  const requestIds = useRef(REQUEST_BASE);
  /** v0.9.6: per request, ends the chat's wait at once when Stop is pressed. */
  const stopWaiters = useRef(new Map<number, () => void>());
  const replies = useRef(0);
  const historyReady = useRef(false);
  const recording = useRef(false);
  // Push-to-talk with spawned sidekicks: Left/Right arrows move the selection while the key is held.
  // pttRole: "recorder" = this chat owns the microphone for this hold; "selected" = arrows moved the
  // listening look here (no microphone); null = not part of this hold.
  const pttRole = useRef<"recorder" | "selected" | null>(null);
  // Whether this chat was folded down when push-to-talk picked it (so it folds back when unpicked).
  const pttFoldedBefore = useRef(false);
  // Auto-collapse after send: timer of a collapse waiting out its short beat (0 = none).
  const collapseTimer = useRef(0);

  // ---- Compact pill: the chat opens as one small single-bar pill and only grows to the full
  // saved panel when the content needs it (see compactPill.ts). The size is a temporary Rust
  // override per window, so the saved panel size (settings.json) never changes.
  const [manualExpanded, setManualExpanded] = useState(false);
  const manualExpandedRef = useRef(false);
  manualExpandedRef.current = manualExpanded;
  /** Last compact height applied (null = full panel, undefined = nothing applied yet). */
  const appliedPill = useRef<{ w: number; h: number } | null | undefined>(undefined);
  /** Last measured compact height for a short reply, reused when the chat reopens. */
  const lastPillH = useRef(COMPACT_EMPTY_H);
  const [pillTick, setPillTick] = useState(0);
  const modeRef = useRef(mode);
  const mutedRef = useRef(muted);
  const busyRef = useRef(busy);
  modeRef.current = mode;
  mutedRef.current = muted;
  busyRef.current = busy;

  function setJob(next: Job | null) {
    jobRef.current = next;
    setJobState(next);
  }

  /** A new job, unless one is already running (a capture that is about to be sent). */
  function ensureJob() {
    const current = jobRef.current;
    if (current && !current.finished) return current;
    const fresh = newJob();
    setJob(fresh);
    return fresh;
  }

  function step(id: string, label: string, toolCount?: number) {
    setJob(pushStep(ensureJob(), id, label, Date.now(), toolCount));
  }

  function endJob(ok: boolean, stopped = false) {
    const current = jobRef.current;
    if (!current || current.finished) return;
    const done = finishJob(current, ok, Date.now(), stopped);
    setJob(done);
    window.setTimeout(() => {
      if (jobRef.current?.token === done.token) setJob(null);
    }, 5000);
  }

  /** The checklist's Stop: cancels the reply in flight, or drops the capture in progress. */
  function stopJob() {
    const current = jobRef.current;
    // v0.9.6: Stop always ends the reply in the chat too, even if the Rust side is stuck.
    const release = (id: number) => {
      const wake = stopWaiters.current.get(id);
      stopWaiters.current.delete(id);
      wake?.();
    };
    if (!current || current.finished) {
      // A plain chat reply has no checklist request id stored; cancel the latest one.
      if (busyRef.current && requestIds.current > 0) {
        void cancelRequest(requestIds.current).catch(() => undefined);
        release(requestIds.current);
      }
      return;
    }
    setJob({ ...current, stopped: true });
    if (current.requestId !== undefined) {
      void cancelRequest(current.requestId).catch(() => undefined);
      release(current.requestId);
    } else {
      endJob(false, true);
    }
  }

  /** Hovering "Analyze window": outline the window it would capture. */
  function preview(on: boolean) {
    if (on === previewing.current) return;
    previewing.current = on;
    void previewTarget(on).catch(() => undefined);
  }

  async function show(next: Mode) {
    // Opening the chat again drops a collapse that is still waiting out its short beat.
    if (next !== "orb" && collapseTimer.current) {
      window.clearTimeout(collapseTimer.current);
      collapseTimer.current = 0;
    }
    const token = ++showToken.current;
    if (next === "chat") {
      if (modeRef.current === "chat") {
        // Already in chat mode (maybe folding): just ask for it to be open.
        setWantOpen(true);
        return;
      }
      // Stop bounce/toss/settle physics before the window grows into the chat. A physics
      // frame that lands after the resize would move the big chat window to the small
      // companion window's coordinates and drop it below the taskbar.
      setOrbMode(false);
      // Anchor the slot to the edge that stays put across the resize, before the window moves.
      await anchorSlotForChat();
      // Compact pill: pick the opening size before the window grows, so it never flashes full.
      await applyPill(desiredPill()).catch(() => undefined);
      const beforeH = window.innerHeight;
      const actual = await setWindowMode("chat");
      if (token !== showToken.current) {
        void revealWindow().catch(() => undefined);
        return;
      }
      await waitForResizePaint(beforeH);
      if (token !== showToken.current) {
        void revealWindow().catch(() => undefined);
        return;
      }
      await revealWindow().catch(() => undefined);
      if (token !== showToken.current) return;
      setChatUp(actual === "chatup");
      setMode("chat");
      setWantOpen(true);
      setOrbMode(false);
      return;
    }
    if (modeRef.current === "chat") {
      // Fold the popover back into the orb first; the window shrinks after.
      setWantOpen(false);
      if (popoverOpen.current) {
        // The popover's own "finished" callback fires too early for a glass that animates in WebGL,
        // so give the quick close (200 ms) a little more than it needs before the window shrinks.
        await new Promise<void>((resolve) => window.setTimeout(resolve, 480));
      }
      if (token !== showToken.current) return;
    }
    // Leaving chat: keep the slot on the edge that stays put while the window shrinks.
    if (modeRef.current === "chat") anchorSlotBottom(!!document.querySelector(".app.is-up"));
    const beforeH = window.innerHeight;
    await setWindowMode(next);
    if (token !== showToken.current) {
      void revealWindow().catch(() => undefined);
      return;
    }
    popoverOpen.current = false;
    setChatUp(false);
    setMode(next);
    setSettingsOpen(false);
    await waitForResizePaint(beforeH);
    if (token !== showToken.current) {
      void revealWindow().catch(() => undefined);
      return;
    }
    await revealWindow().catch(() => undefined);
    if (token !== showToken.current) return;
    setOrbMode(next === "orb");
  }

  /** "Pause the music" and friends: done on the PC, answered in one line, Grok not called. */
  /** What a media command comes to, as a sentence. "toggle" is the play / pause key. */
  async function mediaReply(intent: MediaIntent | "toggle"): Promise<string> {
    try {
      const info = await getMedia();
      if (!info) return "Nothing is playing right now.";
      if (intent === "whats-playing") {
        const what = info.artist ? `“${info.title}” by ${info.artist}` : `“${info.title}”`;
        return info.status === "playing" ? `Playing ${what}.` : `${what} is paused.`;
      }
      if (intent === "pause" && info.status !== "playing") return "It's already paused.";
      if (intent === "play" && info.status === "playing") return "It's already playing.";
      const done = await mediaControl(intent);
      const words: Record<string, string> = {
        toggle: info.status === "playing" ? "Paused." : "Playing.",
        pause: "Paused.",
        play: "Playing.",
        next: "Skipped to the next track.",
        previous: "Back to the previous track.",
      };
      return done ? (words[intent] ?? "Done.") : "That player doesn't allow that.";
    } catch {
      return "I couldn't reach the media player. Try the buttons on the card.";
    }
  }

  async function handleMediaIntent(intent: MediaIntent | "toggle", said: string) {
    const reply = await mediaReply(intent);
    messagesRef.current = [
      ...messagesRef.current,
      { role: "user", content: said, pending: false },
      { role: "assistant", content: reply, pending: false },
    ];
    setMessages(messagesRef.current);
    setDraft("");
  }

  /** A media action: spoken or typed, it answers in the chat; from a key or a button it just says so in a toast. */
  async function mediaRun(intent: MediaIntent | "toggle", said?: string) {
    if (said) {
      if (modeRef.current !== "chat") await show("chat");
      await handleMediaIntent(intent, said);
    } else {
      toast(await mediaReply(intent));
    }
  }

  /** Read out the PC numbers Sidekix already has. */
  async function sayStats(said?: string) {
    const now = statsRef.current;
    let reply = "I don't have PC readings yet. Give it a few seconds and try again.";
    if (now) {
      const head = `CPU ${Math.round(now.cpu)}% · RAM ${Math.round(now.ram)}% · Disk ${Math.round(now.disk)}%`;
      const gpu = now.gpuTemp != null ? `GPU ${Math.round(now.gpuTemp)}°` : now.gpuNote;
      reply = gpu ? `${head} · ${gpu}` : head;
    }
    await sayLocally(said ?? "PC stats", reply);
  }

  /** Run an action by id. false: nobody handled it (a spoken phrase then goes on to Grok). */
  async function runAction(id: string, arg?: string, said?: string): Promise<boolean> {
    const ability = abilitiesRef.current.find((item) => item.id === id);
    if (!ability) return false;
    try {
      return (await ability.run(arg, said)) !== false;
    } catch (err) {
      setError(errorText(err));
      return true;
    }
  }

  /**
   * A file from the picker or a drop. A picture is attached to the next message. Any other file
   * (v0.8.23) becomes a Context card only: Grok gets its name, path, size and type with each
   * request and reads it with read_file when it needs to. Nothing goes into the message box.
   */
  /** v0.9.4: a PDF, Office, HTML or CSV file: converted to Markdown with MarkItDown, shown as a chip. */
  async function attachDoc(path: string, name: string) {
    const id = newItemId();
    writeDocs([...docsRef.current.filter((doc) => doc.path !== path), { id, name, path, converting: true }]);
    dropLog(`converting ${name} to Markdown`);
    try {
      const doc = await docToMarkdown(path);
      patchDoc(id, { converting: false, markdown: doc.markdown, tokens: doc.tokens, truncated: doc.truncated, path: doc.path });
      toast(`${name}: ~${doc.tokens >= 1000 ? `${(doc.tokens / 1000).toFixed(1)}k` : doc.tokens} tokens of Markdown${doc.truncated ? " (cut to fit)" : ""}`);
      dropLog(`converted ${name} via ${doc.via}: ~${doc.tokens} tokens`);
    } catch (err) {
      const message = errorText(err);
      patchDoc(id, { converting: false, error: message });
      dropLog(`could not convert ${name}: ${message}`);
    }
  }

  async function attachPath(path: string) {
    try {
      const info = await fileInfo(path);
      await show("chat");
      setError(null);
      if (/\.(pdf|docx|xlsx|pptx|html?|csv)$/i.test(info.name)) {
        await attachDoc(info.path, info.name);
        return;
      }
      if (info.kind === "image") {
        const file = await readDrop(path);
        if (file.kind === "image" && file.imageDataUrl) {
          const item = addToTray("context", { kind: "image", name: file.name, size: file.size ?? dataUrlBytes(file.imageDataUrl), thumb: file.imageDataUrl, staged: "attachment", path: info.path });
          setAttachment(file.imageDataUrl);
          attachCtxRef.current = item.id;
          dropLog(`added picture ${file.name} to the Context tray`);
          return;
        }
      }
      const kind = info.kind === "text" ? "text" : "file";
      addToTray("context", { kind, name: info.name, size: info.size, path: info.path, text: info.path });
      toast(`${info.name} is in this chat's context`);
      dropLog(`added ${info.name} (${info.size} bytes) to the Context tray as a reference`);
    } catch (err) {
      const message = errorText(err);
      dropLog(`could not add ${path}: ${message}`);
      setError(message);
    }
  }

  /** Several files dropped together: each becomes a Context card. */
  async function attachPaths(paths: string[]) {
    for (const path of paths.slice(0, 10)) await attachPath(path);
  }

  // ---- document tray (v0.8.21) ----
  function trayOf(id: string): Tray {
    return traysRef.current[id] ?? EMPTY_TRAY;
  }

  function setTray(id: string, next: Tray) {
    traysRef.current = { ...traysRef.current, [id]: next };
    setTrays(traysRef.current);
  }

  function addToTray(side: "context" | "outputs", item: Omit<TrayItem, "id" | "at">, tabId = activeTabRef.current): TrayItem {
    const full: TrayItem = { ...item, id: newItemId(), at: Date.now() };
    const current = trayOf(tabId);
    setTray(tabId, { ...current, [side]: [full, ...current[side]].slice(0, TRAY_MAX) });
    return full;
  }

  /** Take an item's effects out of the chat: its waiting picture or text, and the picture in the turn it came with. */
  function releaseContext(item: TrayItem, tabId: string) {
    if (attachCtxRef.current === item.id) {
      attachCtxRef.current = null;
      setAttachment(null);
    }
    const staged = item.stagedText;
    if (staged) setDraft((current) => current.replace(staged, "").replace(/\n{3,}/g, "\n\n").trim());
    const turns = tabMessages(tabId);
    if (turns.some((message) => message.ctxId === item.id && message.imageDataUrl)) {
      writeTab(tabId, turns.map((message) => (message.ctxId === item.id ? { ...message, imageDataUrl: undefined } : message)));
    }
  }

  function removeContext(item: TrayItem, tabId = activeTabRef.current) {
    releaseContext(item, tabId);
    const current = trayOf(tabId);
    setTray(tabId, { ...current, context: current.context.filter((other) => other.id !== item.id) });
  }

  function clearContext(tabId = activeTabRef.current) {
    if (docsRef.current.length) writeDocs([]);
    const current = trayOf(tabId);
    if (current.context.length === 0) {
      toast("This chat has no context to clear.");
      return;
    }
    for (const item of current.context) releaseContext(item, tabId);
    setTray(tabId, { ...current, context: [] });
    toast("Context cleared", { id: "context" });
  }

  /** Write a document into Sidekix's documents folder and add its card to the Output tray. */
  async function saveOutput(kind: "code" | "markdown", name: string, content: string) {
    const tabId = activeTabRef.current;
    try {
      const doc = await saveDocument(tabId, name, content);
      addToTray("outputs", { kind, name: doc.name, size: doc.size, path: doc.path, text: textPreview(content) }, tabId);
      toast(`Saved ${doc.name} to the Output tray`);
    } catch (err) {
      toast(errorText(err));
    }
  }

  const saveCode = (lang: string, code: string) => saveOutput("code", codeFileName(lang), code);
  const saveReply = (content: string) => saveOutput("markdown", answerFileName(content), content);

  /** "Save last output": the last code block of Grok's latest reply, or else the whole reply as .md. */
  async function saveLastOutput() {
    const last = [...tabMessages(activeTabRef.current)].reverse().find((message) => message.role === "assistant" && !message.pending && message.content.trim());
    if (!last) {
      toast("Nothing to save yet.");
      return;
    }
    const blocks = codeBlocksOf(last.content);
    const block = blocks[blocks.length - 1];
    if (block) await saveCode(block.lang, block.code);
    else await saveReply(last.content);
  }

  // ---- v0.8.23: Grok's file tools ----
  const [permAsks, setPermAsks] = useState<TimedAsk[]>([]);
  const [activeQuestions, setActiveQuestions] = useState<ActiveQuestionPrompt[]>([]);
  const [unreadReplies, setUnreadReplies] = useState(0);

  // v0.9.5.3: backstop for the 30 s auto-deny. The backend sends tool-permission-done when a card
  // times out; if that ever goes missing, a card older than 30 s (plus a small grace) is dropped.
  useEffect(() => {
    if (permAsks.length === 0) return;
    const timer = window.setInterval(() => {
      const now = Date.now();
      setPermAsks((list) => {
        const kept = list.filter((ask) => now < ask.askedAt + APPROVAL_TIMEOUT_MS + 1500);
        return kept.length === list.length ? list : kept;
      });
    }, 1000);
    return () => window.clearInterval(timer);
  }, [permAsks.length]);

  function answerAsk(key: number, decision: "allow" | "always" | "deny") {
    setPermAsks((list) => list.filter((ask) => ask.key !== key));
    void answerPermission(key, decision);
  }

  // v0.9.5.3: "Allow all" / "Deny all" on the collapsed stack answers every waiting card once.
  function answerAllAsks(decision: "allow" | "deny") {
    const keys = permAsks.map((ask) => ask.key);
    setPermAsks([]);
    for (const key of keys) void answerPermission(key, decision);
  }

  /** The files in a tab's Context tray that Grok can read (pictures go as images instead). */
  function contextRefs(tabId: string) {
    return trayOf(tabId)
      .context.filter((item) => item.path && item.kind !== "image" && item.kind !== "snip" && item.kind !== "window")
      .map((item) => ({ name: item.name, path: item.path ?? "", size: item.size, kind: item.kind }));
  }

  const trayActions: DocTrayActions = {
    onRemove: (item) => removeContext(item),
    onOpen: (item) => void openDoc(item),
    onCopy: (item) => void copyDoc(item),
    onSave: (item) => void saveDocTo(item),
    onReveal: (item) => void revealDoc(item),
  };

  function tabMessages(id: string): UiMessage[] {
    return id === activeTabRef.current ? messagesRef.current : (tabStore.current.get(id) ?? []);
  }

  function writeTab(id: string, next: UiMessage[]) {
    if (!tabIdsRef.current.includes(id)) return;
    if (id === activeTabRef.current) {
      messagesRef.current = next;
      setMessages(next);
    } else {
      tabStore.current.set(id, next);
      setTabTick((n) => n + 1);
    }
  }

  function setTabs(ids: string[], active: string) {
    tabIdsRef.current = ids;
    activeTabRef.current = active;
    setTabIds(ids);
    setActiveTab(active);
  }

  function freshTabId() {
    return `t${Date.now().toString(36)}${Math.random().toString(36).slice(2, 5)}`;
  }

  function switchTab(id: string) {
    setSettingsOpen(false);
    if (id === activeTabRef.current || !tabIdsRef.current.includes(id)) return;
    tabStore.current.set(activeTabRef.current, messagesRef.current);
    const next = tabStore.current.get(id) ?? [];
    tabStore.current.delete(id);
    messagesRef.current = next;
    setMessages(next);
    setTabs(tabIdsRef.current, id);
    setAttachment(null);
    setError(null);
  }

  function newTab() {
    if (tabIdsRef.current.length >= 12) {
      toast("That's 12 tabs. Close one first.");
      return;
    }
    setSettingsOpen(false);
    const id = freshTabId();
    tabStore.current.set(activeTabRef.current, messagesRef.current);
    messagesRef.current = [];
    setMessages([]);
    setTabs([...tabIdsRef.current, id], id);
    setAttachment(null);
    setError(null);
    setDraft("");
    setManualExpanded(false);
  }

  function closeTab(id: string) {
    const ids = tabIdsRef.current;
    const at = ids.indexOf(id);
    if (at < 0) return;
    if (busyRef.current && streamTab.current === id) stopJob();
    if (ids.length === 1) {
      // The last tab never goes: it just starts over, empty.
      const fresh = freshTabId();
      tabStore.current.clear();
      traysRef.current = {};
      setTrays({});
      messagesRef.current = [];
      setMessages([]);
      setTabs([fresh], fresh);
      setAttachment(null);
      setError(null);
      return;
    }
    const rest = ids.filter((other) => other !== id);
    tabStore.current.delete(id);
    const { [id]: _gone, ...otherTrays } = traysRef.current;
    traysRef.current = otherTrays;
    setTrays(otherTrays);
    if (id === activeTabRef.current) {
      const next = rest[Math.min(at, rest.length - 1)];
      const restored = tabStore.current.get(next) ?? [];
      tabStore.current.delete(next);
      messagesRef.current = restored;
      setMessages(restored);
      setTabs(rest, next);
      setAttachment(null);
      setError(null);
    } else {
      setTabs(rest, activeTabRef.current);
    }
  }

  /** "Clear history": the current tab only. */
  function clearTab() {
    if (busyRef.current && streamTab.current === activeTabRef.current) {
      toast("Stop the reply first.");
      return;
    }
    messagesRef.current = [];
    setMessages([]);
    setAttachment(null);
    setTray(activeTabRef.current, EMPTY_TRAY);
    toast("Tab cleared", { id: "tab-cleared" });
  }

  /** Settings > Clear saved history: every tab goes. */
  function resetTabs() {
    tabStore.current.clear();
    traysRef.current = {};
    setTrays({});
    messagesRef.current = [];
    setMessages([]);
    const id = freshTabId();
    setTabs([id], id);
  }

  function tabTitle(id: string) {
    const first = tabMessages(id).find((message) => message.role === "user");
    const text = (first?.content ?? "").replace(/\s+/g, " ").trim();
    if (!text) return "New chat";
    return text.length > 22 ? `${text.slice(0, 21)}…` : text;
  }

  // ---- v0.9.1 snap to window + context chain ----------------------------------------------

  function writeChain(next: ChainItem[]) {
    chainRef.current = next;
    setChainState(next);
    // The buddy stage window owns the meld look and the physics; the chat only keeps context.
    setLatched(next.length > 0);
    document.documentElement.classList.toggle("is-latched", next.length > 0);
    void latchWatch(next.map((item) => item.hwnd)).catch(() => undefined);
    if (IS_BUDDY_CHAT) void buddyChainSet(next).catch(() => undefined);
  }

  function patchChain(hwnd: number, patch: Partial<ChainItem>) {
    if (!chainRef.current.some((item) => item.hwnd === hwnd)) return;
    writeChain(chainRef.current.map((item) => (item.hwnd === hwnd ? { ...item, ...patch } : item)));
  }

  /** Read (or re-read) one window in the chain. Concurrent asks share one read. */
  function readChainItem(hwnd: number): Promise<void> {
    const running = readsRef.current.get(hwnd);
    if (running) return running;
    patchChain(hwnd, { reading: true, error: undefined });
    const job = latchRead(hwnd)
      .then((read) => {
        patchChain(hwnd, {
          title: read.title || undefined,
          process: read.process,
          url: read.url,
          text: read.text,
          imageDataUrl: read.imageDataUrl,
          readAt: Date.now(),
          dirty: false,
          reading: false,
        });
      })
      .catch((err: unknown) => patchChain(hwnd, { reading: false, error: errorText(err), readAt: Date.now() }))
      .finally(() => readsRef.current.delete(hwnd));
    readsRef.current.set(hwnd, job);
    return job;
  }

  /** Before a question: re-read windows whose title changed or whose content is old. */
  async function freshenChain() {
    const now = Date.now();
    const stale = chainRef.current.filter((item) => item.dirty || !item.readAt || now - item.readAt > STALE_MS);
    const waits = [...stale.map((item) => readChainItem(item.hwnd)), ...readsRef.current.values()];
    if (!waits.length) return;
    step("latch", `Reading ${chainRef.current.length > 1 ? `${chainRef.current.length} stuck windows` : "the stuck window"}`);
    await Promise.race([Promise.all(waits), new Promise((resolve) => window.setTimeout(resolve, 6000))]);
  }

  /** The suction-cup squish when the companion sticks to a window. */
  function squish() {
    const root = document.documentElement;
    root.classList.remove("latch-squish");
    void root.offsetWidth;
    root.classList.add("latch-squish");
    window.setTimeout(() => root.classList.remove("latch-squish"), 720);
  }

  const meldTimer = useRef(0);
  /** Which edge of the anchor window the companion is stuck to (for placing its status pill inward). */
  const latchSide = useRef<"left" | "right">("right");
  /** Tiny status pill on the companion itself ("Stuck", "Unstuck", ...): shows at once, fades out quickly. */
  const [orbNote, setOrbNote] = useState<{ text: string; side: "left" | "right" | null; key: number } | null>(null);
  const [webLink, setWebLink] = useState<WebLinkStatus | null>(null);
  const orbNoteTimer = useRef(0);
  const orbNoteSeq = useRef(0);
  function showOrbNote(text: string, side?: "left" | "right" | null) {
    window.clearTimeout(orbNoteTimer.current);
    orbNoteSeq.current += 1;
    setOrbNote({ text, side: side === undefined ? (chainRef.current.length ? latchSide.current : null) : side, key: orbNoteSeq.current });
    orbNoteTimer.current = window.setTimeout(() => setOrbNote(null), 1700);
  }
  /** Stick to a window: squish, then melt into its border (the overlay flows in on its own). */
  async function attachTo(hwnd: number, side: "left" | "right", frac: number) {
    const palette = meldPalette(characterById(skinRef.current).id);
    latchSide.current = side;
    const head = await latchAttach(hwnd, side, frac, palette);
    anchorRef.current = hwnd;
    squish();
    window.clearTimeout(meldTimer.current);
    meldTimer.current = window.setTimeout(() => setMeldLook(true, head, palette), 300);
  }

  function unmeldLook() {
    window.clearTimeout(meldTimer.current);
    setMeldLook(false);
  }

  async function unstick(opts?: { quiet?: boolean; fall?: boolean }) {
    unmeldLook();
    anchorRef.current = 0;
    setWebLink(null);
    await latchDetach().catch(() => undefined);
    writeChain([]);
    if (!opts?.quiet) showOrbNote("Unstuck", null);
    if (opts?.fall !== false) void settle();
  }

  async function removeFromChain(hwnd: number) {
    const next = chainRef.current.filter((item) => item.hwnd !== hwnd);
    if (!next.length) return unstick();
    writeChain(next);
    if (hwnd === anchorRef.current) {
      const anchor = next[next.length - 1];
      await attachTo(anchor.hwnd, "right", 0.5).catch(() => undefined);
    }
  }

  /** "+ Add window": the last window used (or the front-most) that isn't in the chain yet. */
  async function addNextWindow() {
    if (!chainRef.current.length) {
      toast("Drag me next to a window first.");
      return;
    }
    const target = await latchNextTarget(chainRef.current.map((item) => item.hwnd)).catch(() => null);
    if (!target) {
      toast("No other window to add.");
      return;
    }
    const next = [...chainRef.current, { hwnd: target.hwnd, title: target.title, process: target.process, readAt: 0 }];
    writeChain(next);
    squish();
    showOrbNote(`Added · ${next.length} windows`);
    void readChainItem(target.hwnd);
  }

  function refreshChain() {
    for (const item of chainRef.current) void readChainItem(item.hwnd);
    toast("Refreshing window context");
  }

  /** A drag ended: stick to the window next to the drop, add it with Shift, or let go. */
  async function onLatchDrop(): Promise<boolean> {
    await latchPreviewOff().catch(() => undefined);
    const hit = await latchProbe(false).catch(() => null);
    const current = chainRef.current;
    if (!hit) {
      if (current.length) await unstick({ fall: false });
      return false;
    }
    const existing = current.some((item) => item.hwnd === hit.hwnd);
    const fresh: ChainItem = { hwnd: hit.hwnd, title: hit.title, process: hit.process, readAt: 0 };
    const next = existing ? current : hit.add && current.length ? [...current, fresh] : [fresh];
    try {
      await attachTo(hit.hwnd, hit.side, hit.frac);
    } catch (err) {
      toast(errorText(err));
      if (current.length) await unstick({ quiet: true, fall: false });
      return false;
    }
    writeChain(next);
    if (!existing) {
      showOrbNote(next.length > 1 ? `Added · ${next.length} windows` : "Stuck", hit.side);
      void readChainItem(hit.hwnd);
    }
    return true;
  }

  latchApi.current = {
    stackAdd: (target) => {
      if (!chainRef.current.length || chainRef.current.some((item) => item.hwnd === target.hwnd)) return;
      const next = [...chainRef.current, { hwnd: target.hwnd, title: target.title, process: target.process, readAt: 0 }];
      writeChain(next);
      squish();
      showOrbNote(`Stacked · ${next.length} windows`);
      void readChainItem(target.hwnd);
    },
    stackRemove: (hwnd) => {
      if (hwnd === anchorRef.current || !chainRef.current.some((item) => item.hwnd === hwnd)) return;
      writeChain(chainRef.current.filter((entry) => entry.hwnd !== hwnd));
      showOrbNote("Unstacked");
    },
    drop: onLatchDrop,
    lost: (hwnd) => {
      const rest = chainRef.current.filter((item) => item.hwnd !== hwnd);
      if (!rest.length) {
        unmeldLook();
        anchorRef.current = 0;
        writeChain([]);
        showOrbNote("Unstuck");
        void settle();
        return;
      }
      writeChain(rest);
      const anchor = rest[rest.length - 1];
      void attachTo(anchor.hwnd, "right", 0.5).catch(() => undefined);
    },
    gone: (hwnd) => {
      if (chainRef.current.some((item) => item.hwnd === hwnd)) writeChain(chainRef.current.filter((item) => item.hwnd !== hwnd));
    },
    title: (hwnd, title) => {
      patchChain(hwnd, { title, dirty: true });
      // A new page or document in that window: read it again shortly (after it loads).
      window.clearTimeout(titleTimers.current.get(hwnd));
      titleTimers.current.set(
        hwnd,
        window.setTimeout(() => void readChainItem(hwnd), 1200),
      );
    },
  };

  async function sendText(
    text: string,
    image?: string | null,
    extra?: { apiContent: string; shotTitle: string; ctxId?: string },
    opts?: { noResearch?: boolean; onSubmitted?: () => void; skipInstant?: boolean },
  ) {
    const picture = image ?? null;
    const content = text.trim() || (picture ? "What do you see in this image?" : "");
    if ((!content && !picture) || busyRef.current) return;
    setError(null);
    setNotice("");
    // v0.8.20: a short spoken or typed command ("snip", "pause", "summarize the highlighted") runs
    // its action through the registry. An action that says no (false) falls through to Grok.
    // Instant Actions (SQLite) run before the built-in phrase registry, so "open google" counts as
  // an Instant Action hit and "open a new tab" opens a Chrome tab instead of a Sidekix chat tab.
  // "open sidekix chrome" stays routed to the backend CDP launcher.
  if (!opts?.skipInstant && !picture && !extra && !chainRef.current.length && !docsRef.current.length && !/sidekix\s+chrome/i.test(content)) {
    try {
      const run = await instantActionsTryRun(content);
      if (run.executed) {
        const hitInfo: ChatInstantHit = {
          actionId: run.actionId,
          title: run.actionTitle,
          elapsedMs: run.elapsedMs,
          estMsSaved: run.estMsSaved,
          stepCount: run.stepCount,
        };
        await sayLocally(content, run.reply || "Done.", hitInfo);
        opts?.onSubmitted?.();
        return;
      }
    } catch {
      // Instant Actions unavailable: fall through to the built-in phrases / Grok.
    }
  }
  const hit = picture || extra || chainRef.current.length || docsRef.current.length ? null : matchAction(content);
    if (hit && (await runAction(hit.id, hit.arg, content))) {
      setDraft("");
      // Auto-collapse after send: a spoken/typed command that ran on the PC counts as sent.
      opts?.onSubmitted?.();
      return;
    }
    if (modeRef.current !== "chat") await show("chat");
    const tid = activeTabRef.current;
    streamTab.current = tid;
    step("send", "Sending to Grok");
    // A window picture stays with its turn, so follow-ups can still be about it
    // (the Rust side sends only the latest picture). Pictures are never saved to disk.
    const prior: ChatMessage[] = messagesRef.current
      .filter((message) => message.content.trim().length > 0 && !message.pending)
      .map((message) => ({
        role: message.role,
        content: message.apiContent ?? message.content,
        imageDataUrl: message.shotTitle ? message.imageDataUrl : undefined,
      }));
    // v0.9.6: the question shows in the chat right away, before any window re-read, and the
    // reply is marked busy from the start so nothing can leave it half set up.
    writeTab(tid, [
      ...tabMessages(tid),
      {
        role: "user",
        content,
        imageDataUrl: picture || undefined,
        apiContent: extra?.apiContent,
        shotTitle: extra?.shotTitle,
        ctxId: extra?.ctxId ?? (picture ? (attachCtxRef.current ?? undefined) : undefined),
        pending: false,
      },
      { role: "assistant", content: "", pending: true },
    ]);
    setDraft("");
    setAttachment(null);
    setBusy(true);
    busyRef.current = true;
    // Auto-collapse after send: the question is now in the chat and on its way to Grok.
    opts?.onSubmitted?.();
    setStreaming(true);
    requestIds.current += 1;
    const requestId = requestIds.current;
    const running = jobRef.current;
    if (running) setJob({ ...running, requestId });
    // Stop ends the wait here even if the Rust side never answers.
    let stopWait = () => {};
    const stoppedEarly = new Promise<never>((_, reject) => {
      stopWait = () => reject(new Error(STOPPED));
    });
    stoppedEarly.catch(() => undefined);
    stopWaiters.current.set(requestId, stopWait);
    let dead = false;
    let writing = false;
    let toolSteps = 0;
    fluffyWriting(false);
    try {
      // v0.9.1: stuck to windows, the question goes with their live content (not stored in the
      // thread, so follow-ups always get the current content instead of piling up old copies).
      let chainCtx: ReturnType<typeof buildChainContext> | null = null;
      if (!picture && !extra && chainRef.current.length) {
        await Promise.race([freshenChain(), stoppedEarly]);
        chainCtx = buildChainContext(chainRef.current);
      }
      const docCtx = !extra ? buildDocContext(docsRef.current) : null;
      const lead = [docCtx, chainCtx?.text].filter(Boolean).join("\n\n");
      const user: ChatMessage = {
        role: "user",
        content: lead ? `${lead}\n\nMy question: ${content}` : (extra?.apiContent ?? content),
        imageDataUrl: picture || chainCtx?.image || undefined,
      };
      const next = [...prior, user].slice(-24);
      await Promise.race([stoppedEarly, askGrok(requestId, next, !opts?.noResearch && wantsResearch(content), (piece) => {
        if (dead) return;
        if (!writing) {
          writing = true;
          fluffyWriting(true);
          step("write", "Writing answer");
        }
        setRipple((value) => value + 1);
        const copy = [...tabMessages(tid)];
        const last = copy[copy.length - 1];
        if (last?.role === "assistant") {
          copy[copy.length - 1] = { ...last, content: last.content + piece, pending: true };
          writeTab(tid, copy);
        }
      }, (text) => {
        if (dead) return;
        setStatusLine(text);
        if (!writing && /search|research/i.test(text)) step("research", "Researching");
      }, (sources) => {
        if (dead) return;
        const copy = [...tabMessages(tid)];
        const last = copy[copy.length - 1];
        if (last?.role === "assistant") {
          copy[copy.length - 1] = { ...last, sources };
          writeTab(tid, copy);
        }
      }, {
        context: contextRefs(tid),
        onStep: (label, count) => {
          if (dead) return;
          toolSteps += 1;
          writing = false;
          fluffyWriting(false);
          step(`tool-${toolSteps}`, label, count);
        },
        onInstant: (hit) => {
          if (dead) return;
          const copy = [...tabMessages(tid)];
          const last = copy[copy.length - 1];
          if (last?.role === "assistant") {
            copy[copy.length - 1] = { ...last, instant: hit };
            writeTab(tid, copy);
          }
        },
        onProgress: (progress) => {
          // v0.9.6: a new Grok round (after window_look or any tool) shows an explicit
          // "Thinking…" step driven by the heartbeat, instead of the last tool's label.
          if (dead || writing) return;
          const label = progressLabel(progress);
          if (label) step("think-" + progress.round, label);
        },
        onOutput: (doc) => {
          if (dead) return;
          const ext = doc.name.split(".").pop()?.toLowerCase() ?? "";
          const kind = ext === "md" || ext === "markdown" ? "markdown" : /^(txt|text|log|csv|tsv)$/.test(ext) ? "text" : "code";
          addToTray("outputs", { kind, name: doc.name, size: doc.size, path: doc.path, text: textPreview(doc.preview) }, tid);
        },
        companionId: BUDDY_ID,
        onPreview: (preview) => {
          if (dead) return;
          const copy = [...tabMessages(tid)];
          const last = copy[copy.length - 1];
          if (last?.role === "assistant") {
            copy[copy.length - 1] = { ...last, previews: [...(last.previews ?? []), preview] };
            writeTab(tid, copy);
          }
        },
      })]);
      dead = true;
      stopWaiters.current.delete(requestId);
      setStatusLine("");
      endJob(true);
      const copy = [...tabMessages(tid)];
      const last = copy[copy.length - 1];
      if (last?.role === "assistant") {
        copy[copy.length - 1] = { ...last, pending: false };
        writeTab(tid, copy);
      }
      replies.current += 1;
      setNotice(`Grok replied (${replies.current}).`);
      const reply = tabMessages(tid)[tabMessages(tid).length - 1]?.content ?? "";
      if (modeRef.current !== "chat") {
        const snippet = reply.slice(0, 140) || "Grok replied.";
        void notifyUser("Grok replied", snippet);
        setAlertOn(true);
        window.setTimeout(() => setAlertOn(false), 4000);
      }
      if (!mutedRef.current && reply.trim()) {
        setSpeaking(true);
        try {
          const mp3 = await speak(forVoice(reply));
          // Voice responses may have been turned off while the audio was being fetched.
          if (mp3 && !mutedRef.current) await playMp3(mp3);
        } catch (err) {
          setError(errorText(err));
        } finally {
          setSpeaking(false);
        }
      }
    } catch (err) {
      dead = true;
      stopWaiters.current.delete(requestId);
      setStatusLine("");
      const stopped = errorText(err) === STOPPED || !!jobRef.current?.stopped;
      endJob(false, stopped);
      if (!stopped) {
        setError(errorText(err));
        setErrorFlash(true);
        window.setTimeout(() => setErrorFlash(false), 2200);
      }
      const copy = [...tabMessages(tid)];
      const last = copy[copy.length - 1];
      if (last?.role === "assistant" && last.pending && !last.content) copy.pop();
      else if (last?.role === "assistant") copy[copy.length - 1] = { ...last, pending: false };
      writeTab(tid, copy);
    } finally {
      setPermAsks((list) => list.filter((ask) => ask.requestId !== requestId));
      streamTab.current = null;
      fluffyWriting(false);
      setBusy(false);
      busyRef.current = false;
      setStreaming(false);
    }
  }

  // Compact pill helpers (plain functions: they only read refs and the DOM).
  function pillInput() {
    const tray = traysRef.current[activeTabRef.current];
    return {
      manualExpanded: manualExpandedRef.current,
      settingsOpen,
      paletteOpen,
      wizardOpen: wizard,
      chainLength: chainRef.current.length,
      hasAttachment: !!attachment,
      docChips: docsRef.current.length,
      trayItems: tray ? tray.context.length + tray.outputs.length : 0,
      mediaCard: !!media.info,
      permissionAsks: permAsks.length,
      activeQuestions: activeQuestions.length,
      taskChecklist: !!job,
      error: !!error,
      tabCount: tabIdsRef.current.length,
      messages,
    };
  }
  function pillHasVisibleMessages() {
    return messages.some(isVisibleMessage);
  }
  /** The size the pill wants right now from state alone (measurement refines the height). */
  function desiredPill(): { w: number; h: number } | null {
    if (needsLargeWindow(pillInput())) return null;
    if (!pillHasVisibleMessages() && activeQuestions.length === 0) return { w: COMPACT_W, h: COMPACT_EMPTY_H };
    const maxH = activeQuestions.length > 0 ? COMPACT_QUESTION_MAX_H : COMPACT_MAX_H;
    return { w: COMPACT_W, h: Math.min(maxH, Math.max(COMPACT_EMPTY_H, lastPillH.current)) };
  }
  async function applyPill(next: { w: number; h: number } | null) {
    const prev = appliedPill.current;
    if (prev !== undefined && ((prev === null && next === null) || (prev && next && prev.w === next.w && prev.h === next.h))) return;
    appliedPill.current = next;
    await setPanelOverride(next ? next.w : null, next ? next.h : null);
  }

  const sendRef = useRef(sendText);
  sendRef.current = sendText;

  // ---- Auto-collapse after send: once a typed or push-to-talk message is actually submitted, fold
  // the chat back down to the companion, exactly as the header's "Shrink to the orb" (X) button does
  // (the popover reports its close, which runs show("orb"): fold the panel, then shrink the window).
  // A short beat lets the sent message land first. Nothing collapses while push-to-talk is held or
  // the mic is still recording, and an empty / cancelled / busy send never reports a submission.
  // Applies to the main Sidekix and every spawned buddy-N, since each runs this same App.
  const collapseAfterSend = () => {
    window.clearTimeout(collapseTimer.current);
    collapseTimer.current = window.setTimeout(() => {
      collapseTimer.current = 0;
      if (modeRef.current !== "chat" || recording.current) return;
      void show("orb");
    }, 220);
  };
  // The user opening the chat again (clicking the companion, push-to-talk, palette) inside that beat
  // keeps it open: a pending collapse is dropped whenever the chat is asked to open.

  /** Puts a captured window in the chat and asks Grok about it. */
  async function askAboutShot(shot: WindowShot, question: string | null, said?: string) {
    const title = shot.title || shot.process || "this window";
    toast(`Looking at ${title}`);
    setRipple((value) => value + 1);
    const display = said?.trim() || question || `Analyze window: ${title}`;
    const item = addToTray("context", { kind: "window", name: title, size: dataUrlBytes(shot.dataUrl), thumb: shot.dataUrl });
    await sendRef.current(display, shot.dataUrl, { apiContent: analysisPrompt(shot, question), shotTitle: title, ctxId: item.id });
  }

  /** "Analyze this window" from the chat, the menu, a phrase or the help bubble: the given
   * window, or else the last one that isn't Sidekix. Rust outlines it for a moment first. */
  async function analyzeLast(question: string | null, said?: string, hwnd?: number) {
    if (busyRef.current) return;
    setError(null);
    const fresh = newJob();
    setJob(pushStep(fresh, "capture", "Capturing window"));
    let shot: WindowShot;
    try {
      shot = await analyzeWindow(hwnd);
    } catch (err) {
      if (jobRef.current?.token !== fresh.token || jobRef.current.stopped) return;
      endJob(false);
      void sayLocally(said ?? "Analyze window", errorText(err));
      return;
    }
    // Stop was pressed while capturing: drop the picture.
    if (jobRef.current?.token !== fresh.token || jobRef.current.stopped) return;
    let ask = question;
    let display = said;
    if (question === null && said === undefined) {
      // A plain "Analyze window": ask what to do with it.
      const action = await pickAction();
      if (jobRef.current?.token !== fresh.token || jobRef.current.stopped) return;
      if (!action) {
        endJob(false, true);
        return;
      }
      ask = imagePrompt(action);
      display = `${pickLabel(action)} window: ${shot.title || shot.process || "window"}`;
    }
    await askAboutShot(shot, ask, display);
  }

  /** Highlighted text (hotkey, palette or menu): pick Explain, Summarize, Translate or Rewrite (or apply the one the shortcut means), answer in the chat. */
  async function actOnText(text: string, chosen?: PickAction) {
    if (busyRef.current) {
      toast("Grok is still answering.");
      return;
    }
    if (!text.trim()) {
      setError("Highlight some text first, then try again.");
      return;
    }
    const action = chosen ?? (await pickAction());
    if (!action) return;
    await show("chat");
    await sendRef.current(`${textPrompt(action)}\n\n${text}`, null, undefined, { noResearch: true });
  }

  /** From the palette or the menu Sidekix itself is in front: use what is highlighted here, else the clipboard. */
  async function actOnSelection(chosen?: PickAction) {
    let text: string | null = null;
    try {
      text = await copySelection();
    } catch {
      text = null;
    }
    if (!text?.trim()) {
      try {
        text = await navigator.clipboard.readText();
      } catch {
        text = null;
      }
    }
    await actOnText(text ?? "", chosen);
  }

  /** A finished snip: pick what Grok does with it. Dismissing the menu just attaches the picture. */
  async function actOnSnip(dataUrl: string) {
    const item = addToTray("context", { kind: "snip", name: "Screen snip", size: dataUrlBytes(dataUrl), thumb: dataUrl });
    if (busyRef.current) {
      setAttachment(dataUrl);
      attachCtxRef.current = item.id;
      void show("chat");
      return;
    }
    const action = await pickAction();
    if (!action) {
      setAttachment(dataUrl);
      attachCtxRef.current = item.id;
      void show("chat");
      return;
    }
    await show("chat");
    await sendRef.current(`${pickLabel(action)} this snip`, dataUrl, { apiContent: imagePrompt(action), shotTitle: "Screen snip", ctxId: item.id }, { noResearch: true });
  }

  /** The analyze hotkey already captured the window: pick what to do with it. */
  async function actOnWindowShot(shot: WindowShot) {
    const action = await pickAction();
    if (!action) {
      endJob(false, true);
      return;
    }
    await askAboutShot(shot, imagePrompt(action), `${pickLabel(action)} window: ${shot.title || shot.process || "window"}`);
  }

  /** A circled area of the screen: the default question, or what the user typed in the composer. */
  async function askAboutArea(shot: WindowShot) {
    if (busyRef.current) return;
    const typed = draftRef.current.trim();
    toast("Looking at the area you circled");
    setRipple((value) => value + 1);
    const apiContent = typed ? `${AREA_PROMPT}\n\nMy question about it: ${typed}` : AREA_PROMPT;
    const item = addToTray("context", { kind: "snip", name: "Screen area", size: dataUrlBytes(shot.dataUrl), thumb: shot.dataUrl });
    await sendRef.current(typed || AREA_PROMPT, shot.dataUrl, { apiContent, shotTitle: "Screen area", ctxId: item.id });
  }

  /** A one-line answer from Sidekix itself, no Grok call. */
  async function sayLocally(said: string, reply: string, instant?: ChatInstantHit) {
    if (modeRef.current !== "chat") await show("chat");
    messagesRef.current = [
      ...messagesRef.current,
      { role: "user", content: said, pending: false },
      { role: "assistant", content: reply, pending: false, instant },
    ];
    setMessages(messagesRef.current);
    setDraft("");
  }

  // v0.8.20: one action registry (src/actions.json) drives hotkeys, quick buttons, the dropdown,
  // voice commands, the command palette and Settings > Actions & Shortcuts. These are the handlers.
  // They are rebuilt every render and reached through runnersRef, so they never see stale state.
  const runners: Record<string, ActionRunner> = {
    ask: () => {
      setSettingsOpen(false);
      void show("chat");
      window.setTimeout(() => document.getElementById("composer")?.focus(), 60);
    },
    talk: () => {
      void show("chat");
      if (recording.current) voiceCtl.current?.end(true);
      else voiceCtl.current?.begin();
    },
    "new-chat": () => {
      newTab();
      void show("chat");
    },
    "clear-history": () => clearTab(),
    "attach-file": async () => {
      try {
        const picked = await openFileDialog({ multiple: false, directory: false });
        if (typeof picked === "string") await attachPath(picked);
      } catch (err) {
        setError(errorText(err));
      }
    },
    "save-output": () => saveLastOutput(),
    "clear-context": () => clearContext(),
    "clear-outputs": () => {
      const id = activeTabRef.current;
      const current = trayOf(id);
      if (current.outputs.length === 0) {
        toast("The Output tray is empty.");
        return;
      }
      setTray(id, { ...current, outputs: [] });
      toast("Output tray cleared. The files stay in Sidekix's documents folder.");
    },
    snip: () => void requestSnip(),
    analyze: (arg, said) => void analyzeLast(arg ?? null, said),
    selection: () => void actOnSelection(),
    explain: () => void actOnSelection("explain"),
    summarize: () => void actOnSelection("summarize"),
    translate: () => void actOnSelection("translate"),
    rewrite: () => void actOnSelection("rewrite"),
    "media-play-pause": (arg, said) => mediaRun(arg === "pause" || arg === "play" ? arg : "toggle", said),
    "media-next": (_arg, said) => mediaRun("next", said),
    "media-previous": (_arg, said) => mediaRun("previous", said),
    "whats-playing": (_arg, said) => mediaRun("whats-playing", said ?? "What's playing?"),
    "pc-stats": (_arg, said) => sayStats(said),
    "open-app": async (arg, said) => {
      if (!arg) {
        // From a key, a button or the palette: ask which app in the message box.
        setSettingsOpen(false);
        await show("chat");
        setDraft("Open ");
        window.setTimeout(() => document.getElementById("composer")?.focus(), 60);
        return;
      }
      try {
        const reply = await invoke<string>("open_app_by_name", { name: arg });
        await sayLocally(said ?? `Open ${arg}`, reply);
      } catch (err) {
        // Not an app on this PC: a spoken "open youtube" goes on to Grok, which can open websites.
        if (said) return false;
        toast(errorText(err));
      }
    },
    toggle: () => void invoke("toggle_orb").catch(() => undefined),
    "toggle-panel": () => {
      if (modeRef.current === "chat") {
        void show("orb");
      } else {
        setSettingsOpen(false);
        void show("chat");
      }
    },
    "spawn-sidekick": () => {
      void invoke("buddy_spawn_next").catch((err: unknown) => toast(errorText(err)));
    },
    "dismiss-sidekick": () => {
      void invoke("buddy_dismiss_one").catch(() => undefined);
    },
    "switch-companion": () => {
      void getSettings()
        .then((settings) => {
          const ids = CHARACTERS.map((character) => character.id);
          const at = ids.indexOf(settings.skin || DEFAULT_CHARACTER);
          const next = ids[(at + 1) % ids.length] ?? DEFAULT_CHARACTER;
          return saveSettings({ ...settings, skin: next });
        })
        .then((saved) => {
          setSkin(saved.skin || DEFAULT_CHARACTER);
          toast(`Companion: ${characterById(saved.skin || DEFAULT_CHARACTER).name}`, { id: "companion-switch" });
        })
        .catch((err: unknown) => setError(errorText(err)));
    },
    mute: () => {
      const next = !muted;
      setMuted(next);
      void getSettings().then((settings) => saveSettings({ ...settings, muted: next }));
    },
    palette: () => {
      void show("chat").then(() => setPaletteOpen(true));
    },
    settings: () => openSettings("account"),
    "settings-account": () => openSettings("account"),
    "settings-voice": () => openSettings("voice"),
    "settings-companion": () => openSettings("companion"),
    "settings-about": () => openSettings("about"),
    "settings-shortcuts": () => openSettings("shortcuts"),
    "settings-advanced": () => openSettings("advanced"),
    quit: () => void quitApp(),
  };
  const runnersRef = useRef(runners);
  runnersRef.current = runners;

  function openSettings(section: SettingsSectionId) {
    setSettingsSection(section);
    void show("chat");
    setSettingsOpen(true);
  }

  const abilities: Ability[] = useMemo(
    () =>
      buildAbilities(
        Object.fromEntries(
          Object.keys(runners).map((id): [string, ActionRunner] => [id, (arg, said) => runnersRef.current[id]?.(arg, said)]),
        ),
        { mute: muted ? "Unmute Grok's voice" : "Mute Grok's voice" },
      ),
    // The runner keys never change; the handlers are reached through runnersRef.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [muted],
  );
  const quickActions: QuickAction[] = useMemo(
    () =>
      abilities
        .filter((ability) => ability.quick !== undefined && isShown(ability, { actionShow }))
        .map((ability) => ({ id: ability.id, label: ability.label, icon: ability.icon, closePanel: ability.closePanel })),
    [abilities, actionShow],
  );
  const abilitiesRef = useRef(abilities);
  abilitiesRef.current = abilities;
  const paletteOpenRef = useRef(paletteOpen);
  paletteOpenRef.current = paletteOpen;

  // Ctrl+K while the panel has focus opens (or closes) the palette.
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if ((event.ctrlKey || event.metaKey) && !event.shiftKey && !event.altKey && event.key.toLowerCase() === "k") {
        if (modeRef.current !== "chat") return;
        event.preventDefault();
        setPaletteOpen((open) => {
          if (!open) void getSettings().then(setShortcutSettings).catch(() => undefined);
          return !open;
        });
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, []);

  useEffect(() => {
    if (paletteOpen) void getSettings().then(setShortcutSettings).catch(() => undefined);
  }, [paletteOpen]);

  useEffect(() => {
    let active = true;
    let unlisten: (() => void) | null = null;
    void listen<ProviderModeStatus>("provider-mode-status", (event) => {
      if (!active) return;
      if (!requestBelongsHere(event.payload.requestId)) return;
      setProviderMode(event.payload.activeMode);
      setProviderFallbackReason(event.payload.reason);
      setProviderLabel(event.payload.providerLabel);
      setProviderFlavor(event.payload.provider);
    }).then((stop) => {
      if (active) unlisten = stop;
      else stop();
    });
    return () => {
      active = false;
      unlisten?.();
    };
  }, []);

    // Settings changed anywhere (main or a spawned sidekick): keep spoken replies in sync live.
  // Turning Voice responses off also cuts off a reply that is being read aloud right now.
  useEffect(() => {
    const unlisten = listen<Settings>("settings-changed", (event) => {
      const next = event.payload.muted === true;
      setMuted(next);
      setCatMuted(next);
      setCatSounds(event.payload.catSounds);
      setCatShowRig(event.payload.catShowRig);
      mutedRef.current = next;
      if (next) {
        stopSpeech();
        setSpeaking(false);
      }
    });
    return () => {
      void unlisten.then((stop) => stop()).catch(() => undefined);
    };
  }, []);

  const draftRef = useRef(draft);
  draftRef.current = draft;
  const shotRef = useRef({ askAboutShot, sayLocally, askAboutArea, analyzeLast, step, endJob, show, actOnText, actOnSnip, actOnWindowShot, attachPath, attachPaths });
  shotRef.current = { askAboutShot, sayLocally, askAboutArea, analyzeLast, step, endJob, show, actOnText, actOnSnip, actOnWindowShot, attachPath, attachPaths };

  useEffect(() => {
    void orbReady().catch((err: unknown) => setError(errorText(err)));
    // v0.8.9: the Rust layout function is the one source for the slot and panel positions.
    void orbLayout().then(applyPageLayout).catch(() => undefined);
    void getSettings()
      .then((settings) => {
        setMuted(settings.muted);
        setActionShow(settings.actionShow ?? {});
        setCompanionMotion(settings.companionMotion !== false);
        setShowEyes(settings.showEyes === true);
        setGlassBackground(settings.glassBackground !== false);
        setGlassShape(settings.glassShape === "egg" ? "egg" : "drops");
        setProviderMode(effectiveProviderMode(settings));
        setProviderFallbackReason(undefined);
        setSkin(settings.skin || DEFAULT_CHARACTER);
        setVisiFigure(settings.visiFigure); setGrokBotMod(settings.grokbotMod); setGrokBotColor(settings.grokbotColor);
        setCatMuted(settings.muted); setCatSounds(settings.catSounds); setCatShowRig(settings.catShowRig);
        applyCompanionScale(settings.companionScale);
        if (!IS_BUDDY_CHAT && !settings.wizardDone && !settings.apiKey && !settings.localEnabled && !(settings.subscriptionCliEnabled && settings.providerMode === "subscription_cli")) {
          setWizard(true);
          void show("chat");
        } else if (!IS_BUDDY_CHAT && shouldPlayLaunchFace()) {
          // The window fades in at about 0.8 s; start the scan once it is visible.
          window.setTimeout(() => setLaunchFace(true), 900);
        }
      })
      .catch(() => undefined);
    if (IS_BUDDY_CHAT) historyReady.current = true;
    if (!IS_BUDDY_CHAT) void loadTabs()
      .then((saved) => {
        const toUi = (turns: { role: string; content: string }[]): UiMessage[] =>
          turns.map((turn) => ({ role: turn.role as UiMessage["role"], content: turn.content }));
        const current = saved.tabs.find((tab) => tab.id === saved.active) ?? saved.tabs[0];
        tabStore.current.clear();
        for (const tab of saved.tabs) if (tab.id !== current.id) tabStore.current.set(tab.id, toUi(tab.messages));
        const restored = toUi(current.messages);
        traysRef.current = Object.fromEntries(
          saved.tabs.map((tab) => [tab.id, { context: (tab.context ?? []) as TrayItem[], outputs: (tab.outputs ?? []) as TrayItem[] }]),
        );
        setTrays(traysRef.current);
        messagesRef.current = restored;
        setMessages(restored);
        setTabs(saved.tabs.map((tab) => tab.id), current.id);
        historyReady.current = true;
      })
      .catch((err: unknown) => setError(errorText(err)));

    // Push-to-talk and the other hotkeys are emitted with emit_to(<one chat label>). A JS listen()
    // with no target listens to "Any" and so hears events sent to ANY window, which made every
    // spawned sidekick open its chat on push-to-talk. Listening with this window's own label as the
    // target receives only events addressed to this window (plus plain broadcasts).
    const here = { target: WINDOW_LABEL };
    const stops: UnlistenFn[] = [];
    let dead = false;
    const track = (ready: Promise<UnlistenFn>) => {
      void ready.then((stop) => {
        if (dead) stop();
        else stops.push(stop);
      });
    };
    track(listen<string>("presence", (event) => setAway(event.payload === "out")));
    // v0.9.1 snap to window.
    setLatchHooks({
      start: () => {
        if (!chainRef.current.length) return;
        // Pulled out of the window: the companion pops back out and the goo slurps back in.
        window.clearTimeout(meldTimer.current);
        setMeldLook(false);
        void latchHold(true).catch(() => undefined);
      },
      hover: () => void latchProbe(true).catch(() => undefined),
      drop: () => latchApi.current?.drop() ?? Promise.resolve(false),
    });
    track(listen<number>("latch-lost", (event) => latchApi.current?.lost(event.payload), here));
    track(listen<number>("latch-gone", (event) => latchApi.current?.gone(event.payload), here));
    // v0.9.3: a window dragged onto the melded window joins the stack; dragged out, it leaves.
    track(listen<{ hwnd: number; title: string; process: string }>("latch-stack-add", (event) => latchApi.current?.stackAdd(event.payload), here));
    track(listen<number>("latch-stack-remove", (event) => latchApi.current?.stackRemove(event.payload), here));
    track(listen<{ hwnd: number; title: string }>("latch-title", (event) => latchApi.current?.title(event.payload.hwnd, event.payload.title), here));
    track(listen<WebLinkStatus>("meld-web-link", (event) => {
      setWebLink(event.payload.linked ? event.payload : null);
      if (event.payload.linked) showOrbNote("Web-linked");
    }, here));
    void cdpWebLinkStatus().then((st) => setWebLink(st.linked ? st : null)).catch(() => undefined);
    if (IS_BUDDY_CHAT) {
      void buddyChainGet<ChainItem>()
        .then((saved) => {
          if (Array.isArray(saved) && saved.length > 0 && chainRef.current.length === 0) {
            chainRef.current = saved;
            setChainState(saved);
            setLatched(true);
            document.documentElement.classList.add("is-latched");
          }
        })
        .catch(() => undefined);
      track(listen<ChainItem[]>("buddy-chain", (event) => {
        if (Array.isArray(event.payload) && event.payload.length !== chainRef.current.length) {
          chainRef.current = event.payload;
          setChainState(event.payload);
          setLatched(event.payload.length > 0);
          document.documentElement.classList.toggle("is-latched", event.payload.length > 0);
        }
      }, here));
    }
    track(listen<PageLayout>("orb-layout", (event) => applyPageLayout(event.payload)));
    track(listen<MediaInfo | null>("media", (event) => setMedia((m) => ({ info: event.payload, stamp: m.stamp + 1 }))));
    void getMedia()
      .then((info) => setMedia((m) => ({ info, stamp: m.stamp + 1 })))
      .catch(() => undefined);
    track(listen<PcStatus>("pc-status", (event) => setStats(event.payload)));
    track(
      listen("orb-alert", () => {
        setAlertOn(true);
        window.setTimeout(() => setAlertOn(false), 4000);
      }),
    );
    track(listen("ptt-cancel", () => {
      pttRole.current = null;
      recording.current = false;
      setListening(false);
      void stopMic().catch(() => undefined);
    }, here));
    voiceCtl.current = { begin: () => beginVoice(), end: (send) => endVoice(send) };
    const beginVoice = () => {
      if (recording.current) return false;
      recording.current = true;
      setListening(true);
      void invoke("screen_glow").catch(() => undefined);
      void show("chat");
      void startMic().catch((err: unknown) => {
        recording.current = false;
        setListening(false);
        setError(errorText(err));
      });
      return true;
    };
    const endVoice = (send: boolean) => {
      if (!recording.current) return;
      recording.current = false;
      setListening(false);
      const stopped = stopMic();
      if (!send) {
        void stopped.catch(() => undefined);
        return;
      }
      void stopped
        .then((audio) => transcribe(audio.base64, audio.mime))
        .then(async (text) => {
          const wasRecorder = pttRole.current === "recorder";
          pttRole.current = null;
          // Arrows moved the selection to another sidekick: hand the transcript to that one and
          // fold this one back down if push-to-talk had opened it.
          const elsewhere = wasRecorder ? await invoke<string>("ptt_selected").catch(() => "") : "";
          if (elsewhere) {
            // Always delivered (even empty) so the selected sidekick drops its listening look.
            await invoke("ptt_deliver", { target: elsewhere, text }).catch((err: unknown) => setError(errorText(err)));
            if (pttFoldedBefore.current && modeRef.current === "chat" && !recording.current) void show("orb");
            pttFoldedBefore.current = false;
            return;
          }
          pttFoldedBefore.current = false;
          await sendRef.current(text, null, undefined, { onSubmitted: collapseAfterSend });
        })
        .catch((err: unknown) => setError(errorText(err)));
    };
    track(listen<boolean>("ptt", (event) => {
      if (event.payload) {
        pttFoldedBefore.current = modeRef.current !== "chat";
        if (beginVoice()) pttRole.current = "recorder";
      } else if (pttRole.current === "selected") {
        // The key came up while this chat only shows the listening look; the recorder gets the release.
        pttRole.current = null;
        setListening(false);
      } else endVoice(true);
    }, here));
    // Arrows while holding push-to-talk: this chat becomes the selected one.
    track(listen("ptt-select", () => {
      if (pttRole.current !== "recorder") {
        pttRole.current = "selected";
        pttFoldedBefore.current = modeRef.current !== "chat";
      }
      setListening(true);
      void show("chat");
    }, here));
    // Arrows moved the selection away: drop the listening look, and fold back if this hold opened it.
    track(listen("ptt-unselect", () => {
      if (pttRole.current === "selected") pttRole.current = null;
      setListening(false);
      if (pttFoldedBefore.current && modeRef.current === "chat") void show("orb");
    }, here));
    // A voice message recorded by another sidekick during push-to-talk, handed to this one.
    track(listen<string>("ptt-voice", (event) => {
      pttRole.current = null;
      setListening(false);
      if (!event.payload.trim()) {
        if (pttFoldedBefore.current && modeRef.current === "chat") void show("orb");
        pttFoldedBefore.current = false;
        return;
      }
      pttFoldedBefore.current = false;
      void sendRef.current(event.payload, null, undefined, { onSubmitted: collapseAfterSend });
    }, here));
    // Web-linked CDP Instant Action handoff: open this sidekick's chat and run its mission prompt.
    const runHandoffPrompt = (prompt: string) => {
      const clean = prompt.trim();
      if (!clean) return;
      void shotRef.current.show("chat").then(() =>
        sendRef.current(clean, null, undefined, { skipInstant: true })
      );
    };
    void buddyTakeHandoff().then((queued) => {
      if (queued) runHandoffPrompt(queued);
    }).catch(() => undefined);
    track(listen<string>("instant-handoff-prompt", (event) => {
      void buddyTakeHandoff().then((queued) => {
        runHandoffPrompt(queued ?? event.payload ?? "");
      }).catch(() => {
        runHandoffPrompt(event.payload ?? "");
      });
    }, here));
    // v0.8.6: global palette hotkey (Rust shows the window first) and extra bound abilities.
    track(
      listen("open-palette", () => {
        void shotRef.current.show("chat").then(() => setPaletteOpen(true));
      }, here),
    );
    track(
      listen<string>("ability", (event) => {
        // A shortcut for an action Rust doesn't run itself. Actions that need the chat bring it up first.
        const id = event.payload;
        const ability = abilitiesRef.current.find((item) => item.id === id);
        if (!ability) return;
        void (async () => {
          if (ability.panel) await shotRef.current.show("chat");
          await ability.run();
        })();
      }, here),
    );
    track(
      listen<{ dataUrl: string }>("snip-done", (event) => {
        void shotRef.current.actOnSnip(event.payload.dataUrl);
      }, here),
    );
    // The highlighted-text hotkey: Rust already copied the selection and put the clipboard back.
    track(
      listen<{ text: string; pick?: string | null }>("selection", (event) => {
        void shotRef.current.actOnText(event.payload.text, event.payload.pick ?? undefined);
      }, here),
    );
    track(listen<string>("snip-error", (event) => setError(event.payload), here));
    // The analyze hotkey: Rust already captured the window that was in front.
    track(
      listen<WindowShot>("window-shot", (event) => {
        if (busyRef.current) return;
        void shotRef.current.actOnWindowShot(event.payload);
      }, here),
    );
    track(
      listen<string>("window-shot-error", (event) => {
        shotRef.current.endJob(false);
        void shotRef.current.sayLocally("Analyze window", event.payload);
      }, here),
    );
    // Rust is outlining a window before it captures it (hotkey, chat, menu or help bubble).
    track(
      listen<{ title: string }>("capture-target", (event) => {
        if (busyRef.current) return;
        const name = event.payload.title?.trim() || "window";
        const current = jobRef.current;
        if (current && !current.finished && current.steps.some((s) => s.id === "capture")) {
          setJob(relabel(current, "capture", `Capturing ${name}`));
        } else {
          shotRef.current.step("capture", `Capturing ${name}`);
        }
      }, here),
    );
    // Circle to snip: the stroke ended and the area is being captured.
    track(
      listen("area-start", () => {
        if (busyRef.current) return;
        const fresh = newJob();
        setJob(pushStep(fresh, "capture", "Capturing area"));
        void shotRef.current.show("chat");
      }, here),
    );
    track(
      listen<WindowShot>("area-shot", (event) => {
        if (busyRef.current || jobRef.current?.stopped) return;
        void shotRef.current.askAboutArea(event.payload);
      }, here),
    );
    // the user said yes to "Want help with this?" after an error dialog.
    track(
      listen<{ hwnd: number; title: string }>("help-accepted", (event) => {
        void shotRef.current.show("chat");
        void shotRef.current.analyzeLast(ERROR_QUESTION, `Help with: ${event.payload.title}`, event.payload.hwnd);
      }),
    );
    // v0.8.23: Grok's file tools ask before reading or writing outside the allowed places.
    track(
      listen<{ key: number; id: number; ask: Omit<PermissionAsk, "key" | "requestId"> }>("tool-permission", (event) => {
        const { key, id, ask } = event.payload;
        if (!requestBelongsHere(id)) return;
        setPermAsks((list) => [...list.filter((other) => other.key !== key), { ...ask, key, requestId: id, askedAt: Date.now() }]);
      }),
    );
    track(
      listen<{ key: number }>("tool-permission-done", (event) => {
        setPermAsks((list) => list.filter((ask) => ask.key !== event.payload.key));
      }),
    );
    // Phase A6: multi-choice question cards from the agent/runtime.
    track(
      listen<{ key: number; id: number; prompt: QuestionPromptPayload }>("tool-question", (event) => {
        const { key, id, prompt } = event.payload;
        if (!requestBelongsHere(id)) return;
        setActiveQuestions((list) => [...list.filter((q) => q.key !== key), { key, requestId: id, prompt }]);
      }),
    );
    track(
      listen<{ key: number }>("tool-question-done", (event) => {
        setActiveQuestions((list) => list.filter((q) => q.key !== event.payload.key));
      }),
    );
    // Another local app is asking Grok through Sidekix's brain API.
    track(
      listen<{ requestId: number; id: string; label: string }>("brain-step", (event) => {
        if (busyRef.current) return;
        const { requestId, id, label } = event.payload;
        shotRef.current.step(id, label);
        const current = jobRef.current;
        if (current && !current.finished) setJob({ ...current, requestId });
      }),
    );
    track(
      listen<{ requestId: number; ok: boolean; stopped: boolean }>("brain-done", (event) => {
        const current = jobRef.current;
        if (current?.requestId !== event.payload.requestId) return;
        shotRef.current.endJob(event.payload.ok, event.payload.stopped);
      }),
    );
    // Drops from Explorer. Tauri's own event comes from the drop targets wry registered; v0.8.22's
    // "orb-file-drop" comes from the ones Sidekix adds to the WebView2 windows that had none (dropfix.rs).
    // A drop reaches exactly one target, so nothing is handled twice.
    const onDropEvent = (source: string, kind: string, paths: string[]) => {
      if (kind === "enter" || kind === "over") {
        if (kind === "enter") dropLog(`${source}: drag over the window (${paths.length} file(s))`);
        setDropActive(true);
      } else if (kind === "leave") {
        setDropActive(false);
      } else if (kind === "drop") {
        setDropActive(false);
        dropLog(`${source}: dropped ${paths.length} file(s): ${paths.map((p) => p.split(/[\\/]/).pop()).join(", ")}`);
        if (paths.length > 0) void shotRef.current.attachPaths(paths);
      }
    };
    track(
      getCurrentWebview().onDragDropEvent((event) => {
        onDropEvent("tauri", event.payload.type, "paths" in event.payload ? event.payload.paths : []);
      }),
    );
    track(
      listen<{ type: string; paths: string[] }>("orb-file-drop", (event) => {
        onDropEvent("orb", event.payload.type, event.payload.paths ?? []);
      }),
    );
    track(
      listen<{ kind?: string }>("island-focus-chat", (event) => {
        setUnreadReplies(0);
        setSettingsOpen(false);
        setManualExpanded(true);
        if (event.payload?.kind !== "keep") {
          void show("chat");
        }
      }),
    );
    return () => {
      dead = true;
      stops.forEach((stop) => stop());
    };
    // The listeners are registered once. sendText is reached through sendRef.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // No picture waiting in the message box: nothing is staged.
  useEffect(() => {
    if (!attachment) attachCtxRef.current = null;
  }, [attachment]);

  useEffect(() => {
    if (!historyReady.current || busy) return;
    const tabs = tabIdsRef.current.map((id) => ({
      id,
      messages: tabMessages(id)
        .filter((message) => !message.pending && message.content.trim())
        .map((message) => ({ role: message.role, content: message.content })),
      context: persistable(trayOf(id).context),
      outputs: persistable(trayOf(id).outputs),
    }));
    if (!IS_BUDDY_CHAT) void saveTabs({ tabs, active: activeTabRef.current });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [messages, busy, tabIds, activeTab, tabTick, trays]);

  useEffect(() => {
    if (mode === "chat") return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        void show("orb");
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [mode]);

  // Sync live attention & working state to the native macOS Dynamic Island.
  useEffect(() => {
    if (IS_BUDDY_CHAT) return;
    const latestApproval = permAsks[0] ? `${permAsks[0].action}: ${permAsks[0].path}` : "";
    const latestQuestion = activeQuestions[0]?.prompt?.questions?.[0]?.prompt ?? "";
    const latestReply = [...messages].reverse().find((m) => m.role === "assistant" && !m.pending && m.content.trim())?.content ?? "";
    const preview =
      permAsks.length > 0
        ? latestApproval
        : activeQuestions.length > 0
          ? latestQuestion
          : error
            ? error
            : unreadReplies > 0
              ? latestReply
              : "";
    void islandUpdateAttention({
      approvals: permAsks.length,
      questions: activeQuestions.length,
      unread: unreadReplies,
      failed: Boolean(error),
      working: busy,
      preview: preview.slice(0, 140),
    }).catch(() => undefined);
  }, [permAsks, activeQuestions, unreadReplies, error, busy, messages]);

  // Push live companion activity (main + every Desktop Crew buddy) to the Dynamic Island
  // so voice listening, speaking, approvals, questions, and instant Enter sends wake it immediately.
  const prevIslandPhaseRef = useRef<string>("idle");
  useEffect(() => {
    const id = BUDDY_ID ?? "main";
    const activeSkin = (IS_BUDDY_CHAT ? buddyInfo?.skin : undefined) || skin || "inok-coral";
    const charName = characterById(activeSkin).name;
    const displayName =
      !IS_BUDDY_CHAT && (activeSkin === "inok-coral" || activeSkin === "grok-bot")
        ? "Grok"
        : charName;

    let phase: "listening" | "speaking" | "waiting_approval" | "question" | "thinking" | "idle" = "idle";
    let statusText = "";
    if (permAsks.length > 0) {
      phase = "waiting_approval";
      statusText = `Needs your OK: ${permAsks[0].action}`;
    } else if (activeQuestions.length > 0) {
      phase = "question";
      statusText = activeQuestions[0]?.prompt?.questions?.[0]?.prompt || "Has a question";
    } else if (listening) {
      phase = "listening";
      statusText = "Listening…";
    } else if (speaking) {
      phase = "speaking";
      statusText = "Speaking…";
    } else if (busy) {
      phase = "thinking";
      statusText = "Thinking…";
    }

    const prev = prevIslandPhaseRef.current;
    prevIslandPhaseRef.current = phase;

    if (phase !== "idle") {
      void islandBuddyEvent({
        id,
        name: displayName,
        skin: activeSkin,
        phase,
        statusText: statusText.slice(0, 72),
      }).catch(() => undefined);
    } else if (prev === "listening" || prev === "speaking" || prev === "waiting_approval" || prev === "question") {
      void islandBuddyEvent({
        id,
        name: displayName,
        skin: activeSkin,
        phase: "idle",
      }).catch(() => undefined);
    }
  }, [buddyInfo?.skin, skin, listening, speaking, busy, permAsks, activeQuestions]);

  // Reasons the popover may not close on its own while something would be lost:
  // a reply in flight, a recording, an open Settings tab or wizard, or a draft.
  const keepOpen = useRef(false);
  keepOpen.current = busy || listening || speaking || wizard || draft.trim().length > 0;

  function onMenuAction(id: string) {
    if (id === "buddy-dismiss") {
      void invoke("buddy_dismiss", { id: null }).catch(() => undefined);
      return;
    }
    if (id === "latch-add") {
      void show("orb");
      void addNextWindow();
      return;
    }
    if (id === "latch-detach") {
      void show("orb");
      void unstick();
      return;
    }
    void runAction(id);
  }

  // A menu or chat that closes under the pointer never sends pointerleave: drop the outline.
  useEffect(() => {
    preview(false);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [mode, wantOpen]);

  // v0.8.16: the header's talk hint follows the real push-to-talk binding. Refreshed whenever the
  // chat opens or Settings closes (that is where it can change).
  useEffect(() => {
    if (!wantOpen || settingsOpen) return;
    void getSettings()
      .then((settings) => setTalkHint(talkHintFor(settings)))
      .catch(() => undefined);
  }, [wantOpen, settingsOpen]);

  const mood: Mood = listening
    ? "listening"
    : speaking
      ? "talking"
      : errorFlash
        ? "error"
        : busy || (!!job && !job.finished)
          ? "thinking"
          : "idle";

  // Desktop crew: tell the extra companions what Sidekix is doing, and answer a newly
  // spawned one that asks ("crew-hello").
  const moodRef = useRef<Mood>("idle");
  useEffect(() => {
    moodRef.current = mood;
    if (!IS_BUDDY_CHAT) void emit("crew-mood", mood).catch(() => undefined);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [mood]);
  useEffect(() => {
    const unlisten = listen("crew-hello", () => {
      if (!IS_BUDDY_CHAT) void emit("crew-mood", moodRef.current).catch(() => undefined);
    });
    return () => {
      void unlisten.then((stop) => stop()).catch(() => undefined);
    };
  }, []);

  // Compact pill: keep the panel size in step with what the chat shows while it is open.
  const pillLarge = needsLargeWindow(pillInput());
  const pillVisible = pillHasVisibleMessages();
  const pillCompact = mode === "chat" && !pillLarge;
  useEffect(() => {
    if (mode !== "chat") {
      // Closed: back to a fresh pill next time (the override itself is replaced on the next open).
      if (manualExpandedRef.current) setManualExpanded(false);
      lastPillH.current = COMPACT_EMPTY_H;
      return;
    }
    // Folding closed: never resize while the popover folds away.
    if (!wantOpen) return;
    if (pillLarge) {
      void applyPill(null).catch(() => undefined);
      return;
    }
    if (!pillVisible) {
      lastPillH.current = COMPACT_EMPTY_H;
      void applyPill({ w: COMPACT_W, h: COMPACT_EMPTY_H }).catch(() => undefined);
      return;
    }
    const frame = window.requestAnimationFrame(() => {
      const panel = document.querySelector<HTMLElement>(".orb-panel");
      const thread = panel?.querySelector<HTMLElement>(".thread");
      const bar = panel?.querySelector<HTMLElement>(".composer-bar");
      if (!panel || !thread || !bar) return;
      // Extra context (task permission pill, zoomed picture, ...) wants the full panel.
      const extras = Array.from(panel.querySelectorAll<HTMLElement>(".task-perms-pill, .shot-zoom"));
      if (extras.some((el) => el.offsetHeight > 0)) {
        void applyPill(null).catch(() => undefined);
        return;
      }
      const cs = getComputedStyle(panel.querySelector<HTMLElement>(".orb-panel-content") ?? panel);
      const pad = (parseFloat(cs.paddingTop) || 0) + (parseFloat(cs.paddingBottom) || 0);
      let content = 0;
      for (const child of Array.from(thread.children) as HTMLElement[]) {
        const m = getComputedStyle(child);
        content += child.offsetHeight + (parseFloat(m.marginTop) || 0) + (parseFloat(m.marginBottom) || 0);
      }
      const threadPad = (parseFloat(getComputedStyle(thread).paddingTop) || 0) + (parseFloat(getComputedStyle(thread).paddingBottom) || 0);
      const row = Math.max(bar.offsetHeight, 32);
      const need = Math.ceil(pad + content + threadPad + 6 + row);
      if (need > COMPACT_MAX_H) {
        void applyPill(null).catch(() => undefined);
        return;
      }
      const target = Math.max(COMPACT_EMPTY_H, need);
      lastPillH.current = target;
      const prev = appliedPill.current;
      if (prev && Math.abs(prev.h - target) < 4) return;
      void applyPill({ w: COMPACT_W, h: target }).catch(() => undefined);
    });
    return () => window.cancelAnimationFrame(frame);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [mode, wantOpen, pillLarge, pillVisible, messages, manualExpanded, settingsOpen, paletteOpen, attachment, docs, chain, trays, media, permAsks, job, error, tabIds, wizard, pillTick]);

  // Compact pill: streamed text, images and layout changes re-measure the short reply.
  useEffect(() => {
    if (mode !== "chat" || !wantOpen) return;
    const thread = document.querySelector<HTMLElement>(".orb-panel .thread");
    if (!thread || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(() => setPillTick((n) => (n + 1) % 1000000));
    ro.observe(thread);
    for (const child of Array.from(thread.children)) ro.observe(child);
    return () => ro.disconnect();
  }, [mode, wantOpen, messages, pillLarge]);

  // Companion-to-chat morph: the one companion rises to peek over the chat panel and rides back down on close.
  usePeekMorph(mode === "chat", mode === "chat" && wantOpen, characterById(skin));

  // Full parity: a spawned companion's own skin, name and provider override.
  useEffect(() => {
    if (!IS_BUDDY_CHAT) return;
    const refresh = () =>
      buddyChatInfo()
        .then((next) => {
          setBuddyInfo(next);
          setBuddyOverride(next.providerOverride ?? "");
          setSkin(next.skin || DEFAULT_CHARACTER);
          if (!buddyAnswered.current) {
            const want = expectedProvider(next, next.providerOverride ?? "");
            setProviderMode(want.mode);
            setProviderLabel(want.label);
            setProviderFlavor(want.flavor);
            setProviderFallbackReason(undefined);
          }
        })
        .catch(() => undefined);
    void refresh();
    const stops = [
      listen("buddy-skin", () => void refresh()),
      listen("buddy-open-chat", () => {
        void shotRef.current.show("chat");
        window.setTimeout(() => document.getElementById("composer")?.focus(), 400);
      }, { target: WINDOW_LABEL }),
      listen("crew-settings", () => void refresh()),
      listen<Record<string, string>>("companion-providers-changed", () => void refresh()),
      listen<ProviderModeStatus>("provider-mode-status", (event) => {
        if (requestBelongsHere(event.payload.requestId)) buddyAnswered.current = true;
      }),
    ];
    window.setTimeout(() => document.getElementById("composer")?.focus(), 150);
    return () => stops.forEach((s) => void s.then((stop) => stop()).catch(() => undefined));
  }, []);

  // v0.8.18: the panel's border follows what Sidekix is doing.
  const borderState: "idle" | "listening" | "thinking" | "speaking" = listening
    ? "listening"
    : speaking || streaming
      ? "speaking"
      : mood === "thinking"
        ? "thinking"
        : "idle";

  return (
    <div
      className={`app${mode === "chat" ? " is-open" : ""}${mode === "chat" && chatUp ? " is-up" : ""}${mode === "menu" ? " is-menu" : ""}${away ? " is-away" : ""}${characterById(skin).type !== "builtin" ? " is-companion" : ""}`}>
      <p className="sr-only" aria-live="polite">
        {notice}
      </p>
      <OrbStage
        mood={mood}
        ripple={ripple}
        paused={away}
        stats={stats}
        alert={alertOn}
        showTip={mode === "orb"}
        chatOpen={mode === "chat"}
        showEyes={showEyes}
        character={characterById(skin)}
        onOpen={() => {
          if (mode === "orb") void invoke("screen_glow").catch(() => undefined);
          if (mode === "menu") void show("orb");
          else if (mode !== "chat") void show("chat");
        }}
        onMenu={() => void show(mode === "menu" ? "orb" : "menu")}
      />
      {launchFace && mode === "orb" && characterById(skin).type === "builtin" && <LaunchFace onDone={() => setLaunchFace(false)} />}
      {chain.length > 0 && (
        <div className="meld-head" aria-hidden="true">
          <div className="meld-blob" />
          <svg className="meld-eyes" viewBox="0 0 40 16" width="34" height="14">
            <path d="M3 13 Q9 2 15 13" />
            <path d="M25 13 Q31 2 37 13" />
          </svg>
        </div>
      )}
      {orbNote && (
        <div
          key={orbNote.key}
          className={`orb-note${orbNote.side ? ` is-${orbNote.side}` : ""}`}
          role="status"
          aria-live="polite"
        >
          {orbNote.text}
        </div>
      )}
      {mode === "menu" && (
        <RadialMenu
          onAction={onMenuAction}
          onPreview={preview}
          extra={
            chain.length || IS_BUDDY_CHAT
              ? [
                  ...(chain.length ? [{ id: "latch-add", label: "+ Add window" }, { id: "latch-detach", label: "Unstick" }] : []),
                  ...(IS_BUDDY_CHAT ? [{ id: "buddy-dismiss", label: "Dismiss" }] : []),
                ]
              : undefined
          }
        />
      )}
      {mode === "chat" && (
        <ChatPopover
          talkHint={talkHint}
          calm={messages.length > 0 || settingsOpen}
          borderState={borderState}
          open={wantOpen}
          up={chatUp}
          hidden={away}
          compact={pillCompact}
          compactEmpty={!pillVisible}
          manualExpanded={manualExpanded}
          onToggleExpand={() => setManualExpanded((v) => !v)}
          attention={summarizeAttention(permAsks.length, activeQuestions.length, unreadReplies)}
          onAttentionClick={() => {
            setUnreadReplies(0);
            if (pillCompact) setManualExpanded(true);
            if (settingsOpen) setSettingsOpen(false);
          }}
          glassBackground={glassBackground}
          glassShape={glassShape}
          dropActive={dropActive}
          providerMode={providerMode}
          providerFallbackReason={providerFallbackReason}
          providerLabel={providerLabel}
          providerFlavor={providerFlavor}
          title={IS_BUDDY_CHAT ? characterById(buddyInfo?.skin || skin).name : undefined}
          headerExtra={
            IS_BUDDY_CHAT ? (
              <select
                className="crew-provider-select buddy-chat-provider"
                aria-label="Provider for this companion"
                title="Which provider answers this companion"
                value={buddyOverride}
                onChange={(event) => {
                  const value = event.target.value;
                  setBuddyOverride(value);
                  buddyAnswered.current = false;
                  if (BUDDY_ID) void invoke("buddy_set_provider_override", { id: BUDDY_ID, provider: value || null }).catch(() => undefined);
                }}
              >
                {PROVIDER_CHOICES.map((option) => (
                  <option key={option.value} value={option.value}>
                    {option.label}
                  </option>
                ))}
              </select>
            ) : undefined
          }
          tabs={tabIds.map((id) => ({ id, title: tabTitle(id) }))}
          activeTab={activeTab}
          settingsOpen={settingsOpen}
          onSelectTab={switchTab}
          onCloseTab={closeTab}
          onNewTab={newTab}
          onToggleSettings={() => setSettingsOpen((open) => !open)}
          onOpenChange={(next, change) => {
            if (next) {
              popoverOpen.current = true;
              setWantOpen(true);
              return;
            }
            if (change.reason === "escape-key" && paletteOpenRef.current) {
              change.cancel();
              setPaletteOpen(false);
              return;
            }
            if (change.reason === "escape-key" && settingsOpen) {
              change.cancel();
              setSettingsOpen(false);
              return;
            }
            // Pressing or focusing the companion while the chat is open must not close it:
            // the companion is the drag handle for the whole window (chat + companion move together).
            if (!next && (change.reason === "outside-press" || change.reason === "focus-out")) {
              const ev = change.event as (Event & { relatedTarget?: EventTarget | null }) | undefined;
              // focus-out comes from a document focusin: its target is the element that gained focus
              // (the companion). relatedTarget is the one that lost it (inside the chat), so only fall back to it.
              const node =
                change.reason === "focus-out"
                  ? ev?.type === "focusin"
                    ? ev.target
                    : (ev?.relatedTarget ?? ev?.target)
                  : ev?.target;
              if (node instanceof Element && node.closest(".orb-hit, .orb-slot, [data-slot='toast-region'], [data-glass-toast], [data-slot='toast']")) {
                change.cancel();
                return;
              }
            }
            const passive = change.reason === "focus-out" || change.reason === "window-blur";
            if (passive && keepOpen.current) {
              change.cancel();
              return;
            }
            void show("orb");
          }}
          onSettled={() => undefined}
          wizard={
            wizard ? (
              <Wizard
                onDone={(settings) => {
                  setWizard(false);
                  setMuted(settings.muted);
                }}
              />
            ) : null
          }
          onWizardDismiss={() => setWizard(false)}
        >
          {settingsOpen ? (
            <SettingsForm
              initialSection={settingsSection}
              abilities={abilities}
              onSaved={(settings) => {
                setMuted(settings.muted);
                setActionShow(settings.actionShow ?? {});
                setCompanionMotion(settings.companionMotion !== false);
                setShowEyes(settings.showEyes === true);
                setGlassBackground(settings.glassBackground !== false);
                setGlassShape(settings.glassShape === "egg" ? "egg" : "drops");
                setSkin(settings.skin || DEFAULT_CHARACTER);
                setVisiFigure(settings.visiFigure); setGrokBotMod(settings.grokbotMod); setGrokBotColor(settings.grokbotColor);
                setCatMuted(settings.muted); setCatSounds(settings.catSounds); setCatShowRig(settings.catShowRig);
                applyCompanionScale(settings.companionScale);
              }}
              onCleared={resetTabs}
            />
          ) : (
            <>
            {media.info && <MediaCard media={media.info} stamp={media.stamp} />}
            <DocChips docs={docs} onRemove={(id) => writeDocs(docsRef.current.filter((doc) => doc.id !== id))} />
            {chain.length > 0 && (
              <LatchStrip
                chain={chain}
                webLink={webLink}
                onRemove={(hwnd) => void removeFromChain(hwnd)}
                onAdd={() => void addNextWindow()}
                onRefresh={refreshChain}
                onDetach={() => void unstick()}
                onRebind={() => {
                  void cdpRebind()
                    .then((st) => {
                      setWebLink(st.linked ? st : null);
                      toast(st.linked ? "Web-linked to Chrome via CDP" : "No Sidekix Chrome DevTools port found — click Sidekix Chrome to launch one.");
                    })
                    .catch((err) => toast(errorText(err)));
                }}
                onLaunchChrome={() => {
                  void cdpLaunchChrome(undefined, true)
                    .then((info) => toast(info.message))
                    .catch((err) => toast(errorText(err)));
                }}
              />
            )}
            <ChatPanel
              messages={messages}
              draft={draft}
              busy={busy}
              error={error}
              attachment={attachment}
              muted={muted}
              status={statusLine}
              job={job}
              streaming={streaming}
              listening={listening}
              speaking={speaking}
              onMic={() => {
                if (recording.current) voiceCtl.current?.end(true);
                else voiceCtl.current?.begin();
              }}
              onStop={stopJob}
              onPreview={preview}
              onDraft={setDraft}
              onSend={() => void sendText(draft, attachment, undefined, { onSubmitted: collapseAfterSend })}
              onClearAttachment={() => setAttachment(null)}
              quick={quickActions}
              tray={trays[activeTab] ?? EMPTY_TRAY}
              trayKey={activeTab}
              trayActions={trayActions}
              permissions={permAsks}
              onPermission={answerAsk}
              onPermissionAll={answerAllAsks}
              questions={activeQuestions}
              onAnswerQuestion={(key: number, answers: QuestionAnswerItem[]) => {
                setActiveQuestions((list) => list.filter((q) => q.key !== key));
                void answerQuestion(key, { skipped: false, answers });
              }}
              onSkipQuestion={(key: number) => {
                setActiveQuestions((list) => list.filter((q) => q.key !== key));
                void answerQuestion(key, { skipped: true, answers: [] });
              }}
              onSendInlineQuestionAnswer={(text: string) => {
                void sendText(text, null);
              }}
              onSavePreview={(filename, content) => {
                const ext = filename.split(".").pop()?.toLowerCase() ?? "";
                const kind = ext === "md" ? "markdown" : "code";
                void saveOutput(kind, filename, content);
              }}
              onSaveCode={(lang, code) => void saveCode(lang, code)}
              onSaveReply={(content) => void saveReply(content)}
              hideEmpty={pillCompact}
              onQuick={(id) => {
                onMenuAction(id);
              }}
              onToggleMute={() => {
                const next = !muted;
                setMuted(next);
                void getSettings().then((settings) => saveSettings({ ...settings, muted: next }));
              }}
            />
            </>
          )}
          <CommandPalette
            open={paletteOpen}
            abilities={abilities}
            settings={shortcutSettings}
            onClose={() => {
              setPaletteOpen(false);
              window.setTimeout(() => document.getElementById("composer")?.focus(), 30);
            }}
          />
        </ChatPopover>
      )}
    </div>
  );
}
