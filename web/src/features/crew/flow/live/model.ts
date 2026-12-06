// What the Flow screens show from the Flow routes' answers: words, tones and counts. Pure functions, no copy beyond
// the words Crew Designs draws. Nothing here reads a check, a command or an excerpt: the routes carry none.
import type { FlowCell } from "../../../../generated/FlowCell";
import type { FlowCellState } from "../../../../generated/FlowCellState";
import type { FlowCounts } from "../../../../generated/FlowCounts";
import type { FlowFilter } from "../../../../generated/FlowFilter";
import type { FlowGate } from "../../../../generated/FlowGate";
import type { FlowLane } from "../../../../generated/FlowLane";
import type { FlowStage } from "../../../../generated/FlowStage";
import type { FlowTaskRow } from "../../../../generated/FlowTaskRow";

/** The ten stages in the order of the line, with the short name of a column and the full name of a stage. */
export const STAGES: { stage: FlowStage; column: string; name: string }[] = [
  { stage: "brief", column: "Brief", name: "Brief" },
  { stage: "route", column: "Route", name: "Route" },
  { stage: "build", column: "Build", name: "Build" },
  { stage: "checks", column: "Checks", name: "Checks" },
  { stage: "code", column: "Code", name: "Code review" },
  { stage: "security", column: "Security", name: "Security review" },
  { stage: "finding", column: "Finding", name: "Finding check" },
  { stage: "merge", column: "Merge", name: "Merge queue" },
  { stage: "main", column: "Main", name: "Main" },
  { stage: "you", column: "You", name: "You" },
];

export const FILTERS: { filter: FlowFilter; label: string }[] = [
  { filter: "all", label: "All" },
  { filter: "needs_you", label: "Needs you" },
  { filter: "reviewing", label: "Reviewing" },
  { filter: "failed", label: "Failed" },
  { filter: "passed", label: "Passed" },
];

/** A filter chip's count, from the counts the service gives over the whole crew (before any filter, search or engine). */
export function countOf(counts: FlowCounts, filter: FlowFilter): number {
  return filter === "all" ? counts.all : filter === "needs_you" ? counts.needs_you : counts[filter];
}

export type Tone = "ok" | "run" | "need" | "fail" | "pend" | "skip" | "rev";
export type Glyph = "ok" | "alert" | "eye" | "spin" | null;

const TONE: Record<FlowCellState, Tone> = { done: "ok", running: "run", needs_you: "need", failed: "fail", pending: "pend", skipped: "skip", review_waiting: "rev" };
const GLYPH: Record<FlowCellState, Glyph> = { done: "ok", running: "spin", needs_you: "alert", failed: "alert", pending: null, skipped: null, review_waiting: "eye" };
/** A word for a state, for a screen reader and the cell's tooltip; the cell itself draws a glyph and a count. */
const STATE_WORD: Record<FlowCellState, string> = { done: "Done", running: "Running", needs_you: "Needs you", failed: "Failed", pending: "Not reached", skipped: "Skipped", review_waiting: "Waiting for your review after the merge" };

export interface CellView {
  tone: Tone;
  glyph: Glyph;
  /** The count written in the cell: "3/3" for checks, "×3" for reviewer lanes, "–" for a skipped stage, or nothing. */
  text: string;
  /** What the cell says to a screen reader: the stage, its state and its count. */
  label: string;
}

/** One cell of a task's line. `passed` and `of` are checks; `lanes` is the reviewer lanes that ran. */
export function cellView(cell: FlowCell, name: string): CellView {
  const count = cell.passed != null && cell.of != null ? `${cell.passed}/${cell.of}` : cell.lanes != null && cell.lanes > 0 ? `×${cell.lanes}` : "";
  const text = cell.state === "skipped" ? "–" : cell.state === "pending" ? "" : count;
  return { tone: TONE[cell.state], glyph: GLYPH[cell.state], text, label: `${name}: ${STATE_WORD[cell.state]}${count ? ` ${count}` : ""}` };
}

