import type { SessionQuestion } from "../../../../generated/SessionQuestion";
import type { SessionQuestionPrompt } from "../../../../generated/SessionQuestionPrompt";
import { safeText } from "../explain/evidenceFormat";
import { shortClock } from "../session/sessionFormat";

export type QuestionStateKey = "pending" | "answered" | "dismissed" | "expired" | "unknown";
export type QuestionTone = "wait" | "good" | "muted" | "info" | "bad";

export interface QuestionPromptRow {
  key: string;
  header: string;
  question: string;
  options: string[];
  multiSelect: boolean;
  allowOther: boolean;
  /** The answer input is masked; no answer value or choice is ever surfaced for it. */
  secret: boolean;
}

export interface QuestionRow {
  key: string;
  id: string;
  state: QuestionStateKey;
  stateLabel: string;
  tone: QuestionTone;
  askedAt: string | null;
  askedClock: string;
  decidedAt: string | null;
  decidedClock: string | null;
  workerThreadId: string | null;
  taskId: string | null;
  /** True when the question was asked on the selected thread (no worker thread link). */
  ownThread: boolean;
  prompts: QuestionPromptRow[];
  /** Only advertised non-secret option labels recorded as chosen; never free text or secret values. */
  answerLabels: string[];
  answerText: string;
  answerNote: string | null;
  hasSecret: boolean;
}

export interface QuestionOutline {
  /** False when the session view did not report question rows (older payload or not loaded yet). */
  known: boolean;
  rows: QuestionRow[];
  pending: number;
  answered: number;
  /** Dismissed plus expired rows. */
  closed: number;
}

const EMPTY: QuestionOutline = { known: false, rows: [], pending: 0, answered: 0, closed: 0 };

function stateOf(raw: string): { state: QuestionStateKey; label: string; tone: QuestionTone } {
  switch (raw) {
    case "pending":
      return { state: "pending", label: "Pending", tone: "wait" };
    case "answered":
      return { state: "answered", label: "Answered", tone: "good" };
    case "dismissed":
      return { state: "dismissed", label: "Dismissed", tone: "muted" };
    case "expired":
      return { state: "expired", label: "Expired", tone: "muted" };
    default:
      return { state: "unknown", label: "State not reported", tone: "muted" };
  }
}

function promptRowOf(prompt: SessionQuestionPrompt, index: number): QuestionPromptRow {
  const options = (prompt.options ?? [])
    .map((option) => safeText(option, 120))
    .filter((option): option is string => option !== null);
  return {
    key: "prompt:" + index,
    header: safeText(prompt.header ?? null, 160) ?? "",
    question: safeText(prompt.question ?? null, 400) ?? "Question text unavailable.",
    options,
    multiSelect: prompt.multi_select === true,
    allowOther: prompt.allow_other === true,
    secret: prompt.secret === true,
  };
}

function answerCopy(
  state: QuestionStateKey,
  labels: readonly string[],
  hasSecret: boolean,
  allSecret: boolean,
): { answerText: string; answerNote: string | null } {
  const choices = labels.length > 0
    ? (hasSecret ? "Recorded choice (non-secret prompts only): " : "Recorded choice: ") + labels.join(", ") + "."
    : null;
  const note = labels.length > 0
    ? hasSecret
      ? "Only advertised option labels are recorded; typed free text and secret answers are never shown."
      : "Only advertised option labels are recorded; typed free text is never shown."
    : null;
  switch (state) {
    case "pending":
      return { answerText: "Awaiting answer.", answerNote: hasSecret ? "Any secret prompt's answer will never be shown." : null };
    case "answered":
      if (choices) return { answerText: choices, answerNote: note };
      if (allSecret) return { answerText: "Answered · secret prompt; the answer value is masked and never shown.", answerNote: null };
      if (hasSecret) return { answerText: "Answered · secret answer not shown; no advertised option label was recorded for the other prompts.", answerNote: null };
      return { answerText: "Answered · no advertised option label recorded; typed free text is never shown.", answerNote: null };
    case "dismissed":
      if (choices) return { answerText: "Dismissed · " + choices.charAt(0).toLowerCase() + choices.slice(1), answerNote: note };
      if (hasSecret) return { answerText: "Dismissed · no answer is shown for secret prompts.", answerNote: null };
      return { answerText: "Dismissed without a recorded answer.", answerNote: null };
    case "expired":
      if (choices) return { answerText: "Expired · " + choices.charAt(0).toLowerCase() + choices.slice(1), answerNote: note };
      if (hasSecret) return { answerText: "Expired · no answer is shown for secret prompts.", answerNote: null };
      return { answerText: "Expired without a recorded answer.", answerNote: null };
    default:
      return { answerText: "State not reported; no claim is made about an answer.", answerNote: null };
  }
}

