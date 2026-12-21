// Full parity for spawned Desktop Crew companions: a "buddychat-N" window renders the exact
// same App / ChatPopover UI as the main Sidekix window, scoped to that companion.
//
// Each buddy chat webview is its own JS realm, so all of App's state (tabs, trays, docs,
// settings view, voice, attachments) is naturally separate per companion. This module only
// tells App which companion it is, namespaces request ids, and keeps the buddy's melded
// window chain (owned by the buddy stage window) available to its chat.

import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";

function label(): string {
  try {
    return getCurrentWindow().label;
  } catch {
    return "main";
  }
}

const LABEL = label();

/** This window's Tauri label ("main" or "buddy-N"). */
export const WINDOW_LABEL = LABEL;

/** This page is a spawned companion's own window ("buddy-N"): a full Sidekix companion + chat. */
export const IS_BUDDY_CHAT = LABEL.startsWith("buddy-");

/** The buddy window ("buddy-N") this page is, or null in the main window. */
export const BUDDY_ID: string | null = IS_BUDDY_CHAT ? LABEL : null;

const BUDDY_NUM = IS_BUDDY_CHAT ? Number(LABEL.replace(/\D+/g, "")) || 1 : 0;

/**
 * Request ids: main uses 1, 2, 3...; buddy N uses 1_000_000 + N * 100_000 + counter, so
 * streams, tool steps and permission asks never mix between companions. Rust maps an id
 * back to its chat window the same way (buddies::chat_for_request).
 */
export const REQUEST_BASE = IS_BUDDY_CHAT ? 1_000_000 + BUDDY_NUM * 100_000 : 0;

export function requestBelongsHere(requestId: number): boolean {
  if (!IS_BUDDY_CHAT) return requestId < 1_000_000;
  return requestId > REQUEST_BASE && requestId < REQUEST_BASE + 100_000;
}

export interface BuddyChatInfo {
  buddyId: string;
  skin: string;
  providerOverride: string | null;
  globalMode: string;
  globalCliProvider: string;
  subscriptionEnabled: boolean;
}

export const buddyChatInfo = () => invoke<BuddyChatInfo>("buddy_chat_info");
export const buddyChatHide = () => invoke<void>("buddy_chat_hide");
export const buddyChainGet = <T,>() => invoke<T[]>("buddy_chain_get");
export const buddyChainSet = (chain: unknown[]) => invoke<void>("buddy_chain_set", { chain });

export const PROVIDER_CHOICES: { value: string; label: string }[] = [
  { value: "", label: "Global default" },
  { value: "api_key", label: "API Key" },
  { value: "grok", label: "Grok CLI" },
  { value: "claude", label: "Claude Code" },
  { value: "codex", label: "Codex" },
  { value: "gemini", label: "Gemini" },
  { value: "custom", label: "Custom ACP" },
  { value: "local", label: "Local" },
];

export const FLAVOR_LABELS: Record<string, string> = {
  grok: "SuperGrok CLI",
  claude: "Claude Code",
  codex: "Codex",
  gemini: "Gemini",
  custom: "Custom ACP",
};

/** What a companion answers with before it has answered anything, from its override and the global mode. */
export function expectedProvider(
  info: BuddyChatInfo | null,
  override: string,
): { mode: ActiveMode; label: string; flavor?: string } {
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

type ActiveMode = "api_key" | "subscription_cli" | "api_key_fallback" | "local";
