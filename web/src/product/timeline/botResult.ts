import type { JsonValue } from "../../api/types";
import type { BotResultItem, BotResultStatus, CounterexampleComparisonItem, CounterexampleFindingItem } from "./types";

function record(value: JsonValue | undefined): { [key in string]?: JsonValue } | null {
  if (value === undefined) return null;
  return typeof value === "object" && value !== null && !Array.isArray(value) ? value : null;
}

function normalizeStatus(raw: string | null): BotResultStatus {
  const lower = (raw ?? "").trim().toLowerCase();
  if (lower === "failed" || lower === "error") return "Failed";
  if (lower === "stopped" || lower === "cancelled" || lower === "canceled") return "Stopped";
  return "Done";
}

/** Defensively parses a `crew.bot_result` custom event payload into a `BotResultItem`. */
export function readBotResult(
  value: JsonValue | undefined,
  base: { seq: number; ts: string; runId: string | null },
): BotResultItem | null {
  const body = record(value);
  if (!body) return null;
  const str = (key: string): string | null => {
    const v = body[key];
    return typeof v === "string" && v.trim().length > 0 ? v : null;
  };
  const botId = str("botId");
  const taskId = str("taskId");
  if (!botId || !taskId) return null;
  return {
    ...base,
    key: `bot_result:${taskId}:${base.seq}`,
    kind: "bot_result",
    botId,
    botName: str("botName") ?? botId,
    role: str("role") ?? "custom",
    taskId,
    workerThreadId: str("workerThreadId"),
    worktree: str("worktree"),
    status: normalizeStatus(str("status")),
    summary: str("summary"),
    error: str("error"),
    fallbackMessageId: str("messageId"),
    reviewRequired: body.reviewRequired === true,
    reviewerBotId: str("reviewerBotId"),
    reviewWarning: str("reviewWarning"),
    // Legacy status normalization defaults to Done. Never infer review success from it.
    reviewDecision: str("status")?.trim().toLowerCase() === "done" ? str("reviewDecision") : null,
  };
}

/** Only the core can confirm a review. An agent's summary is always just data. */
export function botReviewNotice(item: BotResultItem): { title: string | null; detail: string } | null {
  if (item.reviewWarning) return { title: "Unverified", detail: item.reviewWarning };
  if (item.reviewRequired) {
    return {
      title: "Review required",
      detail: item.reviewerBotId
        ? `Independent review by @${item.reviewerBotId} before closing.`
        : "Independent review is required before closing.",
    };
  }
  if (item.role === "reviewer") {
    if (item.status === "Done" && item.reviewDecision) return { title: null, detail: item.reviewDecision };
    if (item.reviewDecision || item.summary?.trimStart().startsWith("{")) {
      return { title: "Unverified", detail: "No verified review decision was recorded." };
    }
  }
  return null;
}

/** True when a legacy synthetic `crew-bot-*` assistant chunk matches an already projected bot task. */
export function matchesLegacyBotResultMessage(
  messageId: string,
  delta: string,
  taskIds: ReadonlySet<string>,
): boolean {
  if (!messageId.startsWith("crew-bot-") || taskIds.size === 0) return false;
  for (const taskId of taskIds) {
    if (delta.includes(`\`${taskId}\``)) return true;
  }
  return false;
}

const CREW_WAKE_PROMPT_RE = /^\s*<crew-bot-results\b[^>]*\btrust="data"[^>]*>/i;

/** True when `text` is an internal Chief-of-Staff auto-wake note rather than a human turn. */
export function isCrewWakePrompt(text: string): boolean {
  return CREW_WAKE_PROMPT_RE.test(text);
}


const CONFIDENCE = new Set(["repeatable", "unstable", "inconclusive"]);

/**
 * Defensively parses a persisted `crew.counterexample_finding` custom event into a timeline item.
 * Only ids and redacted synthetic text are read; malformed payloads are ignored so the plain
 * fallback message stands instead.
 */
export function readCounterexampleFinding(
  value: JsonValue | undefined,
  base: { seq: number; ts: string; runId: string | null },
): CounterexampleFindingItem | null {
  const body = record(value);
  if (!body) return null;
  const str = (key: string): string | null => {
    const v = body[key];
    return typeof v === "string" && v.trim().length > 0 ? v : null;
  };
  const num = (key: string): number | null => {
    const v = body[key];
    return typeof v === "number" && Number.isFinite(v) ? v : null;
  };
  const findingId = str("findingId");
  const projectId = str("projectId");
  const runId = str("runId");
  const title = str("title");
  if (!findingId || !projectId || !runId || !title) return null;
  const confidence = str("confidence");
  return {
    ...base,
    key: `counterexample:${findingId}:${base.seq}`,
    kind: "counterexample_finding",
    findingId,
    digest: str("digest") ?? "",
    projectId,
    scenarioId: str("scenarioId"),
    scenarioVersion: num("scenarioVersion"),
    counterexampleRunId: runId,
    title,
    summary: str("summary") ?? "",
    violation: str("violation"),
    confidence: confidence && CONFIDENCE.has(confidence) ? (confidence as CounterexampleFindingItem["confidence"]) : null,
    reducedSteps: num("reducedSteps"),
    ownerBotId: str("ownerBotId"),
    verifierBotId: str("verifierBotId"),
    fallbackMessageId: str("messageId"),
  };
}

/**
 * Defensively parses a persisted `crew.counterexample_comparison` custom event into a timeline
 * item. Only ids and redacted synthetic text are read; malformed payloads are ignored so the
 * plain fallback message stands instead.
 */
export function readCounterexampleComparison(
  value: JsonValue | undefined,
  base: { seq: number; ts: string; runId: string | null },
): CounterexampleComparisonItem | null {
  const body = record(value);
  if (!body) return null;
  const str = (key: string): string | null => {
    const v = body[key];
    return typeof v === "string" && v.trim().length > 0 ? v : null;
  };
  const num = (key: string): number | null => {
    const v = body[key];
    return typeof v === "number" && Number.isFinite(v) ? v : null;
  };
  const comparisonId = str("comparisonId");
  const projectId = str("projectId");
  if (!comparisonId || !projectId) return null;
  return {
    ...base,
    key: `counterexample-comparison:${comparisonId}:${base.seq}`,
    kind: "counterexample_comparison",
    comparisonId,
    digest: str("digest") ?? "",
    projectId,
    scenarioId: str("scenarioId"),
    scenarioVersion: num("scenarioVersion"),
    findingId: str("findingId"),
    state: str("state"),
    title: str("title"),
    question: str("question"),
    fallbackMessageId: str("messageId"),
  };
}
