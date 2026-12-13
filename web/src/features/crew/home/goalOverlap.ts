import type { CrewGoal } from "../../../generated/CrewGoal";
import type { CrewGoalAttempt } from "../../../generated/CrewGoalAttempt";
import type { CrewGoalStep } from "../../../generated/CrewGoalStep";

export type ParallelismMode =
  | "parallel"
  | "serial"
  | "single"
  | "interrupted"
  | "timing_omitted"
  | "empty";

export type BadgeTone = "warn" | "neutral" | null;

export interface AttemptEntry {
  taskId: string;
  attemptNumber: number;
  botId: string;
  botName: string;
  stepId: string;
  stepTitle: string;
  state: string;
  stateLabel: string;
  shortSha: string | null;
  reason: string;
  superseded: boolean;
}

export interface WriterAttemptGroup {
  stepId: string;
  stepTitle: string;
  primary: AttemptEntry;
  prior: AttemptEntry[];
}

export interface VerificationEntry {
  stepId: string;
  stepTitle: string;
  roleLabel: "QA" | "Reviewer";
  botName: string;
  state: string;
  stateLabel: string;
  attemptCount: number;
  supersededCount: number;
  reason: string;
}

export interface GoalParallelismSummary {
  mode: ParallelismMode;
  headline: string;
  badge: string | null;
  badgeTone: BadgeTone;
  detail: string | null;
  distinctWriters: number;
  reviewerCount: number;
  qaCount: number;
  overlapMs: number | null;
  incompleteTiming: boolean;
  totalWriterAttempts: number;
  attemptGroups: WriterAttemptGroup[];
  verification: VerificationEntry[];
}

interface WriterInterval {
  startMs: number;
  endMs: number;
  botId: string;
}

function parseTimestamp(value: string | null | undefined): number | null {
  if (!value) return null;
  const ms = Date.parse(value);
  return Number.isFinite(ms) ? ms : null;
}

function attemptStatusLabel(state: string, superseded: boolean): string {
  if (superseded) return "Superseded";
  switch (state) {
    case "succeeded":
      return "Passed";
    case "running":
      return "Running";
    case "failed":
      return "Failed";
    case "interrupted":
      return "Interrupted";
    case "queued":
      return "Queued";
    case "cancelled":
      return "Cancelled";
    default:
      return state;
  }
}

export function formatOverlapDuration(overlapMs: number): string {
  if (overlapMs > 0 && overlapMs < 50) {
    return "< 0.1 seconds";
  }
  const tenths = Math.round(overlapMs / 100);
  if (tenths < 600) {
    const secs = (tenths / 10).toFixed(1);
    return secs === "1.0" ? "1.0 second" : `${secs} seconds`;
  }
  const totalSeconds = Math.round(overlapMs / 1000);
  const mins = Math.floor(totalSeconds / 60);
  const secs = totalSeconds % 60;
  if (secs === 0) return mins === 1 ? "1 minute" : `${mins} minutes`;
  return `${mins}m ${secs}s`;
}

function sweepWriterOverlapMs(intervals: WriterInterval[]): number {
  if (intervals.length < 2) return 0;
  const events: Array<{ t: number; delta: 1 | -1; botId: string }> = [];
  for (const { startMs, endMs, botId } of intervals) {
    events.push({ t: startMs, delta: 1, botId });
    events.push({ t: endMs, delta: -1, botId });
  }
  // End events (-1) sort before start events (+1) at equal timestamps so touching intervals contribute 0.
  events.sort((a, b) => a.t - b.t || a.delta - b.delta);

  const activeByBot = new Map<string, number>();
  let distinctActive = 0;
  let prevT: number | null = null;
  let overlapMs = 0;

  for (const event of events) {
    if (prevT !== null && distinctActive >= 2 && event.t > prevT) {
      overlapMs += event.t - prevT;
    }
    const prevCount = activeByBot.get(event.botId) ?? 0;
    const nextCount = prevCount + event.delta;
    if (prevCount === 0 && nextCount > 0) distinctActive += 1;
    else if (prevCount > 0 && nextCount === 0) distinctActive -= 1;
    activeByBot.set(event.botId, nextCount);
    prevT = event.t;
  }
  return overlapMs;
}

