// Voice and typed commands, matched on the PC before anything goes to Grok.
//
// A phrase is matched against the action list (the `phrases` in src/actions.json), then the
// media phrases ("pause", "next song") and the window phrases ("what's on my screen"). The hit is an
// action id, run through the same registry as a hotkey or a quick button.

import { ACTIONS } from "./abilities";
import { mediaIntent, type MediaIntent } from "./mediaIntent";
import { windowIntent } from "./windowIntent";

export interface ActionHit {
  id: string;
  /** What the phrase captured (the app to open), or the user's own question about the window. */
  arg?: string;
}

/** "the highlighted text", "what i selected", ... */
const TARGET =
  "(?:(?:the |my |this )?(?:highlighted|selected|selection)(?: text| part| bit| words)?|what i (?:highlighted|selected))";

function plainSpeech(text: string): string {
  return text
    .toLowerCase()
    .replace(/['’]/g, "")
    .replace(/[^a-z0-9\s]+/g, " ")
    .replace(/\s+/g, " ")
    .trim()
    .replace(/^(?:hey |ok |okay )?(?:orb |grok )?/, "")
    .replace(/^(?:please |can you |could you )/, "")
    .replace(/ please$/, "")
    .trim();
}

interface Phrase {
  id: string;
  pattern: RegExp;
}

const PHRASES: Phrase[] = ACTIONS.flatMap((action) =>
  (action.phrases ?? []).map((phrase) => ({ id: action.id, pattern: new RegExp(phrase.replace("{target}", TARGET)) })),
);

const MEDIA_ACTION: Record<MediaIntent, ActionHit> = {
  pause: { id: "media-play-pause", arg: "pause" },
  play: { id: "media-play-pause", arg: "play" },
  next: { id: "media-next" },
  previous: { id: "media-previous" },
  "whats-playing": { id: "whats-playing" },
};

/** "Open ___": only a short name, and never one of Sidekix's own words. */
function looksLikeAnApp(name: string): boolean {
  const words = name.split(" ").filter(Boolean);
  if (words.length === 0 || words.length > 4) return false;
  // "open YT Music and play Drake" / "open Tesla and compare…": compound requests go on to the
  // backend fast-path or Grok instead of opening an app named "yt music and play drake".
  if (/(?:^|\s)(?:and|then|plus|also)\s/.test(name) || /\s(?:and|then)$/.test(name)) return false;
  return !/^(?:the |a )?(?:chat|panel|chat panel|orb|menu|palette|settings|new chat|new tab|file|files)$/.test(name);
}

export function matchAction(text: string): ActionHit | null {
  const plain = plainSpeech(text);
  if (!plain || plain.length > 140) return null;
  for (const phrase of PHRASES) {
    const found = phrase.pattern.exec(plain);
    if (!found) continue;
    const arg = found[1]?.trim();
    if (phrase.id === "open-app" && !(arg && looksLikeAnApp(arg))) continue;
    return arg ? { id: phrase.id, arg } : { id: phrase.id };
  }
  const media = mediaIntent(text);
  if (media) return MEDIA_ACTION[media];
  const look = windowIntent(text);
  if (look) return look.question ? { id: "analyze", arg: look.question } : { id: "analyze" };
  return null;
}
