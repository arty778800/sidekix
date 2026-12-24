// Desktop crew: a spawned companion's own chat window ("buddychat-N", paired with "buddy-N").
// Opened by a clean click on the companion. Keeps its own conversation in this webview, and
// its header has the provider picker that saves this companion's provider override.

import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { askGrok, cancelRequest, errorText, type ActiveProviderMode, type ChatInstantHit } from "./api";
import { buddyChainGet } from "./buddyScope";
import { buildChainContext, type ChainItem } from "./latch";
import { characterById, DEFAULT_CHARACTER } from "./characters/registry";
import { SpectrumBorder } from "@/components/orb/SpectrumBorder";

interface BuddyChatInfo {
  buddyId: string;
  skin: string;
  providerOverride: string | null;
  globalMode: string;
  globalCliProvider: string;
  subscriptionEnabled: boolean;
}

interface Turn {
  role: "user" | "assistant";
  content: string;
  pending?: boolean;
  error?: boolean;
  instant?: ChatInstantHit;
}

const PROVIDERS: { value: string; label: string }[] = [
  { value: "", label: "Global default" },
  { value: "api_key", label: "API Key" },
  { value: "grok", label: "Grok CLI" },
  { value: "claude", label: "Claude Code" },
  { value: "codex", label: "Codex" },
  { value: "gemini", label: "Gemini" },
  { value: "custom", label: "Custom ACP" },
  { value: "local", label: "Local" },
];

const FLAVOR_LABELS: Record<string, string> = {
  grok: "SuperGrok CLI",
  claude: "Claude Code",
  codex: "Codex",
  gemini: "Gemini",
  custom: "Custom ACP",
};

/** What this companion will use before it has answered anything. */
function expectedPill(info: BuddyChatInfo | null, override: string): { mode: ActiveProviderMode; label: string; flavor?: string } {
  if (!info) return { mode: "api_key", label: "API" };
  let mode = info.globalMode;
  let flavor = info.globalCliProvider || "grok";
  if (override === "api_key" || override === "local") mode = override;
  else if (override) {
    mode = info.subscriptionEnabled ? "subscription_cli" : "api_key";
    flavor = override;
  }
  if (mode === "local") return { mode: "local", label: "Local" };
  if (mode === "subscription_cli") return { mode: "subscription_cli", label: FLAVOR_LABELS[flavor] ?? "SuperGrok CLI", flavor };
  return { mode: "api_key", label: "API" };
}

function pillTone(mode: ActiveProviderMode, flavor?: string): string {
  if (mode === "api_key_fallback") return "fallback";
  if (mode === "local") return "local";
  if (mode === "subscription_cli") {
    return flavor && flavor !== "grok" && FLAVOR_LABELS[flavor] ? "cli is-" + flavor : "cli";
  }
  return "api";
}

