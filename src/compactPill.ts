// Compact pill: decide whether the chat popup shows as a small single-bar pill or as the full
// saved panel. Pure logic, shared by App and easy to reason about.

export const COMPACT_W = 640;
/** One single horizontal bar: composer + its icons + expand, +, gear, close. */
export const COMPACT_EMPTY_H = 66;
/** A short reply may grow the pill up to here; taller content opens the full panel. */
export const COMPACT_MAX_H = 240;
/** Phase A6: an interactive question card may grow the compact pill up to here. */
export const COMPACT_QUESTION_MAX_H = 340;

export interface CompactMessage {
  role: string;
  content: string;
  pending?: boolean;
  imageDataUrl?: string;
  sources?: unknown[];
  previews?: unknown[];
}

/** Phase A3: unified attention badge counts across approvals, questions, and unread replies. */
export interface AttentionSummary {
  pendingApprovals: number;
  waitingQuestions: number;
  unreadReplies: number;
  total: number;
}

export function summarizeAttention(
  pendingApprovals: number,
  waitingQuestions: number,
  unreadReplies: number,
): AttentionSummary {
  const a = Math.max(0, pendingApprovals);
  const q = Math.max(0, waitingQuestions);
  const u = Math.max(0, unreadReplies);
  return { pendingApprovals: a, waitingQuestions: q, unreadReplies: u, total: a + q + u };
}

export interface CompactInput {
  manualExpanded: boolean;
  settingsOpen: boolean;
  paletteOpen: boolean;
  wizardOpen: boolean;
  chainLength: number;
  hasAttachment: boolean;
  docChips: number;
  trayItems: number;
  mediaCard: boolean;
  permissionAsks: number;
  activeQuestions?: number;
  taskChecklist: boolean;
  error: boolean;
  tabCount: number;
  messages: CompactMessage[];
}

/** A turn that is still waiting for its first words is not shown yet. */
export function isVisibleMessage(m: CompactMessage): boolean {
  return !(m.role === "assistant" && m.pending && !m.content && !(m.previews && m.previews.length > 0));
}

/** Rich content that wants the full panel: pictures, code, tables, previews, sources, long text. */
export function messageIsRich(m: CompactMessage): boolean {
  if (m.imageDataUrl) return true;
  if (m.sources && m.sources.length > 0) return true;
  if (m.previews && m.previews.length > 0) return true;
  const text = m.content ?? "";
  if (text.includes("```")) return true;
  if (/^\s*\|.*\|\s*$/m.test(text)) return true;
  if ((text.match(/\n/g) ?? []).length > 4) return true;
  if (text.length > 260) return true;
  return false;
}

/** Everything that forces the full saved panel, apart from the measured height. */
export function needsLargeWindow(i: CompactInput): boolean {
  if (i.manualExpanded || i.settingsOpen || i.paletteOpen || i.wizardOpen) return true;
  if (i.chainLength > 0 || i.hasAttachment || i.docChips > 0 || i.trayItems > 0) return true;
  if (i.mediaCard || i.permissionAsks > 0 || i.taskChecklist || i.error) return true;
  if (i.tabCount > 1) return true;
  const visible = i.messages.filter(isVisibleMessage);
  if (visible.length > 2) return true;
  if (visible.some(messageIsRich)) return true;
  return false;
}
