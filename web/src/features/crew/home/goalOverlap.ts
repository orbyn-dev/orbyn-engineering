import type { CrewGoal } from "../../../generated/CrewGoal";
import type { CrewGoalAttempt } from "../../../generated/CrewGoalAttempt";
import type { CrewGoalStep } from "../../../generated/CrewGoalStep";
import type { SessionTask } from "../../../generated/SessionTask";
import type { SessionWorker } from "../../../generated/SessionWorker";
import {
  PARALLEL_UNIT_LABELS,
  buildDependencyChains,
  classifyParallelState,
  hasRecordedEvidence,
  type ChainInput,
  type DependencyChainNode,
  type ParallelUnitState,
} from "./goalRows";

export {
  PARALLEL_UNIT_LABELS,
  buildDependencyChains,
  classifyParallelState,
  hasRecordedEvidence,
  type DependencyChainNode,
  type ParallelUnitState,
};

export type ParallelismMode =
  | "parallel"
  | "serial"
  | "single"
  | "interrupted"
  | "timing_omitted"
  | "empty";

export type BadgeTone = "warn" | "neutral" | null;

export interface OverlapWindow {
  startIso: string;
  endIso: string;
  windowCount: number;
}

export interface AttemptEntry {
  taskId: string;
  attemptNumber: number;
  botId: string;
  botName: string;
  stepId: string;
  stepTitle: string;
  state: string;
  stateLabel: string;
  parallelState: ParallelUnitState;
  parallelStateLabel: string;
  hasEvidence: boolean;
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
  parallelState: ParallelUnitState;
  parallelStateLabel: string;
  hasEvidence: boolean;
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
  overlapWindow: OverlapWindow | null;
  incompleteTiming: boolean;
  totalWriterAttempts: number;
  activeExecutingCount: number;
  waitingCount: number;
  queuedCount: number;
  interruptedCount: number;
  recoveredCount: number;
  stateCounts: Record<ParallelUnitState, number>;
  dependencyChains: DependencyChainNode[][];
  attemptGroups: WriterAttemptGroup[];
  verification: VerificationEntry[];
}

