// QA mock fixtures for the generic crew threads: curated tasks for the QA threads, a small
// generic board for the rest, with workers, jobs, notices, context and deliverables.
import type { SessionAttempt } from "../../src/generated/SessionAttempt.ts";
import type { SessionCheckpoint } from "../../src/generated/SessionCheckpoint.ts";
import type { SessionJob } from "../../src/generated/SessionJob.ts";
import type { SessionDeliverable } from "../../src/generated/SessionDeliverable.ts";
import type { SessionNotice } from "../../src/generated/SessionNotice.ts";
import type { SessionPlanItem } from "../../src/generated/SessionPlanItem.ts";
import type { SessionTask } from "../../src/generated/SessionTask.ts";
import type { SessionWorker } from "../../src/generated/SessionWorker.ts";
import type { Thread } from "../../src/generated/Thread.ts";
import type { ThreadSessionView } from "../../src/generated/ThreadSessionView.ts";
import {
  MONITORING_BLOCK_BYTES, MONITORING_BLOCK_DIGEST, MONITORING_DELIVERY_NOTE,
  MONITORING_RECORD_NOTE, MONITORING_SAMPLE_AT, monitoringSampleEntries,
} from "./monitoring.ts";
import {
  DIGEST_A, DIGEST_B, DIGEST_C, DIGEST_D, DIGEST_E, DIGEST_F, REV,
  PLAN_RESTORE_AWAITING, PLAN_RESTORE_RESTORED, PLAN_RESTORE_UNAVAILABLE,
  PLAN_E_CONTEXT, PLAN_E_EMPTY_CONTEXT, SKILL_INVENTORY_SAMPLE, baseEnvironment, big, deliveryJob, iso, threadContext,
  type CrewSessionMockContext,
} from "./sessionViewShared.ts";
export { PLAN_RESTORE_DIGEST, PLAN_RESTORE_NOTE, planRestoreWorkerLog } from "./sessionViewShared.ts";

// Round-21 S10/S4 wire mirrors until W10's generated SessionDurableProgress/SessionStats land on
// the stacked branch (W10 owns the generated types; these mock fixtures mirror the final fields).
type MockProgress = {
  at: string; source: string; state: string | null; attempts: number | null; last_event_at: string | null;
  summary: string | null; checkpoint: { state: string; requested_at: string; acknowledged_at?: string | null; acknowledged_by?: string | null } | null;
  reason: string | null; unknown_writes: boolean | null;
};
type MockStats = {
  turns: number | null; steps_completed: number | null; cache_hit_percent: number | null; cache_read_tokens: number | null;
  cache_write_tokens: number | null; tokens_per_second: number | null; effective_model: string | null; effective_effort: string | null;
  measured_zero: boolean; unknown: boolean;
};
type MockWorker = SessionWorker & { progress?: MockProgress; stats?: MockStats };
type MockTask = SessionTask & { progress?: MockProgress };

// ---------------------------------------------------------------------------------------------
// Generic threads (crew, crew-goals, default): curated tasks for the QA threads, a small generic
// board for the rest, with workers, jobs, notices, context and deliverables.
// ---------------------------------------------------------------------------------------------

interface SeedAttempt {
  taskId: string;
  state: "running" | "succeeded" | "failed" | "interrupted";
  startedMin: number;
  endedMin?: number | null;
  evidence?: string | null;
  writerHead?: string | null;
  superseded?: boolean;
  workerThreadId?: string;
}

interface TaskSeed {
  id: string;
  title: string;
  kind: "work" | "check" | "review";
  state: "in_progress" | "completed" | "blocked" | "pending" | "needs_person";
  depends_on?: string[];
  checks?: string[];
  scope?: string[];
  brief?: string;
  /** Explicit task verification; defaults to pending (or unknown for a blocked check). */
  verification?: string;
  planned_role?: string;
  task_revision?: string;
  /** Explicit claim/attempt history (current non-superseded attempt plus superseded history). */
  attempts?: SeedAttempt[];
}

