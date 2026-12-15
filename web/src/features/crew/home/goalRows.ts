import type { CrewGoal } from "../../../generated/CrewGoal";
import type { CrewGoalAttempt } from "../../../generated/CrewGoalAttempt";
import type { CrewGoalStep } from "../../../generated/CrewGoalStep";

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

export function goalRows(goal: CrewGoal): GoalRow[] {
  const rows = goal.plan.steps.map((step) => {
    const attempts = goal.attempts.filter((attempt) => attempt.step_id === step.id);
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
    if (latest.state === "running" && latest.bot_id && latest.started_at && Number.isFinite(Date.parse(latest.started_at))) {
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
