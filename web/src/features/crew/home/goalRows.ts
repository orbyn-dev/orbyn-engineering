import type { CrewGoal } from "../../../generated/CrewGoal";
import type { CrewGoalAttempt } from "../../../generated/CrewGoalAttempt";
import type { CrewGoalStep } from "../../../generated/CrewGoalStep";

export type ParallelUnitState =
  | "queued"
  | "executing"
  | "waiting"
  | "failed"
  | "complete"
  | "verified"
  | "unknown";

export const PARALLEL_UNIT_LABELS: Readonly<Record<ParallelUnitState, string>> = {
  queued: "Queued",
  executing: "Executing",
  waiting: "Waiting",
  failed: "Failed",
  complete: "Complete",
  verified: "Verified",
  unknown: "Unknown evidence",
};

export interface DependencyChainNode {
  id: string;
  title: string;
  owner: string | null;
  state: ParallelUnitState;
  stateLabel: string;
  cycle?: boolean;
}

export interface ChainInput {
  id: string;
  title: string;
  owner: string | null;
  state: ParallelUnitState;
  dependsOn: readonly string[];
}

/** True only when recorded non-empty, non-placeholder evidence exists. */
export function hasRecordedEvidence(evidence: string | null | undefined): boolean {
  if (typeof evidence !== "string") return false;
  const trimmed = evidence.trim();
  if (!trimmed) return false;
  return !/^(unknown|none|n\/a)$/i.test(trimmed);
}

/**
 * A successful writer receipt proves completion. Only a passing check, review or
 * explicit service verdict can establish verification.
 * Never returns "verified" when recorded evidence is missing, empty, or unknown.
 */
export function classifyParallelState(input: {
  state?: string | null;
  waitingOnCount?: number;
  evidence?: string | null;
  superseded?: boolean;
  verification?: string | null;
  kind?: string;
}): ParallelUnitState {
  if (input.superseded) return "unknown";
  const state = (input.state ?? "").trim().toLowerCase();
  const verification = (input.verification ?? "").trim().toLowerCase();
  const waiting = (input.waitingOnCount ?? 0) > 0;

  if (state === "running" || state === "in_progress" || state === "recovering") return "executing";
  if (state === "failed" || state === "cancelled" || state === "interrupted") return "failed";
  if (state === "waiting" || state === "blocked" || state === "needs_person") return "waiting";
  if (state === "queued" || state === "ready" || state === "pending") {
    return waiting ? "waiting" : "queued";
  }
  if (state === "succeeded" || state === "completed") {
    if (verification === "failed") return "failed";
    if (verification === "pending" || verification === "stale") return "waiting";
    if (verification === "unknown" || !hasRecordedEvidence(input.evidence)) return "unknown";
    if (verification === "verified") return "verified";
    if (verification) return verification === "not_required" ? "complete" : "unknown";
    return input.kind === "check" || input.kind === "review" ? "verified" : "complete";
  }
  return "unknown";
}

