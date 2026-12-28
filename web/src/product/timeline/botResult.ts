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

// Core currently sends a string, with no separate worker failure code.
// Only return fixed copy. Neither text nor a model summary grants an action.
export function workerFailure(error: string | null): { cause: string; detail?: string } {
  if (error === "Read-only access blocked this action." || (error?.startsWith("Read-only Crew bot cannot invoke tool '") && error.endsWith("'."))) {
    return { cause: "Read-only access blocked this action.", detail: "The worker requested a tool outside its allowed set." };
  }
  if (error === "This connection needs sign-in." || error?.startsWith("This engine is not signed in.")) return { cause: "This connection needs sign-in." };
  if (error === "The worker lost its connection." || error?.startsWith("Could not reach the model provider")) return { cause: "The worker lost its connection." };
  if (error === "We couldn’t confirm whether the task stopped. Check the task’s state before trying again." ||
      error === "The change hasn’t been confirmed.") return { cause: "The change hasn’t been confirmed." };
  if (error === "Couldn’t refresh the worker’s status.") return { cause: error };
  const spent = "The crew has spent its turn budget. Review it in Settings › Crew & Bots › Advanced.";
  if (error === "The crew has spent its turn budget, so no new task can start." || error === spent) {
    return { cause: spent };
  }
  return { cause: "The worker couldn’t finish this task." };
}

// The review gate may append a provider error to its unverified notice.
function failedReviewWarning(note: string | null): string | null {
  switch (note) {
    case null:
    case "No independent reviewer available. Work remains unverified.":
    case "IndependentReviewGate: unverified. The checkout verification timed out.":
    case "Unverified. A parallel builder failed. Review the surviving work separately and resolve the failed task.":
      return note;
    default:
      return "No verified review decision was recorded.";
  }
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
  const rawStatus = str("status");
  const status = normalizeStatus(rawStatus);
  const warning = str("reviewWarning");
  const unverified = status === "Failed" && str("role") === "reviewer" &&
    body.reviewRequired !== true && str("summary")?.trimStart().startsWith("{");
  const normalizedRaw = (rawStatus ?? "").trim().toLowerCase();
  const needsPerson =
    body.needsPerson === true
    || body.needs_person === true
    || normalizedRaw === "needs_person"
    || normalizedRaw === "needs-person";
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
    status,
    // The same record also feeds Activity and work-log search. Keep raw provider
    // text out of every projection of a failed result.
    summary: status === "Failed" ? null : str("summary"),
    error: status === "Failed" ? workerFailure(str("error")).cause : str("error"),
    fallbackMessageId: str("messageId"),
    reviewRequired: body.reviewRequired === true,
    reviewerBotId: status === "Failed" ? null : str("reviewerBotId"),
    reviewWarning: status === "Failed" ? failedReviewWarning(warning) ??
      (unverified ? "No verified review decision was recorded." : null) : warning,
    // Legacy status normalization defaults to Done. Never infer review success from it.
    reviewDecision: normalizedRaw === "done" ? str("reviewDecision") : null,
    ...(str("callerRunId") ? { callerRunId: str("callerRunId") } : {}),
    ...(needsPerson ? { needsPerson: true } : {}),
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
const CREW_CHIEF_NUDGE_RE = /^\s*<crew-chief-nudge\b[^>]*>/i;

/** True when `text` is an internal Quiet Chief empty-turn nudge (`<crew-chief-nudge>`). */
export function isCrewChiefNudgePrompt(text: string): boolean {
  return CREW_CHIEF_NUDGE_RE.test(text);
}

/** True when `text` is an internal Chief-of-Staff auto-wake or empty-turn nudge rather than a human turn. */
export function isCrewWakePrompt(text: string): boolean {
  return CREW_WAKE_PROMPT_RE.test(text) || CREW_CHIEF_NUDGE_RE.test(text);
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