function taskSeeds(thread: Thread, crashLoop = false): TaskSeed[] {
  switch (thread.id) {
    case "t-approval":
      return [
        { id: "approval-timeout", title: "Add approval timeout handling to the run owner", kind: "work", state: "in_progress",
          brief: "Carry the approval timeout through the run owner and stop waiting when it expires.",
          scope: ["src/features/approvals/timeout.ts"] },
        { id: "approval-tests", title: "Check approval timeout and cancellation paths", kind: "check", state: "blocked",
          depends_on: ["approval-timeout"], checks: ["cargo test -p orbyn-core approval"] },
        { id: "approval-review", title: "Review approval timeout changes", kind: "review", state: "blocked",
          depends_on: ["approval-timeout", "approval-tests"] },
      ];
    case "t-done":
      // Z4 replay fixture: 8 shared tasks (2 complete, 1 in progress with a current claim + superseded
      // history, 1 Ready, 4 blocked). The 10-step Chief plan and 8-item worker list stay separate.
      return [
        { id: "resume-trace", title: "Trace how the event log resumes after reload", kind: "work", state: "completed",
          verification: "unknown",
          brief: "Find where replay resumes and document the boundary.",
          scope: ["docs/event-log-resume.md", "src/features/eventLog/resume.ts"],
          planned_role: "builder", task_revision: "rev-1",
          attempts: [{ taskId: "resume-trace-1", state: "succeeded", startedMin: 24, endedMin: 9, evidence: "Audit trace recorded", writerHead: REV }] },
        { id: "event-log-fixtures", title: "Check the replay fixtures", kind: "work", state: "completed",
          verification: "verified",
          brief: "Confirm the recorded replay fixtures cover the resume boundary.",
          scope: ["fixtures/event-log/**"],
          planned_role: "builder", task_revision: "rev-2",
          attempts: [{ taskId: "event-log-fixtures-1", state: "succeeded", startedMin: 30, endedMin: 20, evidence: "npm test -- event-log: 4 passed", writerHead: REV }] },
        { id: "trace-replay", title: "Trace replay from the last recorded event", kind: "work", state: "in_progress",
          brief: "Trace replay from the last recorded event; a replayed claim keeps one current attempt and earlier attempts stay as history.",
          scope: ["src/features/eventLog/replay.ts"],
          planned_role: "builder", task_revision: "rev-3",
          attempts: [
            { taskId: "trace-replay-0", state: "failed", startedMin: 22, endedMin: 16, superseded: true },
            { taskId: "trace-replay-1", state: "running", startedMin: 12, endedMin: null, writerHead: REV },
          ] },
        { id: "resume-report", title: "Report the resume behaviour", kind: "work", state: "pending",
          brief: "Write down where replay resumes and what the boundary guarantees.",
          scope: ["docs/event-log-resume.md", "src/features/eventLog/resume.ts"],
          checks: ["npm test -- event-log"],
          planned_role: "builder", task_revision: "rev-4" },
        { id: "resume-check", title: "Verify replay continues from the last event", kind: "check", state: "blocked",
          depends_on: ["resume-report"], checks: ["npm test -- event-log"], planned_role: "tester", task_revision: "rev-5" },
        { id: "event-log-boundary", title: "Add the replay boundary check", kind: "check", state: "blocked",
          depends_on: ["trace-replay"], checks: ["npm test -- event-log"], planned_role: "tester", task_revision: "rev-6" },
        { id: "event-log-review", title: "Review the replay boundary", kind: "review", state: "blocked",
          depends_on: ["event-log-boundary"], planned_role: "reviewer", task_revision: "rev-7" },
        { id: "event-log-limits", title: "Document the resume limits", kind: "work", state: "blocked",
          depends_on: ["trace-replay"], planned_role: "builder", task_revision: "rev-8" },
      ];
    case "t-interrupted":
      if (crashLoop) {
        // W3 crash-loop held state: after a second interruption the task is held needs_person;
        // no automatic resume, the same attempt needs an explicit lead/Chief resume.
        return [
          { id: "inspect-crash", title: "Inspect the crash and the last recorded audit row", kind: "work", state: "needs_person",
            verification: "unknown",
            brief: "Record what the interrupted run left behind and where the audit gap starts. Automatic resume paused after two interruptions; resume is manual.",
            scope: ["docs/crash-review.md"], planned_role: "builder", task_revision: "rev-1",
            attempts: [{ taskId: "inspect-crash-1", state: "interrupted", startedMin: 42, endedMin: 34, evidence: "12 of 20 audit rows written", workerThreadId: "w-inspect-crash-1" }] },
          { id: "verify-audit", title: "Verify the audit rows", kind: "check", state: "blocked",
            depends_on: ["inspect-crash"], checks: ["npm test -- audit"], planned_role: "tester", task_revision: "rev-2" },
        ];
      }
      return [
        { id: "inspect-crash", title: "Inspect the crash and the last recorded audit row", kind: "work", state: "completed",
          verification: "unknown",
          brief: "Record what the interrupted run left behind and where the audit gap starts.",
          scope: ["docs/crash-review.md"] },
        { id: "backfill-audit", title: "Backfill the missing audit rows", kind: "work", state: "pending",
          brief: "Add new append-only audit rows that name the gap.",
          scope: ["src/features/audit/backfill.ts"] },
        { id: "verify-audit", title: "Verify the audit rows", kind: "check", state: "blocked",
          depends_on: ["backfill-audit"], checks: ["npm test -- audit"] },
      ];
    case "t-tools":
      return [
        { id: "tool-states", title: "Map recorded tool-call states", kind: "work", state: "completed",
          brief: "Record each tool call's start, result and failure state.",
          scope: ["docs/tool-call-states.md"] },
        { id: "tool-states-check", title: "Verify tool-call failures and denials", kind: "check", state: "blocked",
          depends_on: ["tool-states"], checks: ["npm test -- tool-calls"] },
      ];
    case "t-tools-live":
      return [
        { id: "tool-live", title: "Watch the live tool-call stream", kind: "work", state: "in_progress",
          brief: "Keep the running tool calls visible while the turn is live.",
          scope: ["src/features/toolCalls/live.ts"] },
        { id: "tool-live-review", title: "Review the running tool calls", kind: "review", state: "blocked",
          depends_on: ["tool-live"] },
      ];
    default:
      return [
        { id: "work-" + thread.id, title: "Make the change: " + thread.title, kind: "work", state: "in_progress",
          brief: "Make the smallest change that satisfies: " + thread.title,
          scope: ["src/features/" + thread.id.replace(/[^a-z0-9-]/gi, "") + "/change.ts"] },
        { id: "check-" + thread.id, title: "Verify: " + thread.title, kind: "check", state: "blocked",
          depends_on: ["work-" + thread.id], checks: ["npm test"] },
      ];
  }
}