/**
 * Builds the question/answer outline from W5's service-attested question rows (oldest first, as
 * reported). Only recorded question requests appear; advertised option labels for non-secret
 * prompts are the only choices shown. Typed free text, secret answers and fabricated answers are
 * never produced, and a missing row is never treated as no question.
 */
export function questionOutlineOf(questions: readonly SessionQuestion[] | null | undefined): QuestionOutline {
  if (!Array.isArray(questions)) return EMPTY;
  const source: readonly SessionQuestion[] = questions;
  const rows: QuestionRow[] = [];
  source.forEach((question, index) => {
    const id = safeText(question.id ?? null, 160);
    const prompts = (question.prompts ?? []).map(promptRowOf);
    if (!id || prompts.length === 0) return;
    const state = stateOf(typeof question.state === "string" ? question.state : "");
    const askedAt = safeText(question.asked_at ?? null, 80);
    const decidedAt = safeText(question.decided_at ?? null, 80);
    const workerThreadId = safeText(question.worker_thread_id ?? null, 120);
    const taskId = safeText(question.task_id ?? null, 120);
    const hasSecret = prompts.some((prompt) => prompt.secret);
    const labels: string[] = [];
    for (const label of question.answer_option_labels ?? []) {
      const clean = safeText(label, 120);
      if (clean && !labels.includes(clean)) labels.push(clean);
    }
    const allSecret = prompts.every((prompt) => prompt.secret);
    const answer = answerCopy(state.state, labels, hasSecret, allSecret);
    rows.push({
      key: "q:" + id + ":" + index,
      id,
      state: state.state,
      stateLabel: state.label,
      tone: state.tone,
      askedAt,
      askedClock: shortClock(askedAt) ?? "Unknown",
      decidedAt,
      decidedClock: shortClock(decidedAt) ?? null,
      workerThreadId,
      taskId,
      ownThread: workerThreadId === null,
      prompts,
      answerLabels: labels,
      answerText: answer.answerText,
      answerNote: answer.answerNote,
      hasSecret,
    });
  });
  return {
    known: true,
    rows,
    pending: rows.filter((row) => row.state === "pending").length,
    answered: rows.filter((row) => row.state === "answered").length,
    closed: rows.filter((row) => row.state === "dismissed" || row.state === "expired").length,
  };
}

/** "5 · 1 pending · 2 answered · 1 closed" in the same shape as the other section counts. */
export function questionCountSummary(outline: QuestionOutline): string {
  if (!outline.known) return "";
  const parts = [String(outline.rows.length)];
  if (outline.pending > 0) parts.push(outline.pending + " pending");
  if (outline.answered > 0) parts.push(outline.answered + " answered");
  if (outline.closed > 0) parts.push(outline.closed + " closed");
  return parts.join(" · ");
}

/**
 * Rows attributable to one worker for its Explain panel: only rows asked on that worker's thread
 * (by worker_thread_id or thread_id). Never attributes the selected thread's own questions, or
 * another worker's, to a worker by guessing. null keeps "not reported" distinct from "none".
 */
export function questionsForWorker(
  questions: readonly SessionQuestion[] | null | undefined,
  workerThreadId: string | null | undefined,
): readonly SessionQuestion[] | null {
  if (!Array.isArray(questions)) return null;
  const source: readonly SessionQuestion[] = questions;
  const id = workerThreadId?.trim();
  if (!id) return [];
  return source.filter((question) => (question.worker_thread_id ?? null) === id || question.thread_id === id);
}