export function buildDependencyChains(items: readonly ChainInput[]): DependencyChainNode[][] {
  const byId = new Map<string, ChainInput>();
  const rawChildren = new Map<string, string[]>();
  for (const item of items) byId.set(item.id, item);
  for (const item of items) {
    for (const dep of item.dependsOn) {
      if (!byId.has(dep) || dep === item.id) continue;
      const list = rawChildren.get(dep) ?? [];
      if (!list.includes(item.id)) list.push(item.id);
      rawChildren.set(dep, list);
    }
  }
  // Transitive reduction: drop direct edge u -> v when v is already reachable from u via another child.
  const canReach = (start: string, target: string): boolean => {
    const seen = new Set<string>([start]);
    const stack = [start];
    while (stack.length > 0) {
      const current = stack.pop()!;
      for (const next of rawChildren.get(current) ?? []) {
        if (next === target) return true;
        if (!seen.has(next)) {
          seen.add(next);
          stack.push(next);
        }
      }
    }
    return false;
  };
  const children = new Map<string, string[]>();
  const hasParent = new Set<string>();
  for (const [parent, kids] of rawChildren) {
    const reduced = kids.filter(
      (kid) => !kids.some((other) => other !== kid && canReach(other, kid) && !canReach(kid, other)),
    );
    if (reduced.length > 0) {
      children.set(parent, reduced);
      for (const kid of reduced) hasParent.add(kid);
    }
  }
  const roots = items.filter((item) => !hasParent.has(item.id) && (children.get(item.id)?.length ?? 0) > 0);
  const chains: DependencyChainNode[][] = [];
  const emittedKeys = new Set<string>();
  const visitedAny = new Set<string>();
  const toNode = (item: ChainInput, cycle = false): DependencyChainNode => ({
    id: item.id,
    title: item.title,
    owner: item.owner,
    state: item.state,
    stateLabel: cycle ? "Cycle" : PARALLEL_UNIT_LABELS[item.state],
    ...(cycle ? { cycle: true } : {}),
  });
  const pushUnique = (chain: DependencyChainNode[]) => {
    const key = chain.map((node) => `${node.id}${node.cycle ? ":cycle" : ""}`).join("->");
    if (emittedKeys.has(key)) return;
    emittedKeys.add(key);
    chains.push(chain);
  };
  const walk = (id: string, path: DependencyChainNode[], seen: Set<string>) => {
    const item = byId.get(id);
    if (!item) return;
    if (seen.has(id)) {
      if (path.length >= 1 && chains.length < 6) {
        pushUnique([...path, toNode(item, true)]);
      }
      return;
    }
    visitedAny.add(id);
    const nextSeen = new Set(seen);
    nextSeen.add(id);
    const nextPath = [...path, toNode(item)];
    const kids = children.get(id) ?? [];
    if (kids.length === 0) {
      if (nextPath.length >= 2) pushUnique(nextPath);
      return;
    }
    for (const kid of kids) {
      if (chains.length >= 6) break;
      walk(kid, nextPath, nextSeen);
    }
  };
  for (const root of roots) {
    if (chains.length >= 6) break;
    walk(root.id, [], new Set());
  }
  // Surface pure dependency cycles (components with no root) instead of silently dropping them.
  for (const item of items) {
    if (chains.length >= 6) break;
    if (!visitedAny.has(item.id) && (children.get(item.id)?.length ?? 0) > 0) {
      walk(item.id, [], new Set());
    }
  }
  return chains;
}

export interface GoalRow {
  step: CrewGoalStep;
  attempts: CrewGoalAttempt[];
  latest: CrewGoalAttempt | undefined;
  waitingFor: CrewGoalStep[];
  state: string;
}

export const goalLabels: Record<string, string> = {
  work: "Build", check: "Check", review: "Review", delivery: "Deliver",
  planning: "Planning", plan_failed: "Planning failed", exhausted: "Retry limit reached",
  active: "Active", paused: "Paused", stopped: "Stopped", completed: "Complete",
  ready: "Ready", waiting: "Waiting", queued: "Queued", running: "Working",
  succeeded: "Passed", failed: "Failed", cancelled: "Cancelled", interrupted: "Interrupted",
  superseded: "Outdated", recovering: "Recovering",
};

/** Keep the recovery count and task details tied to the same current result. */
export function goalRecovery(attempts: readonly CrewGoalAttempt[]): "restart" | "retry" | null {
  const latest = attempts.at(-1);
  if (latest?.state !== "succeeded" || latest.superseded_at) return null;
  const prior = attempts.slice(0, -1);
  if (prior.some((attempt) => attempt.state === "interrupted")) return "restart";
  return prior.some((attempt) => attempt.state === "failed" || attempt.superseded_at) ? "retry" : null;
}

/** A running record alone cannot establish that a bot is still executing. */
export function goalAttemptForDisplay(goal: CrewGoal, attempt: CrewGoalAttempt, stale: boolean) {
  if (attempt.state !== "running") return attempt;
  const live = goal.state === "active" || goal.state === "paused";
  return !stale && live && !attempt.superseded_at && !attempt.ended_at && attempt.bot_id &&
    attempt.started_at && Number.isFinite(Date.parse(attempt.started_at)) ? attempt : { ...attempt, state: "unknown" };
}