export function genericView(thread: Thread, ctx: CrewSessionMockContext): ThreadSessionView {
  const now = ctx.now;
  const crashLoop = ctx.scenario === "crew-crash-loop" && thread.id === "t-interrupted";
  const seeds = taskSeeds(thread, crashLoop);
  const completed = new Set(seeds.filter((seed) => seed.state === "completed").map((seed) => seed.id));
  const blockedByOf = (seed: TaskSeed) => (seed.depends_on ?? []).filter((dep) => !completed.has(dep));
  const taskIdOfAttempt = (taskId: string) => taskId + "-1";
  const workerThreadOf = (taskId: string) => "w-" + taskIdOfAttempt(taskId);

  const sharedTasks: MockTask[] = seeds.map((seed, index) => {
    const blocked = blockedByOf(seed);
    const state = blocked.length > 0 ? "blocked" : seed.state;
    const hasAttempt = seed.attempts ? seed.attempts.length > 0 : seed.state === "in_progress" || seed.state === "completed";
    const running = seed.attempts
      ? seed.attempts.some((attempt) => attempt.state === "running" && !attempt.superseded)
      : seed.state === "in_progress";
    const attemptSeeds: SeedAttempt[] = seed.attempts ?? (hasAttempt ? [{
      taskId: taskIdOfAttempt(seed.id), state: running ? "running" : "succeeded",
      startedMin: running ? 12 : 24, endedMin: running ? null : 9, writerHead: running ? null : REV,
    }] : []);
    const attempts: SessionAttempt[] = attemptSeeds.map((attempt) => ({
      task_id: attempt.taskId,
      bot_id: "build",
      bot_name: "Builder",
      state: attempt.state,
      worker_thread_id: attempt.workerThreadId ?? ("w-" + attempt.taskId),
      started_at: iso(now, attempt.startedMin),
      ended_at: attempt.endedMin === undefined || attempt.endedMin === null ? null : iso(now, attempt.endedMin),
      evidence: attempt.evidence ?? null,
      superseded: attempt.superseded === true,
      writer_head: attempt.writerHead ?? null,
    }));
    const currentAttempt = [...attemptSeeds].reverse().find((attempt) => !attempt.superseded) ?? null;
    return {
      id: seed.id,
      title: seed.title,
      kind: seed.kind,
      state,
      depends_on: [...(seed.depends_on ?? [])],
      blocked_by: blocked,
      owner_bot_id: currentAttempt ? "build" : null,
      owner_bot_name: currentAttempt ? "Builder" : null,
      verification: seed.verification ?? (seed.state === "completed" ? "pending" : seed.kind === "check" && state === "blocked" ? "unknown" : "pending"),
      brief: seed.brief ?? null,
      write_scope: seed.scope ?? [],
      planned_role: seed.planned_role ?? (seed.kind === "check" ? "tester" : seed.kind === "review" ? "reviewer" : "builder"),
      planned_owner: null,
      task_revision: seed.task_revision ?? "rev-" + (index + 1),
      candidate_revision: currentAttempt?.writerHead ?? (hasAttempt ? REV : null),
      acceptance_checks: seed.checks ?? [],
      attempts,
    };
  });

  // Round-21 S10: the crash-loop held task carries the durable progress recorded in its restart audit row.
  if (crashLoop) {
    const heldTask = sharedTasks.find((task) => task.id === "inspect-crash");
    if (heldTask) {
      heldTask.progress = {
        at: iso(now, 8), source: "crew.task.restart_stopped", state: "needs_person", attempts: 2,
        last_event_at: iso(now, 8), summary: "12 of 20 audit rows written", checkpoint: null, reason: "already_resumed", unknown_writes: null,
      };
    }
  }

  const runningSeed = seeds.find((seed) => seed.state === "in_progress") ?? null;
  const runningTask = runningSeed ? sharedTasks.find((task) => task.id === runningSeed.id) ?? null : null;
  const runningAttempt = runningTask?.attempts.find((attempt) => !attempt.superseded && attempt.state === "running") ?? null;
  const completedTask = sharedTasks.find((task) => task.state === "completed") ?? null;
  const completedAttempt = completedTask?.attempts.find((attempt) => !attempt.superseded) ?? null;
  // Worker-local to-dos: U2's own 8-item checklist for t-done (2 complete, 1 in progress, 5 pending
  // on the running worker; 3 complete, 5 pending on the completed worker), not the board.
  const eventLogPlan = (completed: number): SessionPlanItem[] => [
    "Read the event-log resume path",
    "Check the replay fixtures",
    "Trace replay from the last recorded event",
    "Add the replay boundary check",
    "Verify replay from the last event",
    "Review the replay boundary",
    "Document the resume limits",
    "Run the event-log check",
  ].map((text, at) => ({ text, status: at < completed ? "completed" : at === completed ? "in_progress" : "pending" }));
  const eventLogCompletedPlan: SessionPlanItem[] = eventLogPlan(3).map((item, at) => ({ ...item, status: at < 3 ? "completed" : "pending" }));
  const completedPlan: SessionPlanItem[] = completedTask?.id === "resume-trace"
    ? eventLogCompletedPlan
    : completedTask?.id === "inspect-crash"
      ? [
        { text: "Inspect the crash and the last recorded audit row", status: "completed" },
        { text: "Backfill the missing audit rows", status: "pending" },
        { text: "Verify the audit rows", status: "pending" },
      ]
      : [];

  const checkpointRequested: SessionCheckpoint = {
    state: "requested", requested_at: iso(now, 6), episode: "possible_stall",
    note: "Share what changed so far; no need to stop.",
  };
  const checkpointAcknowledged: SessionCheckpoint = {
    state: "acknowledged", requested_at: iso(now, 14), episode: "stuck_quiet",
    acknowledged_at: iso(now, 11), acknowledged_by: "progress",
  };
  const workerPlan: SessionPlanItem[] = [
    { text: "Read the current implementation", status: "completed" },
    { text: "Make the smallest change", status: "in_progress" },
    { text: "Run the project check", status: "pending" },
  ];
  const runningPlan: SessionPlanItem[] = thread.id === "t-done" && runningTask?.id === "trace-replay" ? eventLogPlan(2) : workerPlan;
  const rawWorkers: MockWorker[] = [];
  if (runningAttempt && runningTask) {
    const checkpoint = thread.id === "t-approval" ? checkpointAcknowledged : thread.id === "t-tools-live" ? checkpointRequested : undefined;
    const planEContext = ctx.scenario === "crew-plan-e" ? (thread.id === "t-done" ? PLAN_E_CONTEXT : thread.id === "t-approval" ? PLAN_E_EMPTY_CONTEXT : null) : null;
    rawWorkers.push({
      worker_thread_id: runningAttempt.worker_thread_id ?? workerThreadOf(runningTask.id),
      task_id: runningAttempt.task_id,
      bot_id: "build",
      bot_name: "Builder",
      role: "builder",
      group: "running",
      status_label: "Working",
      last_activity_at: iso(now, 1),
      queue_depth: 0,
      context_percent: 46,
      cumulative_tokens: big(920000),
      mode: "supervised",
      source: "goal",
      attempt_id: runningAttempt.task_id,
      attempt_number: 1,
      elapsed_secs: big(720),
      plan: runningPlan,
      plan_revision: 2,
      plan_updated_at: iso(now, 1),
      last_known_at: iso(now, 1),
      verified_result: null,
      candidate_revision: null,
      ...(checkpoint ? { checkpoint } : {}),
      ...(thread.id === "t-done" ? { plan_recovery: PLAN_RESTORE_RESTORED } : {}),
      // Round-21 S10/S4 present fixture on crew-goals t-done (running Builder): recorded progress + stats.
      ...(thread.id === "t-done" ? {
        progress: {
          at: iso(now, 1), source: "crew.task.resumed", state: "running", attempts: 1, last_event_at: iso(now, 1),
          summary: "Event-log replay fixtures pass; the resume boundary is recorded", checkpoint: null, reason: null, unknown_writes: null,
        },
        stats: {
          turns: 6, steps_completed: 4, cache_hit_percent: 85.87, cache_read_tokens: 1000, cache_write_tokens: 100,
          tokens_per_second: 65, effective_model: "claude-sonnet-4.5", effective_effort: "medium", measured_zero: false, unknown: false,
        },
      } : {}),
      ...(planEContext ? { context: planEContext } : {}),
    });
  }
  if (completedAttempt && completedTask) {
    rawWorkers.push({
      worker_thread_id: completedAttempt.worker_thread_id ?? workerThreadOf(completedTask.id),
      task_id: completedAttempt.task_id,
      bot_id: "build",
      bot_name: "Builder",
      role: "builder",
      group: "settled",
      status_label: "Done",
      last_activity_at: iso(now, 9),
      queue_depth: 0,
      context_percent: null,
      cumulative_tokens: big(640000),
      mode: "supervised",
      source: "goal",
      attempt_id: completedAttempt.task_id,
      attempt_number: 1,
      elapsed_secs: big(900),
      plan: completedPlan,
      plan_revision: completedPlan.length > 0 ? 2 : null,
      plan_updated_at: completedPlan.length > 0 ? iso(now, 1) : null,
      last_known_at: iso(now, 9),
      verified_result: completedTask.verification === "verified" ? true : completedTask.verification === "unknown" ? false : null,
      candidate_revision: REV,
      ...(thread.id === "t-done" ? { plan_recovery: PLAN_RESTORE_AWAITING } : thread.id === "t-interrupted" ? { plan_recovery: PLAN_RESTORE_UNAVAILABLE } : {}),
    });
  }
  // A waiting Reviewer row on the main threads, when the board has a reviewer step.
  const reviewTask = sharedTasks.find((task) => task.kind === "review" || task.kind === "check");
  if (reviewTask && thread.id !== "t-failed" && !crashLoop) {
    rawWorkers.push({
      worker_thread_id: "w-" + reviewTask.id,
      task_id: reviewTask.id,
      bot_id: "review",
      bot_name: "Reviewer",
      role: "reviewer",
      group: "waiting",
      status_label: "Waiting for Builder",
      last_activity_at: iso(now, 8),
      queue_depth: 1,
      context_percent: null,
      cumulative_tokens: null,
      mode: "supervised",
      source: "channel",
      attempt_id: reviewTask.id,
      attempt_number: 1,
      elapsed_secs: null,
      plan: [],
      last_known_at: iso(now, 8),
      verified_result: null,
      candidate_revision: null,
    });
  }
  if (crashLoop) {
    rawWorkers.push({
      worker_thread_id: "w-inspect-crash-1",
      task_id: "inspect-crash-1",
      bot_id: "build",
      bot_name: "Builder",
      role: "builder",
      group: "attention",
      status_label: "Needs person · automatic resume paused",
      last_activity_at: iso(now, 8),
      queue_depth: 0,
      context_percent: 46,
      cumulative_tokens: big(512000),
      mode: "supervised",
      source: "goal",
      attempt_id: "inspect-crash-1",
      attempt_number: 2,
      elapsed_secs: big(480),
      plan: [
        { text: "Inspect the crash and the last recorded audit row", status: "completed" },
        { text: "Backfill the missing audit rows", status: "running" },
        { text: "Verify the audit rows", status: "pending" },
        { text: "Report the held state", status: "pending" },
      ],
      plan_revision: 2,
      plan_updated_at: iso(now, 1),
      last_known_at: iso(now, 8),
      verified_result: false,
      candidate_revision: null,
      // Round-21 S10: held Builder carries the durable progress recorded in the restart audit row.
      progress: {
        at: iso(now, 8), source: "crew.task.restart_stopped", state: "needs_person", attempts: 2,
        last_event_at: iso(now, 8), summary: "12 of 20 audit rows written", checkpoint: null, reason: "already_resumed", unknown_writes: null,
      },
    });
  }

  const noticeList: SessionNotice[] = [];
  if (thread.id === "t-approval" && runningAttempt && runningTask) {
    noticeList.push({
      code: "checkpoint_acknowledged", tone: "neutral", reason: "Checkpoint acknowledged. Work continues.",
      task_id: runningTask.id, attempt_id: runningAttempt.task_id, bot_id: "build",
      worker_thread_id: runningAttempt.worker_thread_id ?? workerThreadOf(runningTask.id),
      checkpoint: checkpointAcknowledged,
    });
  }
  if (thread.id === "t-tools-live" && runningAttempt && runningTask) {
    noticeList.push({
      code: "checkpoint_requested", tone: "warning",
      reason: "Checkpoint requested; no answer yet. Work continues and was not cancelled.",
      task_id: runningTask.id, attempt_id: runningAttempt.task_id, bot_id: "build",
      worker_thread_id: runningAttempt.worker_thread_id ?? workerThreadOf(runningTask.id),
      checkpoint: checkpointRequested,
    });
  }
  if (thread.id === "t-done") {
    // F5 sequence on one QA thread: lost -> requested (held on the completed worker) -> restored (running worker).
    noticeList.push({
      code: "worker_plan_lost", tone: "warning",
      reason: "Builder's plan did not reappear after compaction (5 unfinished). Ask the worker to call crew_restore_plan once before dependent writes; only its own recorded pre-compaction plan can be restored.",
      task_id: "resume-trace", attempt_id: "resume-trace-1", bot_id: "build", worker_thread_id: "w-resume-trace-1",
    });
    noticeList.push({
      code: "worker_plan_restore_requested", tone: "neutral",
      reason: "Builder's own pre-compaction plan restore was requested; it is applied once at the start of the next run. No other worker's plan or the Chief's checklist is used.",
      task_id: "resume-trace", attempt_id: "resume-trace-1", bot_id: "build", worker_thread_id: "w-resume-trace-1",
    });
    noticeList.push({
      code: "worker_plan_restored", tone: "neutral",
      reason: "Builder's own pre-compaction plan was restored once at the start of its run (8 items, 5 unfinished). Nothing was invented.",
      task_id: "trace-replay", attempt_id: "trace-replay-1", bot_id: "build", worker_thread_id: "w-trace-replay-1",
    });
  }
  if (thread.id === "t-interrupted" && !crashLoop) {
    noticeList.push({
      code: "worker_plan_lost", tone: "warning",
      reason: "Builder's plan did not reappear after compaction (2 unfinished). Ask the worker to call crew_restore_plan once before dependent writes; only its own recorded pre-compaction plan can be restored.",
      task_id: "inspect-crash", attempt_id: "inspect-crash-1", bot_id: "build", worker_thread_id: "w-inspect-crash-1",
    });
    noticeList.push({
      code: "worker_plan_unavailable", tone: "warning",
      reason: "Builder's plan cannot be restored: no pre-compaction plan snapshot is recorded. Nothing is invented and the Chief's checklist is not substituted.",
      task_id: "inspect-crash", attempt_id: "inspect-crash-1", bot_id: "build", worker_thread_id: "w-inspect-crash-1",
    });
  }
  if (completedTask && completedAttempt) {
    noticeList.push(completedTask.verification === "unknown" ? {
      code: "verification_unknown", tone: "warning",
      reason: "No check result was recorded for the current candidate.",
      task_id: completedTask.id, attempt_id: completedAttempt.task_id, bot_id: "build",
      worker_thread_id: completedAttempt.worker_thread_id ?? workerThreadOf(completedTask.id),
    } : {
      code: "verification_pending", tone: "warning", reason: "Checklist complete · Verification pending.",
      task_id: completedTask.id, attempt_id: completedAttempt.task_id, bot_id: "build",
      worker_thread_id: completedAttempt.worker_thread_id ?? workerThreadOf(completedTask.id),
    });
  }

  const jobs: SessionJob[] = (() => {
    switch (thread.id) {
      case "t-approval":
        return [
          deliveryJob(now, "job-approval-test", "cargo test -p orbyn-core approval", "running", runningAttempt?.worker_thread_id ?? null, 2, {
            output_tail: "running 3 approval tests\n",
          }),
          deliveryJob(now, "job-approval-lint", "npm run lint", "finished", null, 7, {
            output_tail: "eslint clean\n",
          }),
        ];
      case "t-tools-live":
        return [
          deliveryJob(now, "job-tools-test", "npm test -- tool-calls", "running", runningAttempt?.worker_thread_id ?? null, 1, {
            output_tail: "running tool-call checks\n",
          }),
          deliveryJob(now, "job-tools-lint", "npm run lint", "finished", null, 6, {
            output_tail: "eslint clean\n",
          }),
        ];
      case "t-done":
        return [
          deliveryJob(now, "job-done-typecheck", "npm run typecheck", "running", null, 2, {
            output_tail: "tsc --noEmit\nchecking…\n",
          }),
          deliveryJob(now, "job-done-test", "npm test -- event-log", "finished", completedAttempt?.worker_thread_id ?? null, 8, {
            output_tail: "4 passed (4)\n",
          }),
        ];
      case "t-tools":
        return [
          deliveryJob(now, "job-tools-test", "npm test -- tool-calls", "finished", null, 9, {
            output_tail: "6 passed (6)\n",
          }),
        ];
      default:
        return [
          deliveryJob(now, "job-" + thread.id + "-test", "npm test", "finished", null, 10, {
            output_tail: "passed\n",
          }),
        ];
    }
  })();

  const deliverables: SessionDeliverable[] = (() => {
    const row = (input: Omit<SessionDeliverable, "size" | "selected_at"> & { size: number; selected_at: string }): SessionDeliverable => ({
      ...input, size: big(input.size),
      ...(input.current_size !== undefined && input.current_size !== null ? { current_size: big(Number(input.current_size)) } : {}),
    });
    switch (thread.id) {
      case "t-done":
        return [
          row({
            path: "docs/event-log-resume.md", task_id: "resume-trace", attempt_id: "resume-trace-1",
            producing_bot_id: "build", producing_bot_name: "Builder", revision: REV, digest: DIGEST_A, size: 1840,
            state: "presented", evidence: null, selected_by: "person", selected_at: iso(now, 8), last_seen_at: null,
          }),
          row({
            path: "src/features/eventLog/resume.ts", task_id: "resume-trace", attempt_id: "resume-trace-1",
            producing_bot_id: "build", producing_bot_name: "Builder", revision: REV, digest: DIGEST_B, size: 2260,
            state: "changed", current_digest: DIGEST_C, current_size: big(2410), selected_by: "chief", selected_at: iso(now, 5), last_seen_at: null,
          }),
        ];
      case "t-approval":
        return [
          row({
            path: "src/features/approvals/timeout.ts", task_id: "approval-timeout", attempt_id: "approval-timeout-1",
            producing_bot_id: "build", producing_bot_name: "Builder", revision: REV, digest: DIGEST_C, size: 3120,
            state: "presented", evidence: null, selected_by: "person", selected_at: iso(now, 6), last_seen_at: null,
          }),
          row({
            path: "docs/approval-timeout.md", task_id: "approval-timeout", attempt_id: "approval-timeout-1",
            producing_bot_id: "build", producing_bot_name: "Builder", revision: REV, digest: DIGEST_D, size: 940,
            state: "changed", current_digest: DIGEST_E, current_size: big(1010),
            selected_by: "person", selected_at: iso(now, 5), last_seen_at: null,
          }),
        ];
      case "t-tools":
        return [
          row({
            path: "docs/tool-call-states.md", task_id: "tool-states", attempt_id: "tool-states-1",
            producing_bot_id: "build", producing_bot_name: "Builder", revision: REV, digest: DIGEST_F, size: 1280,
            state: "presented", evidence: null, selected_by: "person", selected_at: iso(now, 7), last_seen_at: null,
          }),
        ];
      default:
        return [];
    }
  })();

  // Round-16 sample: W5's Chief monitoring delivery/clear record is exposed on the session view
  // for the Chief thread t-done in crew/crew-goals (matching the mock crew.monitoring event).
  const monitoringOn = thread.id === "t-done" && (ctx.scenario === "crew" || ctx.scenario === "crew-goals");
  const { delivered: monitoringDelivered, cleared: monitoringCleared } = monitoringOn
    ? monitoringSampleEntries(MONITORING_SAMPLE_AT)
    : { delivered: [], cleared: [] };
  const context = threadContext(thread, now, null);
  if (monitoringOn) {
    context.sources = [
      {
        kind: "monitoring", name: "chief_monitoring_notices", origin: "orbyn",
        version: MONITORING_BLOCK_DIGEST, bytes: big(MONITORING_BLOCK_BYTES), count: big(monitoringDelivered.length),
        evidence: "included_by_orbyn", included: true, note: MONITORING_DELIVERY_NOTE,
      },
      ...(context.sources ?? []),
    ];
  }
  const skillInventoryOn = thread.id === "t-done" && ctx.scenario === "crew-plan-e";
  // Round-21 S4: selected-thread stats on t-done (present) and t-interrupted (unknown usage, recorded selection).
  const threadStats: MockStats | undefined = thread.id === "t-done"
    ? { turns: 6, steps_completed: 4, cache_hit_percent: 85.87, cache_read_tokens: 1000, cache_write_tokens: 100, tokens_per_second: 65, effective_model: "claude-sonnet-4.5", effective_effort: "medium", measured_zero: false, unknown: false }
    : thread.id === "t-interrupted"
      ? { turns: null, steps_completed: null, cache_hit_percent: null, cache_read_tokens: null, cache_write_tokens: null, tokens_per_second: null, effective_model: "claude-sonnet-4.5", effective_effort: "medium", measured_zero: false, unknown: true }
      : undefined;
  const view: ThreadSessionView & { stats?: MockStats } = {
    thread_id: thread.id,
    project_id: thread.project_id,
    generated_at: now,
    environment: baseEnvironment(thread, ctx, "active"),
    goal_acceptance: "The change is verified by its checks and existing behaviour stays intact.",
    context,
    deliverables,
    workers: rawWorkers,
    shared_tasks: sharedTasks,
    background_jobs: jobs,
    notices: noticeList,
    ...(threadStats ? { stats: threadStats } : {}),
    ...(skillInventoryOn ? { skill_inventory: SKILL_INVENTORY_SAMPLE } : {}),
    ...(monitoringOn ? {
      monitoring: [{
        at: MONITORING_SAMPLE_AT,
        delivered: monitoringDelivered.map((entry) => ({ code: entry.code, title: entry.title, reason: entry.reason, observed_at: entry.observed_at })),
        cleared: monitoringCleared.map((entry) => ({ code: entry.code, title: entry.title })),
        active_count: 0,
        no_side_effects: true,
        note: MONITORING_RECORD_NOTE,
      }],
    } : {}),
  };
  return view;
}

