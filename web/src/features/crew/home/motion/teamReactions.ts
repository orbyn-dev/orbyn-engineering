import type { CrewGoal } from "../../../../generated/CrewGoal";
import type { DelegatedBotSummary } from "../../../../generated/DelegatedBotSummary";
import type { SessionWorker } from "../../../../generated/SessionWorker";
import {
  botFailureReason,
  botRunningActivity,
  resolveBotFaceState,
  type BotReaction,
  type BotRole,
} from "../../bot-faces";
import { mapWireBotRole } from "./crewWireRoles";

export type BotRead = Record<string, DelegatedBotSummary[]>;
export type TeamReactions = Partial<Record<BotRole, BotReaction>>;

interface VerifiedGoalResult {
  role: "qa" | "reviewer";
  attempt: CrewGoal["attempts"][number];
  key: string;
  candidate: string;
}

/**
 * Verification attempts that passed for the current candidate: check/review attempts that
 * succeeded without being superseded, with no writer still queued or running and no later writer
 * revision. A checklist word like Done alone never qualifies.
 */
function goalVerifiedResults(goal: CrewGoal): VerifiedGoalResult[] {
  const stepKinds = new Map(goal.plan.steps.map((step) => [step.id, step.kind]));
  const writers = goal.attempts.filter((attempt) => stepKinds.get(attempt.step_id) === "work" && !attempt.superseded_at);
  if (writers.some((attempt) => attempt.state === "queued" || attempt.state === "running")) return [];
  const endedAt = (attempt: CrewGoal["attempts"][number]) => {
    const value = attempt.ended_at ?? attempt.queued_at;
    return Date.parse(value) || -Infinity;
  };
  const latestWriterEnd = writers.reduce((latest, attempt) => Math.max(latest, endedAt(attempt)), -Infinity);
  const candidate = writers
    .filter((attempt) => attempt.state === "succeeded" && attempt.writer_head)
    .reduce<CrewGoal["attempts"][number] | undefined>((best, attempt) =>
      !best || endedAt(attempt) >= endedAt(best) ? attempt : best, undefined)?.writer_head ?? goal.baseline_head;
  const results: VerifiedGoalResult[] = [];
  for (const attempt of goal.attempts) {
    const stepKind = stepKinds.get(attempt.step_id);
    if (stepKind !== "check" && stepKind !== "review") continue;
    if (attempt.state !== "succeeded" || attempt.superseded_at) continue;
    if (Number.isFinite(latestWriterEnd) && endedAt(attempt) < latestWriterEnd) continue;
    results.push({
      role: stepKind === "review" ? "reviewer" : "qa",
      attempt,
      key: JSON.stringify([goal.id, attempt.task_id, attempt.step_id, candidate]),
      candidate,
    });
  }
  return results;
}

/**
 * Only transitions observed across consecutive, connected reads can trigger a reaction. Reading
 * and building fire on a verified running tool-call phase, not on every tool event; verified fires
 * from a passing check for the current candidate, never from a checklist word alone.
 */
export function teamReactions(
  previous: BotRead,
  next: BotRead,
  previousGoals: Readonly<Record<string, CrewGoal>> = {},
  nextGoals: Readonly<Record<string, CrewGoal>> = {},
  /** Session-view workers per thread, when the caller has them: stable attempt/approval/failure/candidate ids. */
  sessions: Readonly<Record<string, readonly SessionWorker[]>> = {},
): TeamReactions {
  const reactions: TeamReactions = {};
  const workerOf = (thread: string, botId: string): SessionWorker | undefined =>
    (sessions[thread] ?? []).find((worker) => worker.bot_id === botId);
  for (const [thread, bots] of Object.entries(next)) {
    for (const bot of bots) {
      const before = previous[thread]?.find((entry) => entry.bot_id === bot.bot_id);
      if (!before || before.worker_thread_id !== bot.worker_thread_id) continue;
      const role = mapWireBotRole(bot.role, bot.bot_id);
      const state = resolveBotFaceState(bot);
      const beforeState = resolveBotFaceState(before);
      const task = bot.active_task_id ?? before.active_task_id ?? undefined;
      const worker = workerOf(thread, bot.bot_id);
      const attempt = worker?.attempt_id ?? task ?? bot.worker_thread_id ?? undefined;
      if (state === "failed" && beforeState !== "failed") {
        // W5's stable failure event id replaces the task fallback when the session view reports it.
        const failureId = worker?.failure_event_id ?? null;
        reactions[role] = {
          kind: "failure",
          id: JSON.stringify(["failure", thread, bot.bot_id, failureId ?? task ?? ""]),
          attempt,
          phase: failureId ? "failure" : botFailureReason(bot),
        };
        continue;
      }
      if (state === "waiting" && beforeState !== "waiting") {
        // A pending approval or question id names the wait; the task id stays the fallback.
        const holdId = worker?.approval_id ?? worker?.question_id ?? null;
        reactions[role] = {
          kind: "waiting",
          id: JSON.stringify(["waiting", thread, bot.bot_id, holdId ?? task ?? ""]),
          attempt,
          phase: worker?.question_id ? "question" : "approval",
        };
        continue;
      }
      if (!task) continue;
      if (bot.active_task_id && bot.active_task_id !== before.active_task_id) {
        reactions[role] = {
          kind: "assigned",
          id: JSON.stringify(["assigned", thread, bot.bot_id, worker?.attempt_id ?? bot.active_task_id ?? ""]),
          attempt: worker?.attempt_id ?? bot.active_task_id,
          phase: "assigned",
        };
        continue;
      }
      if (state === "working") {
        const activity = botRunningActivity(bot);
        const beforeActivity = botRunningActivity(before);
        if (activity && (activity !== beforeActivity || beforeState !== "working")) {
          reactions[role] = {
            kind: activity === "read" ? "reading" : "building",
            id: JSON.stringify(["phase", thread, bot.bot_id, worker?.attempt_id ?? ""]),
            attempt,
            phase: activity,
          };
        }
      }
    }
  }
  for (const [thread, goal] of Object.entries(nextGoals)) {
    const before = previousGoals[thread];
    // Initial paint, reconnect and a replaced goal never replay history.
    if (!before || before.id !== goal.id) continue;
    const previousKeys = new Set(goalVerifiedResults(before).map((result) => result.key));
    for (const result of goalVerifiedResults(goal)) {
      if (previousKeys.has(result.key)) continue;
      // The session view's verified result covers its own candidate revision and attempt id.
      const worker = (sessions[thread] ?? []).find((entry) =>
        entry.bot_id === result.attempt.bot_id && (entry.attempt_id ?? entry.task_id) === result.attempt.task_id);
      const verified = worker?.verified_result === true && worker.candidate_revision ? worker : null;
      const candidate = verified?.candidate_revision ?? result.candidate;
      const attemptId = verified?.attempt_id ?? result.attempt.task_id;
      reactions[result.role] = {
        kind: "verified",
        id: JSON.stringify(["verified", thread, goal.id, attemptId, candidate]),
        attempt: attemptId,
        phase: result.attempt.step_id,
        revision: candidate,
      };
    }
  }
  return reactions;
}