export function goalRows(goal: CrewGoal, stale = false): GoalRow[] {
  const rows = goal.plan.steps.map((step) => {
    const attempts = goal.attempts.filter((attempt) => attempt.step_id === step.id)
      .map((attempt, i, all) => goalAttemptForDisplay(goal, attempt, stale || i !== all.length - 1));
    return { step, attempts, latest: attempts.at(-1) };
  });
  return rows.map((row) => {
    const { latest, attempts } = row;
    const waitingFor = rows.filter(({ step, latest: upstream }) =>
      row.step.depends_on.includes(step.id) && (upstream?.state !== "succeeded" || upstream.superseded_at),
    ).map(({ step }) => step);
    let state = latest?.state ?? (waitingFor.length ? "waiting" : "ready");
    if (latest?.superseded_at) state = "superseded";
    if (state === "running" && attempts.length > 1) state = "recovering";
    if ((!latest || latest.superseded_at) && ["stopped", "paused", "exhausted"].includes(goal.state)) state = goal.state;
    return { ...row, waitingFor, state };
  });
}

/** A worker may own multiple tasks. Count it once, and only after a recorded start. */
export function goalActivitySummary(goal: CrewGoal): string {
  if (goal.state !== "active" && goal.state !== "paused") return "";
  const working = new Set<string>();
  let queued = 0;
  for (const { latest } of goalRows(goal)) {
    if (!latest || latest.superseded_at || latest.ended_at) continue;
    if (latest.state === "queued" && !latest.started_at) queued++;
    if (latest.state === "running") {
      working.add(latest.bot_id);
    }
  }
  const parts = [];
  if (working.size) parts.push(working.size === 1 ? "1 bot working" : `${working.size} bots working in parallel`);
  if (queued) parts.push(queued === 1 ? "1 task queued" : `${queued} tasks queued`);
  return parts.join(" · ");
}

export function goalTime(value: string): string {
  const date = new Date(value);
  return Number.isFinite(date.getTime())
    ? date.toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit", second: "2-digit", hour12: false })
    : "Unknown";
}

/** Elapsed time is shared by all rows. Only confirmed timestamps create spans. */
export function goalWindow(goal: CrewGoal, now: number) {
  const start = Date.parse(goal.created_at);
  const end = Math.max(Date.parse(goal.updated_at), goal.attempts.some((a) => !a.ended_at && ["queued", "running"].includes(a.state)) ? now : 0);
  if (!Number.isFinite(start) || !Number.isFinite(end) || end <= start) return null;
  return { start, end };
}

export function attemptBars(attempt: CrewGoalAttempt, window: NonNullable<ReturnType<typeof goalWindow>>) {
  const queued = Date.parse(attempt.queued_at);
  const start = attempt.started_at ? Date.parse(attempt.started_at) : null;
  const end = attempt.ended_at ? Date.parse(attempt.ended_at)
    : ["queued", "running"].includes(attempt.state) ? window.end : null;
  const bars: Array<{ state: string; left: number; width: number }> = [];
  function span(state: string, from: number, to: number | null) {
    if (to === null || !(from >= window.start && to > from && to <= window.end)) return;
    bars.push({
      state,
      left: (from - window.start) * 100 / (window.end - window.start),
      width: (to - from) * 100 / (window.end - window.start),
    });
  }
  if (start !== null || attempt.state === "queued" || attempt.state === "cancelled") span("queued", queued, start ?? end);
  if (start !== null) span(attempt.state, start, end);
  return bars;
}

function parseTimestampMs(value: string | null | undefined): number | null {
  if (!value) return null;
  const ms = Date.parse(value);
  return Number.isFinite(ms) ? ms : null;
}

/** Concise duration text that distinguishes measured 0 sec from missing timestamps. */
export function formatTimelineDuration(ms: number): string {
  const clamped = Number.isFinite(ms) ? Math.max(0, ms) : 0;
  if (clamped === 0) return "0 sec";
  if (clamped < 1000) return "<1 sec";
  const totalSeconds = Math.round(clamped / 1000);
  if (totalSeconds < 60) return `${totalSeconds} sec`;
  const totalMinutes = Math.floor(totalSeconds / 60);
  const seconds = totalSeconds % 60;
  if (totalMinutes < 60) return seconds === 0 ? `${totalMinutes} min` : `${totalMinutes} min ${seconds} sec`;
  const hours = Math.floor(totalMinutes / 60);
  const minutes = totalMinutes % 60;
  return minutes === 0 ? `${hours} hr` : `${hours} hr ${minutes} min`;
}