export function BuddyChat() {
  const [info, setInfo] = useState<BuddyChatInfo | null>(null);
  const [override, setOverride] = useState("");
  const [turns, setTurns] = useState<Turn[]>([]);
  const [draft, setDraft] = useState("");
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState("");
  const [pill, setPill] = useState<{ mode: ActiveProviderMode; label: string; flavor?: string; reason?: string } | null>(null);
  const chainRef = useRef<ChainItem[]>([]);
  const requestRef = useRef(0);
  const counter = useRef(0);
  const threadRef = useRef<HTMLOListElement>(null);
  const inputRef = useRef<HTMLTextAreaElement>(null);

  const refresh = () =>
    invoke<BuddyChatInfo>("buddy_chat_info")
      .then((next) => {
        setInfo(next);
        setOverride(next.providerOverride ?? "");
      })
      .catch(() => undefined);

  useEffect(() => {
    void refresh();
    void buddyChainGet<ChainItem>().then((items) => { if (Array.isArray(items)) chainRef.current = items; }).catch(() => undefined);
    const stops = [
      listen<ChainItem[]>("buddy-chain", (event) => { if (Array.isArray(event.payload)) chainRef.current = event.payload; }),
      listen("buddy-chat-shown", () => {
        void refresh();
        window.setTimeout(() => inputRef.current?.focus(), 50);
      }),
      listen<Record<string, string>>("companion-providers-changed", (event) => {
        void invoke<BuddyChatInfo>("buddy_chat_info")
          .then((next) => {
            setInfo(next);
            setOverride(event.payload[next.buddyId] ?? "");
            setPill(null);
          })
          .catch(() => undefined);
      }),
      listen("crew-settings", () => void refresh()),
    ];
    window.setTimeout(() => inputRef.current?.focus(), 120);
    return () => stops.forEach((s) => void s.then((stop) => stop()).catch(() => undefined));
  }, []);

  useEffect(() => {
    const el = threadRef.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, [turns, status]);

  const buddyNumber = Number((info?.buddyId ?? getCurrentWindow().label).replace(/\D+/g, "")) || 1;
  const name = characterById(info?.skin || DEFAULT_CHARACTER).name;

  const pickProvider = (value: string) => {
    if (!info) return;
    setOverride(value);
    setPill(null);
    void invoke("buddy_set_provider_override", { id: info.buddyId, provider: value || null }).catch(() => undefined);
  };

  const send = async () => {
    const text = draft.trim();
    if (!text || busy || !info) return;
    setDraft("");
    counter.current += 1;
    // Request ids are namespaced per companion so streams never mix with the main chat or other buddies.
    const requestId = 1_000_000 + buddyNumber * 100_000 + counter.current;
    requestRef.current = requestId;
    const history = [...turns.filter((t) => !t.error), { role: "user" as const, content: text }];
    setTurns([...history, { role: "assistant", content: "", pending: true }]);
    setBusy(true);
    setStatus("");
    setPill(null);
    const stopPill = await listen<{ requestId: number; activeMode: ActiveProviderMode; reason?: string; providerLabel?: string; provider?: string }>(
      "provider-mode-status",
      (event) => {
        if (event.payload.requestId !== requestId) return;
        setPill({
          mode: event.payload.activeMode,
          label: event.payload.providerLabel ?? "",
          flavor: event.payload.provider,
          reason: event.payload.reason,
        });
      },
    );
    try {
      const chainCtx = chainRef.current.length ? buildChainContext(chainRef.current) : null;
      const outgoing = history.map((t, idx) =>
        idx === history.length - 1 && t.role === "user" && chainCtx
          ? { role: t.role, content: `${chainCtx.text}

My question: ${t.content}`, imageDataUrl: chainCtx.image || undefined }
          : { role: t.role, content: t.content },
      );
      await askGrok(
        requestId,
        outgoing,
        false,
        (piece) => {
          setTurns((current) => {
            const copy = [...current];
            const last = copy[copy.length - 1];
            if (last?.role === "assistant") copy[copy.length - 1] = { ...last, content: last.content + piece, pending: true };
            return copy;
          });
        },
        (line) => setStatus(line),
        undefined,
        {
          companionId: info.buddyId,
          onInstant: (hit) => {
            setTurns((current) => {
              const copy = [...current];
              const last = copy[copy.length - 1];
              if (last?.role === "assistant") copy[copy.length - 1] = { ...last, instant: hit };
              return copy;
            });
          },
        },
      );
      setTurns((current) => {
        const copy = [...current];
        const last = copy[copy.length - 1];
        if (last?.role === "assistant") copy[copy.length - 1] = { ...last, pending: false, content: last.content || "(No reply)" };
        return copy;
      });
    } catch (err) {
      const message = errorText(err);
      setTurns((current) => {
        const copy = [...current];
        const last = copy[copy.length - 1];
        if (last?.role === "assistant") {
          copy[copy.length - 1] = last.content ? { ...last, pending: false } : { role: "assistant", content: message, error: true };
        }
        return copy;
      });
    } finally {
      stopPill();
      setBusy(false);
      setStatus("");
      requestRef.current = 0;
    }
  };

  const shown = pill && pill.label ? pill : expectedPill(info, override);

  return (
    <div className="buddy-chat-window">
      <div className="orb-panel buddy-chat-panel" data-laid="1">
        <SpectrumBorder active state={busy ? "thinking" : "idle"} />
        <div className="chat-head buddy-chat-head" data-tauri-drag-region>
          <div className="chat-head-text">
            <div className="chat-title-row">
              <span className="chat-title buddy-chat-title">{name}</span>
              <span className={"provider-pill is-" + pillTone(shown.mode, shown.flavor)} title={pill?.reason ? "Fell back to xAI API key: " + pill.reason : undefined}>
                {shown.label || "API"}
              </span>
              <select
                className="crew-provider-select buddy-chat-provider"
                aria-label={"Provider for " + name}
                title="Which provider answers this companion"
                value={override}
                onChange={(event) => pickProvider(event.target.value)}
              >
                {PROVIDERS.map((option) => (
                  <option key={option.value} value={option.value}>
                    {option.label}
                  </option>
                ))}
              </select>
            </div>
          </div>
          <div className="chat-head-btns">
            <button
              type="button"
              className="chat-hdr-btn"
              aria-label="Clear this companion's chat"
              title="Clear chat"
              disabled={busy || turns.length === 0}
              onClick={() => setTurns([])}
            >
              ⌫
            </button>
            <button
              type="button"
              className="chat-hdr-btn"
              aria-label="Close chat"
              title="Close (keeps this conversation)"
              onClick={() => void invoke("buddy_chat_hide").catch(() => undefined)}
            >
              ×
            </button>
          </div>
        </div>
        <div className="panel-body buddy-chat-body">
          <ol className="thread" ref={threadRef} aria-label="Conversation">
            {turns.length === 0 && (
              <li className="empty">
                <p>Ask {name} anything. Pick its provider in the header.</p>
              </li>
            )}
            {turns.map((turn, index) =>
              turn.role === "assistant" && turn.pending && !turn.content ? null : (
                <li key={index} className={"turn " + turn.role}>
                  <span className="who">{turn.role === "user" ? "You" : name}</span>
                  <p className={"bubble" + (turn.error ? " error" : "")}>{turn.content}</p>
                  {turn.role === "assistant" && turn.instant && (
                    <div className="instant-chat-chip" title="Ran locally with zero LLM tokens">
                      ⚡ Instant{(turn.instant.stepCount ?? 1) > 1 ? " (" + turn.instant.stepCount + " steps)" : ""}{turn.instant.title ? " · " + turn.instant.title : ""} · {turn.instant.elapsedMs} ms · Saved ~{(turn.instant.estMsSaved / 1000).toFixed(1)}s
                    </div>
                  )}
                </li>
              ),
            )}
            {busy && !turns[turns.length - 1]?.content && (
              <li className="turn assistant">
                <span className="who">{name}</span>
                <p className="bubble">{status || "Thinking…"}</p>
              </li>
            )}
          </ol>
          <div className="buddy-chat-composer">
            <textarea
              ref={inputRef}
              rows={2}
              placeholder={"Message " + name + "…"}
              value={draft}
              onChange={(event) => setDraft(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "Enter" && !event.shiftKey) {
                  event.preventDefault();
                  void send();
                }
              }}
            />
            {busy ? (
              <button type="button" onClick={() => requestRef.current && void cancelRequest(requestRef.current).catch(() => undefined)}>
                Stop
              </button>
            ) : (
              <button type="button" disabled={!draft.trim()} onClick={() => void send()}>
                Send
              </button>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