export interface SessionParallelSummary {
  mode: ParallelismMode;
  overlapMs: number | null;
  overlapWindow: OverlapWindow | null;
  incompleteTiming: boolean;
  activeExecutingCount: number;
  waitingCount: number;
  queuedCount: number;
  stateCounts: Record<ParallelUnitState, number>;
  dependencyChains: DependencyChainNode[][];
  activeWorkerNames: string[];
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

function emptyStateCounts(): Record<ParallelUnitState, number> {
  return { queued: 0, executing: 0, waiting: 0, failed: 0, verified: 0, unknown: 0 };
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

function sweepWriterOverlap(intervals: WriterInterval[]): { overlapMs: number; window: OverlapWindow | null } {
  if (intervals.length < 2) return { overlapMs: 0, window: null };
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
  let firstOverlapStart: number | null = null;
  let lastOverlapEnd: number | null = null;
  let windowCount = 0;

  for (const event of events) {
    if (prevT !== null && distinctActive >= 2 && event.t > prevT) {
      if (lastOverlapEnd === null || prevT > lastOverlapEnd) windowCount += 1;
      overlapMs += event.t - prevT;
      if (firstOverlapStart === null) firstOverlapStart = prevT;
      lastOverlapEnd = event.t;
    }
    const prevCount = activeByBot.get(event.botId) ?? 0;
    const nextCount = prevCount + event.delta;
    if (prevCount === 0 && nextCount > 0) distinctActive += 1;
    else if (prevCount > 0 && nextCount === 0) distinctActive -= 1;
    activeByBot.set(event.botId, nextCount);
    prevT = event.t;
  }
  const window =
    overlapMs > 0 && firstOverlapStart !== null && lastOverlapEnd !== null
      ? { startIso: new Date(firstOverlapStart).toISOString(), endIso: new Date(lastOverlapEnd).toISOString(), windowCount }
      : null;
  return { overlapMs, window };
}

function toAttemptEntry(attempt: CrewGoalAttempt, attemptNumber: number, stepTitle: string): AttemptEntry {
  const superseded = Boolean(attempt.superseded_at);
  const parallelState = classifyParallelState({
    state: attempt.state,
    evidence: attempt.evidence,
    superseded,
  });
  return {
    taskId: attempt.task_id,
    attemptNumber,
    botId: attempt.bot_id,
    botName: attempt.bot_name,
    stepId: attempt.step_id,
    stepTitle,
    state: superseded ? "superseded" : attempt.state,
    stateLabel: attemptStatusLabel(attempt.state, superseded),
    parallelState,
    parallelStateLabel: PARALLEL_UNIT_LABELS[parallelState],
    hasEvidence: hasRecordedEvidence(attempt.evidence),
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

  // A failed or interrupted claim may never launch. Keep it in the history below,
  // but count the same writers for the headline and the overlap sweep. Running and
  // succeeded attempts prove execution even when their timing is incomplete.
  const executedWriters = writerAttempts.filter(
    (a) => a.started_at != null || a.state === "running" || a.state === "succeeded",
  );
  const distinctWriters = new Set(executedWriters.map((a) => a.bot_id).filter(Boolean)).size;

  let incompleteTiming = false;
  const intervals: WriterInterval[] = [];
  const liveNow =
    (goal.state === "active" || goal.state === "paused") && nowMs !== undefined && Number.isFinite(nowMs)
      ? nowMs
      : null;

  for (const attempt of executedWriters) {
    const startMs = parseTimestamp(attempt.started_at);
    if (startMs === null) {
      if (distinctWriters >= 2) incompleteTiming = true;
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

  const swept = incompleteTiming ? { overlapMs: null, window: null } : sweepWriterOverlap(intervals);
  const rawOverlapMs = swept.overlapMs;

  const latestByStep = new Map<string, CrewGoalAttempt>();
  const latestNonSupersededByStep = new Map<string, CrewGoalAttempt>();
  const attemptsByStep = new Map<string, CrewGoalAttempt[]>();
  for (const attempt of goal.attempts) {
    latestByStep.set(attempt.step_id, attempt);
    if (!attempt.superseded_at) {
      latestNonSupersededByStep.set(attempt.step_id, attempt);
    }
    const list = attemptsByStep.get(attempt.step_id) ?? [];
    list.push(attempt);
    attemptsByStep.set(attempt.step_id, list);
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
  let overlapWindow: OverlapWindow | null = null;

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
    overlapWindow = swept.window;
  } else {
    mode = "serial";
    headline = `${distinctWriters} Builders · Serial`;
    badge = "No overlap";
    badgeTone = "neutral";
    detail = "Writers ran one after another; no parallel overlap.";
    overlapMs = 0;
  }

  // Classify every plan step into the 6 canonical states and build dependency chains.
  const stateCounts = emptyStateCounts();
  const chainInputs: ChainInput[] = [];
  const activeExecutingBots = new Set<string>();
  let interruptedCount = 0;
  let recoveredCount = 0;

  for (const step of goal.plan.steps) {
    const stepAttempts = attemptsByStep.get(step.id) ?? [];
    const latest = latestByStep.get(step.id);
    const unmetDeps = step.depends_on.filter((depId) => {
      if (!stepsById.has(depId)) return false;
      const upstream = latestByStep.get(depId);
      return !upstream || upstream.state !== "succeeded" || Boolean(upstream.superseded_at);
    });
    const parallelState = classifyParallelState({
      state: latest?.state ?? (unmetDeps.length > 0 ? "waiting" : "queued"),
      waitingOnCount: unmetDeps.length,
      evidence: latest?.evidence,
      superseded: Boolean(latest?.superseded_at),
    });
    stateCounts[parallelState] += 1;
    if (latest && !latest.superseded_at && !latest.ended_at && latest.state === "running" && latest.started_at && latest.bot_id) {
      activeExecutingBots.add(latest.bot_id);
    }
    if (latest && !latest.superseded_at && latest.state === "interrupted") interruptedCount += 1;
    if (stepAttempts.length > 1 && latest && (latest.state === "running" || latest.state === "succeeded")) {
      if (stepAttempts.slice(0, -1).some((a) => a.state === "interrupted" || a.state === "failed" || Boolean(a.superseded_at))) {
        recoveredCount += 1;
      }
    }
    chainInputs.push({
      id: step.id,
      title: step.title,
      owner: latest?.bot_name ?? null,
      state: parallelState,
      dependsOn: step.depends_on,
    });
  }
  const dependencyChains = buildDependencyChains(chainInputs);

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
      const parallelState = classifyParallelState({
        state: latest.state,
        evidence: latest.evidence,
        superseded,
      });
      return {
        stepId,
        stepTitle: step?.title ?? stepId,
        roleLabel: step?.kind === "review" ? "Reviewer" : "QA",
        botName: latest.bot_name,
        state: superseded ? "superseded" : latest.state,
        stateLabel: attemptStatusLabel(latest.state, superseded),
        parallelState,
        parallelStateLabel: PARALLEL_UNIT_LABELS[parallelState],
        hasEvidence: hasRecordedEvidence(latest.evidence),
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
    overlapWindow,
    incompleteTiming,
    totalWriterAttempts: writerAttempts.length,
    activeExecutingCount: activeExecutingBots.size,
    waitingCount: stateCounts.waiting,
    queuedCount: stateCounts.queued,
    interruptedCount,
    recoveredCount,
    stateCounts,
    dependencyChains,
    attemptGroups,
    verification,
  };
}

/**
 * Computes actual overlap, 6-state breakdown, and dependency chains for the in-thread SessionPanel
 * directly from real SessionTask/CrewGoal event timestamps (excluding queued-only time).
 */
export function summarizeSessionParallelism(input: {
  workers: readonly SessionWorker[];
  tasks: readonly SessionTask[];
  goal: CrewGoal | null;
  nowMs?: number;
}): SessionParallelSummary {
  const { workers, tasks, goal, nowMs } = input;
  const stateCounts = emptyStateCounts();
  const intervals: WriterInterval[] = [];
  const activeWorkerNames: string[] = [];
  const executingBots = new Set<string>();
  let incompleteTiming = false;

  for (const worker of workers) {
    if (worker.group === "running") {
      executingBots.add(worker.bot_id);
      const label = worker.bot_name.trim() || worker.bot_id;
      if (!activeWorkerNames.includes(label)) activeWorkerNames.push(label);
    }
  }

  const allTaskAttempts = tasks.flatMap((task) => task.attempts);
  const executedAttempts = allTaskAttempts.filter((attempt) => attempt.started_at != null || attempt.state === "running" || attempt.state === "succeeded");
  const distinctTaskBots = new Set(executedAttempts.map((a) => a.bot_id).filter(Boolean)).size;
  const sessionLive = executingBots.size > 0 || goal?.state === "active" || goal?.state === "paused";
  const liveNow = sessionLive && nowMs !== undefined && Number.isFinite(nowMs) ? nowMs : null;

  for (const attempt of executedAttempts) {
    const startMs = parseTimestamp(attempt.started_at);
    if (startMs === null) {
      if (distinctTaskBots >= 2 || executingBots.size >= 2) incompleteTiming = true;
      continue;
    }
    let endMs = parseTimestamp(attempt.ended_at);
    if (endMs === null && attempt.state === "running" && liveNow !== null) {
      endMs = liveNow;
    }
    if (endMs === null || endMs < startMs) {
      if (distinctTaskBots >= 2 || executingBots.size >= 2) incompleteTiming = true;
      continue;
    }
    if (endMs > startMs && attempt.bot_id) {
      intervals.push({ startMs, endMs, botId: attempt.bot_id });
    }
  }
  const distinctIntervalBots = new Set(intervals.map((i) => i.botId)).size;
  if (executingBots.size >= 2 && distinctIntervalBots < 2) {
    incompleteTiming = true;
  }

  const chainInputs: ChainInput[] = tasks.map((task) => {
    const latest = [...task.attempts].reverse().find((a) => !a.superseded) ?? task.attempts[task.attempts.length - 1];
    const deps = task.blocked_by.length > 0 ? task.blocked_by : task.depends_on;
    const parallelState = classifyParallelState({
      state: task.state,
      waitingOnCount: task.blocked_by.length,
      evidence: latest?.evidence,
      superseded: Boolean(latest?.superseded),
      verification: task.verification,
    });
    stateCounts[parallelState] += 1;
    return {
      id: task.id,
      title: task.title,
      owner: task.owner_bot_name?.trim() || null,
      state: parallelState,
      dependsOn: deps,
    };
  });

  const dependencyChains = buildDependencyChains(chainInputs);
  const goalSummary = goal && goal.attempts.length > 0 ? summarizeGoalParallelism(goal, nowMs) : null;

  let overlapMs: number | null = null;
  let overlapWindow: OverlapWindow | null = null;
  let mode: ParallelismMode;

  if (goalSummary && goalSummary.mode !== "empty") {
    mode = goalSummary.mode;
    overlapMs = goalSummary.overlapMs;
    overlapWindow = goalSummary.overlapWindow;
    incompleteTiming = goalSummary.incompleteTiming;
  } else if (incompleteTiming) {
    mode = "timing_omitted";
  } else if (distinctTaskBots === 0) {
    mode = "empty";
  } else if (distinctTaskBots === 1) {
    mode = "single";
    overlapMs = 0;
  } else {
    const swept = sweepWriterOverlap(intervals);
    if (swept.overlapMs > 0) {
      mode = "parallel";
      overlapMs = swept.overlapMs;
      overlapWindow = swept.window;
    } else {
      mode = "serial";
      overlapMs = 0;
    }
  }

  const waitingWorkers = workers.filter((w) => w.group === "waiting").length;
  return {
    mode,
    overlapMs,
    overlapWindow,
    incompleteTiming,
    activeExecutingCount: executingBots.size,
    waitingCount: Math.max(stateCounts.waiting, waitingWorkers),
    queuedCount: stateCounts.queued,
    stateCounts,
    dependencyChains,
    activeWorkerNames,
  };
}