/** The cell of a stage, or a not-reached one when the row carries fewer than ten. */
export function cellOf(row: FlowTaskRow, stage: FlowStage): FlowCell {
  return row.cells.find((cell) => cell.stage === stage) ?? { stage, state: "pending" };
}

export interface RoundView {
  tone: Tone | "plain";
  text: string;
}

/** The Round column: the loop count, red when the task failed or stopped, blue while it runs, "Queued" before it starts. */
export function roundView(row: FlowTaskRow): RoundView {
  if (row.state === "briefed") return { tone: "plain", text: "Queued" };
  const text = `Round ${row.round}`;
  if (row.state === "running" || row.state === "verifying" || row.state === "changed_approach" || row.state === "routed") return { tone: "run", text };
  if (row.state === "failed" || row.state === "stopped") return { tone: "fail", text };
  if (row.state === "needs_person") return row.could_not_start ? { tone: "fail", text: "Could not start" } : { tone: "need", text };
  return { tone: "plain", text };
}

/** The word on a stage's chip in the zoomed stage list, in Crew Designs' own words. */
export function stageWord(stage: FlowStage, cell: FlowCell): { tone: "ok" | "info" | "warn" | "err" | "neutral"; text: string; title?: string } {
  const { state } = cell;
  const tone = state === "done" ? "ok" : state === "running" ? "info" : state === "needs_you" ? "warn" : state === "failed" ? "err" : "neutral";
  const waiting = { tone, text: state === "skipped" ? "Skipped" : "Waiting" } as const;
  if (state === "pending" || state === "skipped") return waiting;
  if (state === "needs_you") return { tone, text: "Needs you" };
  // A merged change waiting for the person asks for no decision before the merge: the chip is neutral, and its tooltip says what it waits for.
  if (state === "review_waiting") return { tone: "neutral", text: "Waiting", title: STATE_WORD.review_waiting };
  if (stage === "checks" && cell.passed != null && cell.of != null) return { tone, text: `${cell.passed} of ${cell.of}` };
  if (state === "failed") return { tone, text: "Failed" };
  if (state === "running") return { tone, text: stage === "code" || stage === "security" ? "Reviewing" : "Running" };
  switch (stage) {
    case "brief": return { tone, text: "Written" };
    case "route": return { tone, text: "Routed" };
    case "finding": return { tone, text: "Clear" };
    case "merge": return { tone, text: "Merged" };
    case "main": return { tone, text: "Healthy" };
    case "code":
    case "security": return { tone, text: "No findings" };
    default: return { tone, text: "Done" };
  }
}

/** What a lane says: its findings by check, else its state. */
export function laneWord(lane: FlowLane): string {
  if (lane.confirmed > 0) return `${lane.confirmed} confirmed`;
  if (lane.unconfirmed > 0) return `${lane.unconfirmed} unconfirmed`;
  if (lane.state === "running" || lane.state === "verifying" || lane.state === "routed" || lane.state === "briefed") return "Reviewing";
  if (lane.state === "passed") return "No findings";
  return lane.state.replaceAll("_", " ");
}

/** Who decided a gate, in the words of the design's legend. */
export function decidedBy(gate: Pick<FlowGate, "decided_by"> | { decider: string }): string {
  const who = "decider" in gate ? gate.decider : gate.decided_by;
  return who === "code" ? "Code" : who === "finding" || who === "confirmed_finding" ? "A confirmed finding" : who === "person" ? "You" : who.replaceAll("_", " ");
}

/** A service word such as `needs_person` or `looks_good` as plain text. */
export const plain = (word: string): string => word.replaceAll("_", " ");

/** A gate's stage as the first word of its card's title: the wire word, spaced and capital ("finding_check" → "Finding check"). */
export function gateStageWord(stage: string): string {
  const word = plain(stage);
  return word.charAt(0).toUpperCase() + word.slice(1);
}