function toAttemptEntry(attempt: CrewGoalAttempt, attemptNumber: number, stepTitle: string): AttemptEntry {
  const superseded = Boolean(attempt.superseded_at);
  return {
    taskId: attempt.task_id,
    attemptNumber,
    botId: attempt.bot_id,
    botName: attempt.bot_name,
    stepId: attempt.step_id,
    stepTitle,
    state: superseded ? "superseded" : attempt.state,
    stateLabel: attemptStatusLabel(attempt.state, superseded),
    shortSha: attempt.writer_head ? attempt.writer_head.slice(0, 6) : null,
    reason: attempt.reason,
    superseded,
  };
}

export function summarizeGoalParallelism(goal: CrewGoal, nowMs?: number): GoalParallelismSummary {
  const stepsById = new Map<string, CrewGoalStep>();
  const stepOrder = new Map<string, number>();
  goal.plan.steps.forEach((step, index) => {
    stepsById.set(step.id, step);
    stepOrder.set(step.id, index);
  });

  const writerAttempts: CrewGoalAttempt[] = [];
  const reviewAttempts: CrewGoalAttempt[] = [];
  const qaAttempts: CrewGoalAttempt[] = [];

  for (const attempt of goal.attempts) {
    const kind = stepsById.get(attempt.step_id)?.kind;
    if (kind === "work") writerAttempts.push(attempt);
    else if (kind === "review") reviewAttempts.push(attempt);
    else if (kind === "check") qaAttempts.push(attempt);
  }

  const reviewerCount = new Set(reviewAttempts.map((a) => a.bot_id).filter(Boolean)).size;
  const qaCount = new Set(qaAttempts.map((a) => a.bot_id).filter(Boolean)).size;

  // Prefer started/non-queued writer attempts; fall back to all writer attempts when stopped/interrupted.
  const startedOrActiveWriters = writerAttempts.filter(
    (a) => a.started_at != null || (a.state !== "queued" && a.state !== "cancelled"),
  );
  const distinctWriterBots = new Set(
    (startedOrActiveWriters.length > 0
      ? startedOrActiveWriters
      : goal.state === "stopped" || writerAttempts.some((a) => a.state === "interrupted")
        ? writerAttempts
        : []
    ).map((a) => a.bot_id).filter(Boolean),
  );
  const distinctWriters = distinctWriterBots.size;

  // Sweep-line overlap over [started_at, ended_at] for all started/non-queued writer attempts,
  // including superseded attempts. Queue time (queued_at) is strictly excluded.
  let incompleteTiming = false;
  const intervals: WriterInterval[] = [];
  const liveNow =
    (goal.state === "active" || goal.state === "paused") && nowMs !== undefined && Number.isFinite(nowMs)
      ? nowMs
      : null;

  for (const attempt of startedOrActiveWriters) {
    const hasRawStart = attempt.started_at != null;
    if (!hasRawStart && (attempt.state === "interrupted" || attempt.state === "failed")) {
      continue;
    }
    const startMs = parseTimestamp(attempt.started_at);
    if (startMs === null) {
      if (distinctWriters >= 2 && (attempt.state === "succeeded" || attempt.state === "running" || hasRawStart)) {
        incompleteTiming = true;
      }
      continue;
    }
    let endMs = parseTimestamp(attempt.ended_at);
    if (endMs === null && liveNow !== null && attempt.state === "running") {
      endMs = liveNow;
    }
    if (endMs === null || endMs < startMs) {
      if (distinctWriters >= 2) incompleteTiming = true;
      continue;
    }
    if (endMs === startMs) {
      continue;
    }
    if (attempt.bot_id) {
      intervals.push({ startMs, endMs, botId: attempt.bot_id });
    }
  }

  const rawOverlapMs = incompleteTiming ? null : sweepWriterOverlapMs(intervals);

  const latestNonSupersededByStep = new Map<string, CrewGoalAttempt>();
  for (const attempt of goal.attempts) {
    if (!attempt.superseded_at) {
      latestNonSupersededByStep.set(attempt.step_id, attempt);
    }
  }
  const hasLatestInterruptedStep = [...latestNonSupersededByStep.values()].some(
    (attempt) => attempt.state === "interrupted",
  );
  const hasUnreconciledInterruption =
    goal.state === "stopped" || (goal.state !== "completed" && hasLatestInterruptedStep);

  let mode: ParallelismMode;
  let headline: string;
  let badge: string | null = null;
  let badgeTone: BadgeTone = null;
  let detail: string | null = null;
  let overlapMs: number | null;

  if (hasUnreconciledInterruption) {
    mode = "interrupted";
    headline = "Pending reconciliation";
    badge = "Interrupted";
    badgeTone = "warn";
    detail = "Awaiting persisted evidence before reconciliation.";
    overlapMs = null;
  } else if (distinctWriters === 0) {
    mode = "empty";
    headline = "No active writers";
    overlapMs = null;
  } else if (distinctWriters === 1) {
    mode = "single";
    headline = "1 Builder";
    badge = "1 active writer";
    badgeTone = "neutral";
    detail = "Ran with one writer.";
    overlapMs = 0;
  } else if (incompleteTiming) {
    mode = "timing_omitted";
    headline = `${distinctWriters} Builders`;
    badge = "Timing omitted";
    badgeTone = "neutral";
    detail = "Timing omitted because run timestamps are incomplete.";
    overlapMs = null;
  } else if (rawOverlapMs !== null && rawOverlapMs > 0) {
    mode = "parallel";
    headline = `${distinctWriters} Builders · ${formatOverlapDuration(rawOverlapMs)} working together`;
    overlapMs = rawOverlapMs;
  } else {
    mode = "serial";
    headline = `${distinctWriters} Builders · Serial`;
    badge = "No overlap";
    badgeTone = "neutral";
    detail = "Writers ran one after another; no parallel overlap.";
    overlapMs = 0;
  }

  // Group writer attempts by step_id in plan step order.
  const writerByStep = new Map<string, CrewGoalAttempt[]>();
  for (const attempt of writerAttempts) {
    const list = writerByStep.get(attempt.step_id) ?? [];
    list.push(attempt);
    writerByStep.set(attempt.step_id, list);
  }
  const attemptGroups: WriterAttemptGroup[] = [...writerByStep.entries()]
    .sort(([a], [b]) => (stepOrder.get(a) ?? Number.MAX_SAFE_INTEGER) - (stepOrder.get(b) ?? Number.MAX_SAFE_INTEGER))
    .map(([stepId, list]) => {
      const stepTitle = stepsById.get(stepId)?.title ?? stepId;
      const entries = list.map((attempt, index) => toAttemptEntry(attempt, index + 1, stepTitle));
      const latestCurrent = [...entries].reverse().find((entry) => !entry.superseded);
      const primary = latestCurrent ?? entries[entries.length - 1]!;
      const prior = entries.filter((entry) => entry !== primary);
      return { stepId, stepTitle, primary, prior };
    });

  // Group verification (check/review) attempts by step_id in plan step order.
  const verificationByStep = new Map<string, CrewGoalAttempt[]>();
  for (const attempt of [...qaAttempts, ...reviewAttempts]) {
    const list = verificationByStep.get(attempt.step_id) ?? [];
    list.push(attempt);
    verificationByStep.set(attempt.step_id, list);
  }
  const verification: VerificationEntry[] = [...verificationByStep.entries()]
    .sort(([a], [b]) => (stepOrder.get(a) ?? Number.MAX_SAFE_INTEGER) - (stepOrder.get(b) ?? Number.MAX_SAFE_INTEGER))
    .map(([stepId, list]) => {
      const step = stepsById.get(stepId);
      const latest = list[list.length - 1]!;
      const superseded = Boolean(latest.superseded_at);
      return {
        stepId,
        stepTitle: step?.title ?? stepId,
        roleLabel: step?.kind === "review" ? "Reviewer" : "QA",
        botName: latest.bot_name,
        state: superseded ? "superseded" : latest.state,
        stateLabel: attemptStatusLabel(latest.state, superseded),
        attemptCount: list.length,
        supersededCount: list.filter((a) => Boolean(a.superseded_at)).length,
        reason: latest.reason,
      };
    });

  return {
    mode,
    headline,
    badge,
    badgeTone,
    detail,
    distinctWriters,
    reviewerCount,
    qaCount,
    overlapMs,
    incompleteTiming,
    totalWriterAttempts: writerAttempts.length,
    attemptGroups,
    verification,
  };
}