export interface AttemptDurationReading {
  queueMs: number | null;
  workMs: number | null;
  queueOngoing: boolean;
  workOngoing: boolean;
  workExpected: boolean;
}

export function attemptDurations(
  attempt: CrewGoalAttempt,
  windowEnd: number | null,
  options?: { live?: boolean; isLatest?: boolean },
): AttemptDurationReading {
  const live = options?.live ?? true;
  const isLatest = options?.isLatest ?? true;
  const queued = parseTimestampMs(attempt.queued_at);
  const start = parseTimestampMs(attempt.started_at);
  const end = parseTimestampMs(attempt.ended_at);
  const superseded = parseTimestampMs(attempt.superseded_at);
  const canBeOngoing = live && isLatest && !attempt.superseded_at;
  const queueOpen = start === null && end === null && attempt.state === "queued";
  const queueOngoing = queueOpen && canBeOngoing;
  const workOngoing = start !== null && end === null && canBeOngoing && (attempt.state === "running" || attempt.state === "recovering");
  const queueEnd = start ?? end ?? (queueOpen ? (superseded ?? windowEnd) : null);
  const queueMs = queued !== null && queueEnd !== null && queueEnd >= queued ? queueEnd - queued : null;
  const workExpected = start !== null || !["queued", "cancelled"].includes(attempt.state);
  const workEnd = end ?? (workOngoing ? windowEnd : null);
  const workMs = start !== null && workEnd !== null && workEnd >= start ? workEnd - start : null;
  return { queueMs, workMs, queueOngoing, workOngoing, workExpected };
}

function formatAttemptTimeline(
  attempt: CrewGoalAttempt,
  windowEnd: number | null,
  multi: boolean,
  options: { live: boolean; isLatest: boolean },
): string {
  const { queueMs, workMs, queueOngoing, workOngoing, workExpected } = attemptDurations(attempt, windowEnd, options);
  const queueSuffix = queueOngoing ? " (ongoing)" : attempt.superseded_at && !workExpected ? " (Outdated)" : "";
  const queueText = queueMs !== null
    ? `Queued ${formatTimelineDuration(queueMs)}${queueSuffix}`
    : null;
  let workText: string | null = null;
  if (workExpected) {
    if (workMs !== null) {
      const dur = formatTimelineDuration(workMs);
      if (workOngoing) workText = `Running ${dur} (ongoing)`;
      else if (attempt.state === "failed") workText = `Failed after ${dur}`;
      else if (attempt.state === "interrupted") workText = `Interrupted after ${dur}`;
      else if (attempt.state === "cancelled") workText = `Cancelled after ${dur}`;
      else if (attempt.state === "succeeded" || attempt.state === "completed") {
        workText = `Worked ${dur}${attempt.superseded_at ? " (Outdated)" : ""}`;
      } else {
        workText = `Elapsed ${dur}${attempt.superseded_at ? " (Outdated)" : ""}`;
      }
    } else if (queueText) {
      const stateSuffix = attempt.state === "failed" ? " (Failed)"
        : attempt.state === "interrupted" ? " (Interrupted)"
        : attempt.state === "cancelled" ? " (Cancelled)"
        : attempt.superseded_at ? " (Outdated)"
        : "";
      workText = `Work timing unavailable${stateSuffix}`;
    }
  } else if (attempt.state === "cancelled" && queueText) {
    workText = "Cancelled";
  }
  if (!queueText && !workText) return "Timing unavailable";
  const parts: string[] = [queueText ?? "Queue timing unavailable"];
  if (workText) parts.push(workText);
  return parts.join(multi ? ", " : " · ");
}

/** Accessible queue and work duration summary across every recorded attempt of a timeline row. */
export function rowTimelineSummary(
  attempts: readonly CrewGoalAttempt[],
  windowEnd: number | null,
  live = true,
): string {
  if (attempts.length === 0) return "";
  if (attempts.length === 1) return formatAttemptTimeline(attempts[0]!, windowEnd, false, { live, isLatest: true });
  return attempts
    .map((attempt, index) => `Attempt ${index + 1}: ${formatAttemptTimeline(attempt, windowEnd, true, { live, isLatest: index === attempts.length - 1 })}`)
    .join(" · ");
}