/** A gate's decision in the design's words: a pass and a fail read in the past tense, a finding check keeps its own word. */
export const gateDecisionWord = (decision: string): string =>
  decision === "pass" ? "passed" : decision === "fail" ? "failed" : plain(decision);

/** The design's red card: a failed check or a confirmed finding is a gate that blocks the task. */
export const gateBlocks = (decision: string): boolean => decision === "fail" || decision === "confirmed";

/** A task that is over: only then does the service serve a gate's reason, and only then may it be shown. */
export const taskFinal = (state: string): boolean => state === "passed" || state === "stopped" || state === "cancelled";

/** A check's row word: its kind, when the task's key names one, and its id. Never the key's own text for the check. */
export const checkName = (check: { id: string; kind?: string | null }): string =>
  check.kind ? `${plain(check.kind)} · ${check.id}` : check.id;

/** The first seven characters of a commit, as the designs show a hash. */
export const shortCommit = (commit: string): string => commit.slice(0, 7);

/** A moment as the person's own clock reads it, for example "Sat 7 Nov, 15:02". An unreadable one is shown as sent. */
export function when(iso: string): string {
  const at = new Date(iso);
  if (Number.isNaN(at.getTime())) return iso;
  return at.toLocaleString("en-GB", { weekday: "short", day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" });
}

/** The time of a restart-history line: the short local time, as the rest of the zoom writes it. */
export function ledgerTime(iso: string): string {
  const at = new Date(iso);
  if (Number.isNaN(at.getTime())) return "";
  return at.toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });
}

const STOPPED_AFTER_RESTART: Record<string, string> = {
  already_resumed: "Stopped after a second restart. A task resumes once.",
  reviewer: "Stopped after a restart. A review does not resume.",
  not_resumable: "Stopped after a restart. This task cannot be resumed.",
  send_failed: "Stopped after a restart. The resume could not be sent.",
};

/** The words of one restart-history line, or null for a kind or reason this build does not know (nothing is drawn). */
export function ledgerWords(line: { kind: string; round?: number | null; secs?: number | null; why?: string | null }): string | null {
  switch (line.kind) {
    case "resumed":
      return typeof line.round === "number" ? `Resumed after a restart from round ${line.round}.` : "Resumed after a restart.";
    case "restart_stopped":
      return (line.why ? STOPPED_AFTER_RESTART[line.why] : undefined) ?? "Stopped after a restart.";
    case "downtime_excused": {
      if (typeof line.secs !== "number") return null;
      const minutes = Math.round(line.secs / 60);
      return minutes < 1 ? "Under a minute of downtime not counted." : `${minutes} min of downtime not counted.`;
    }
    case "cancelled":
      return "Cancelled.";
    case "rerun_checks_done":
      return "Checks re-run.";
    case "stop_retried":
      return "Stop retried.";
    default:
      return null;
  }
}

/** "8 of 31 shown": how many rows are drawn of those that match. */
export const shown = (rows: number, total: number): string => `${rows} of ${total} shown`;

/**
 * A task that resumed once after Orbyn restarted. The core adds `resumed` (and the attempt `round`) to the task read
 * with KC8; the generated types do not carry them yet, so they are read here and only when the service sends them.
 */
export type MaybeResumed = { resumed?: boolean | null; round?: number | null };

export const RESUMED_CARD = "Resumed after a restart from its last verified round.";

export const wasResumed = (task: object): boolean => (task as MaybeResumed).resumed === true;

/** The zoom's note: the round it resumed from is the one before the attempt now running. */
export function resumedNote(task: MaybeResumed): string {
  const from = typeof task.round === "number" && task.round > 1 ? `round ${task.round - 1}` : "its last verified round";
  return `Resumed after a restart from ${from}. Same key and budget. Nothing new is added.`;
}
