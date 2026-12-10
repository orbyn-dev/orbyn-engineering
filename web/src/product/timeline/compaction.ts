import type { JsonValue } from "../../api/types";
import type { ThreadItem } from "./types";

const COMPACT_COMMAND = /^\/compact(?:\s|$)/i;
const COMPACTION_SETTLED_CODES = new Set([
  "context.compacted",
  "context.compaction_failed",
  "context.compaction_stopped",
]);

/** True when a user prompt is a bare `/compact` command with no attachments. */
export function isBareCompactPrompt(text: string, attachmentsCount = 0): boolean {
  return attachmentsCount === 0 && text.trim().toLowerCase() === "/compact";
}

/** True when a prompt starts a compaction run (`/compact` or `/compact <instructions>`). */
export function isCompactCommand(text: string): boolean {
  return COMPACT_COMMAND.test(text.trim());
}

function record(value: JsonValue | null | undefined): Record<string, JsonValue | undefined> | null {
  return value && typeof value === "object" && !Array.isArray(value) ? value : null;
}

function finiteCount(value: JsonValue | undefined): number | null {
  return typeof value === "number" && Number.isFinite(value) && value >= 0 ? value : null;
}

/** True when an item is a running `context-compaction` activity placeholder. */
export function isRunningCompactionActivity(item: ThreadItem): boolean {
  return (
    item.kind === "activity" &&
    item.activityType === "context-compaction" &&
    record(item.content)?.status === "running"
  );
}

/** True when a notice settles an in-flight compaction (completed, failed, or stopped). */
export function isSettledCompactionNotice(item: ThreadItem): boolean {
  return item.kind === "notice" && item.code !== null && COMPACTION_SETTLED_CODES.has(item.code);
}

/** True when a notice code belongs to a compaction outcome divider. */
export function isCompactionNoticeCode(code: string | null): boolean {
  return code !== null && COMPACTION_SETTLED_CODES.has(code);
}

/** Builds the key and `ActivityItem` content for a `CUSTOM "context.compacting"` event. */
export function compactingActivity(
  value: JsonValue,
  runId: string | null,
): { key: string; content: JsonValue } {
  const body = record(value);
  const trigger = body?.trigger === "manual" || body?.trigger === "auto" ? body.trigger : null;
  const compactionId =
    typeof body?.compactionId === "string" && body.compactionId !== "" ? body.compactionId : null;
  const content: Record<string, JsonValue> = { status: "running" };
  if (trigger) content.trigger = trigger;
  if (compactionId) content.compactionId = compactionId;
  return {
    key: `compacting:${runId ?? ""}:${compactionId ?? "active"}`,
    content,
  };
}

/** Clean user-facing divider text for a completed compaction event or activity. */
export function compactedNoticeText(value: JsonValue): string {
  const body = record(value);
  const before =
    finiteCount(body?.beforeTokens) ??
    finiteCount(body?.before_tokens) ??
    finiteCount(body?.beforeTokenCount);
  const after =
    finiteCount(body?.afterTokens) ??
    finiteCount(body?.after_tokens) ??
    finiteCount(body?.afterTokenCount);
  if (before !== null && after !== null) {
    return `Conversation compacted · ${Math.round(before).toLocaleString("en-US")} → ${Math.round(after).toLocaleString("en-US")} tokens`;
  }
  return "Conversation compacted";
}

/** Projects a settled compaction custom event (`context.compacted` or `context.compaction_failed`) into notice fields. */
export function compactionSettledNotice(
  name: "context.compacted" | "context.compaction_failed",
  value: JsonValue,
): { tone: "neutral" | "error"; text: string; code: string } {
  if (name === "context.compacted") {
    return { tone: "neutral", text: compactedNoticeText(value), code: "context.compacted" };
  }
  const body = record(value);
  if (body?.cancelled === true) {
    return { tone: "neutral", text: "Compaction stopped", code: "context.compaction_stopped" };
  }
  const message = typeof body?.message === "string" ? body.message.trim() : "";
  return {
    tone: "error",
    text: message ? `Context compaction failed · ${message}` : "Context compaction failed",
    code: "context.compaction_failed",
  };
}

/** Resets stale pre-compaction usage or updates it with post-compaction token counts. */
export function compactedUsage(value: JsonValue, previous: JsonValue | null): JsonValue | null {
  const body = record(value);
  const after =
    finiteCount(body?.afterTokens) ??
    finiteCount(body?.after_tokens) ??
    finiteCount(body?.afterTokenCount) ??
    finiteCount(body?.total_tokens);
  if (after === null) return null;
  const prev = record(previous);
  const contextWindow = finiteCount(body?.context_window) ?? finiteCount(prev?.context_window);
  return contextWindow !== null
    ? { total_tokens: after, context_window: contextWindow }
    : { total_tokens: after };
}

/** True while a compaction run or `context-compaction` activity is currently running. */
export function isCompactingThread(
  activeRun: { id: string } | null | undefined,
  items: readonly ThreadItem[] | undefined,
  prompts: readonly { runId: string; text: string }[] | undefined,
): boolean {
  if (items?.some(isRunningCompactionActivity)) return true;
  if (!activeRun) return false;

  const lastUserIndex = items
    ? items.findLastIndex((item) => item.kind === "message" && item.role === "user")
    : -1;
  const lastUser = lastUserIndex >= 0 ? items![lastUserIndex] : undefined;
  const lastLocal = prompts?.at(-1);

  const matchesActiveRun = (runId: string | null | undefined) => runId == null || runId === activeRun.id;

  let candidate: { text: string; runId: string | null; index: number } | null = null;
  if (lastUser?.kind === "message" && lastUser.runId === activeRun.id) {
    candidate = { text: lastUser.text, runId: lastUser.runId, index: lastUserIndex };
  } else if (lastLocal && lastLocal.runId === activeRun.id) {
    candidate = { text: lastLocal.text, runId: lastLocal.runId, index: -1 };
  } else if (lastUser?.kind === "message" && matchesActiveRun(lastUser.runId)) {
    candidate = { text: lastUser.text, runId: lastUser.runId, index: lastUserIndex };
  } else if (lastLocal && matchesActiveRun(lastLocal.runId)) {
    candidate = { text: lastLocal.text, runId: lastLocal.runId, index: -1 };
  }

  if (!candidate || !isCompactCommand(candidate.text)) return false;

  if (items) {
    if (candidate.index >= 0) {
      if (items.slice(candidate.index + 1).some(isSettledCompactionNotice)) return false;
    } else if (candidate.runId) {
      const settled = items.some(
        (item) => isSettledCompactionNotice(item) && item.runId === candidate.runId,
      );
      if (settled) return false;
    }
  }

  return true;
}
