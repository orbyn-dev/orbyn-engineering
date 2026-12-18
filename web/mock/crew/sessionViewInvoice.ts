// QA mock fixtures for t-done under the invoice scenarios: invoice goal tasks, workers, jobs,
// notices (including a pending checkpoint request) and deliverables in all five states.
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
import { invoiceGoal } from "../crewGoal.ts";
import {
  ALT_REV, DIGEST_A, DIGEST_B, DIGEST_C, DIGEST_D, DIGEST_E, DIGEST_F, REV,
  baseEnvironment, big, deliveryJob, iso, roleOfBot, threadContext,
  type CrewSessionMockContext,
} from "./sessionViewShared.ts";

// ---------------------------------------------------------------------------------------------
// t-done under crew-invoice / crew-decisions / invoice-*: the invoice goal's plan, attempts,
// workers, jobs, notices and deliverables (all five deliverable states).
// ---------------------------------------------------------------------------------------------

export function invoiceView(thread: Thread, ctx: CrewSessionMockContext): ThreadSessionView {
  const now = ctx.now;
  const goal = invoiceGoal(Date.parse(now));
  const steps = goal.plan?.steps ?? [];
  const attempts = goal.attempts;
  const attemptsOf = (stepId: string) => attempts.filter((attempt) => attempt.step_id === stepId);
  const rawState = (stepId: string): string => {
    const list = attemptsOf(stepId);
    if (list.some((attempt) => attempt.state === "running")) return "in_progress";
    if (list.some((attempt) => attempt.state === "queued")) return "pending";
    if (list.some((attempt) => attempt.state === "failed")) return "blocked";
    if (list.some((attempt) => attempt.state === "succeeded")) return "completed";
    return "pending";
  };
  const completed = new Set(steps.filter((step) => rawState(step.id) === "completed").map((step) => step.id));
  const blockedByOf = (dependsOn: readonly string[]) => dependsOn.filter((dep) => !completed.has(dep));
  const verificationOf = (stepId: string): string => {
    if (stepId === "csv") return "failed";
    if (stepId === "examples") return "unknown";
    if (stepId === "dates" || stepId === "boundary" || stepId === "docs") return "pending";
    return "not_required";
  };
  const workerFor = (stepId: string) => {
    const list = attemptsOf(stepId);
    return list.find((attempt) => !attempt.superseded_at) ?? list[0];
  };
  const workerThread = (attemptTaskId: string) => "w-" + attemptTaskId;
  const sharedTasks: SessionTask[] = steps.map((step, index) => {
    const list = attemptsOf(step.id);
    const latest = workerFor(step.id);
    const blocked = blockedByOf(step.depends_on ?? []);
    return {
      id: step.id,
      title: step.title,
      kind: step.kind,
      state: blocked.length > 0 ? "blocked" : rawState(step.id),
      depends_on: [...(step.depends_on ?? [])],
      blocked_by: blocked,
      owner_bot_id: latest && rawState(step.id) !== "blocked" ? latest.bot_id : null,
      owner_bot_name: latest && rawState(step.id) !== "blocked" ? latest.bot_name : null,
      verification: verificationOf(step.id),
      brief: latest?.reason ?? null,
      write_scope: step.id === "boundary" ? ["src/features/invoices/exportRange.ts", "web/src/features/invoices/dateRange.ts"]
        : step.id === "dates" ? ["web/src/features/invoices/dateRange.ts"]
        : step.id === "docs" ? ["docs/invoice-date-ranges.md"]
        : step.id === "csv" ? ["fixtures/invoices/ambiguous-row.csv"]
        : [],
      planned_role: step.kind === "check" ? "tester" : step.kind === "review" ? "reviewer" : "builder",
      planned_owner: null,
      task_revision: "rev-" + (index + 1),
      candidate_revision: latest?.writer_head ?? (latest ? REV : null),
      acceptance_checks: step.kind === "check" ? ["npm test -- invoices"] : [],
      attempts: list.map((attempt): SessionAttempt => ({
        task_id: attempt.task_id,
        bot_id: attempt.bot_id,
        bot_name: attempt.bot_name,
        state: attempt.state,
        worker_thread_id: workerThread(attempt.task_id),
        started_at: attempt.started_at ?? null,
        ended_at: attempt.ended_at ?? null,
        evidence: attempt.evidence ?? null,
        superseded: Boolean(attempt.superseded_at),
        writer_head: attempt.writer_head ?? null,
      })),
    };
  });

  const checkpointRequested: SessionCheckpoint = {
    state: "requested", requested_at: iso(now, 6), episode: "possible_stall",
    note: "Share what changed so far; no need to stop.",
  };
  const checkpointAcknowledged: SessionCheckpoint = {
    state: "acknowledged", requested_at: iso(now, 13), episode: "stuck_quiet",
    acknowledged_at: iso(now, 10), acknowledged_by: "progress",
  };
  const workerPlan: SessionPlanItem[] = [
    { text: "Read the invoice export range logic", status: "completed" },
    { text: "Apply the account time zone to the upper bound", status: "in_progress" },
  ];
  const workerSeeds: { stepId: string; attempt: (typeof attempts)[number]; group: string; status: string; elapsed: number; checkpoint?: SessionCheckpoint; plan?: SessionPlanItem[] }[] = [];
  for (const step of steps) {
    const latest = workerFor(step.id);
    if (!latest) continue;
    const list = attemptsOf(step.id);
    const group = latest.state === "running" ? "running" : latest.state === "queued" ? "waiting" : "settled";
    const status = latest.state === "running" ? "Working" : latest.state === "queued" ? "Queued" : latest.state === "failed" ? "Failed" : "Done";
    const started = Date.parse(latest.started_at ?? latest.queued_at ?? now);
    const ended = latest.ended_at ? Date.parse(latest.ended_at) : Date.parse(now);
    workerSeeds.push({
      stepId: step.id, attempt: latest, group, status,
      elapsed: Math.max(0, Math.round((ended - started) / 1000)),
      ...(step.id === "boundary" ? { checkpoint: checkpointRequested, plan: workerPlan } : {}),
      ...(step.id === "dates" ? { checkpoint: checkpointAcknowledged } : {}),
      ...(list.length > 0 ? {} : {}),
    });
  }
  const rawWorkers: SessionWorker[] = workerSeeds.map((seed) => {
    const { attempt } = seed;
    const list = attemptsOf(seed.stepId);
    const index = Math.max(0, list.findIndex((candidate) => candidate.task_id === attempt.task_id));
    return {
      worker_thread_id: workerThread(attempt.task_id),
      task_id: attempt.task_id,
      bot_id: attempt.bot_id,
      bot_name: attempt.bot_name,
      role: roleOfBot(attempt.bot_id),
      group: seed.group,
      status_label: seed.status,
      last_activity_at: attempt.ended_at ?? attempt.started_at ?? iso(now, 2),
      queue_depth: seed.group === "waiting" ? 1 : 0,
      context_percent: seed.group === "running" ? 51 : null,
      cumulative_tokens: big(seed.group === "running" ? 1240000 : 380000 + index * 50000),
      mode: "supervised",
      source: "goal",
      attempt_id: attempt.task_id,
      attempt_number: index + 1,
      elapsed_secs: big(seed.elapsed),
      plan: seed.plan ?? [],
      plan_revision: seed.plan ? 2 : null,
      plan_updated_at: seed.plan ? iso(now, 1) : null,
      last_known_at: iso(now, 1),
      verified_result: seed.group === "settled" ? attempt.state === "succeeded" : null,
      candidate_revision: attempt.writer_head ?? null,
      ...(seed.checkpoint ? { checkpoint: seed.checkpoint } : {}),
    };
  });

  const deliverable = (row: Omit<SessionDeliverable, "size" | "selected_at"> & { size: number; selected_at: string }): SessionDeliverable => ({
    ...row,
    size: big(row.size),
    ...(row.current_size !== undefined && row.current_size !== null ? { current_size: big(Number(row.current_size)) } : {}),
  });
  const deliverables: SessionDeliverable[] = [
    deliverable({
      path: "src/features/invoices/exportRange.ts", task_id: "boundary", attempt_id: "boundary-1",
      producing_bot_id: "api", producing_bot_name: "Kai", revision: "84949c5dae64ff8946eb87054baf027aed717722",
      digest: DIGEST_A, size: 4820, state: "verified", evidence: "Unit checks passed on a UTC account.",
      selected_by: "person", selected_at: iso(now, 17), last_seen_at: null,
    }),
    deliverable({
      path: "docs/invoice-date-ranges.md", task_id: "docs", attempt_id: "docs-1",
      producing_bot_id: "docs", producing_bot_name: "Rue", revision: REV, digest: DIGEST_B, size: 2140,
      state: "changed", current_digest: DIGEST_C, current_size: big(2260),
      selected_by: "person", selected_at: iso(now, 15), last_seen_at: null,
    }),
    deliverable({
      path: "fixtures/invoices/ambiguous-row.csv", task_id: "csv", attempt_id: "csv-1",
      producing_bot_id: "qa", producing_bot_name: "Mira", revision: REV, digest: DIGEST_D, size: 640,
      state: "missing", selected_by: "person", selected_at: iso(now, 14), last_seen_at: iso(now, 9),
    }),
    deliverable({
      path: "docs/date-ranges-draft.md", task_id: "docs", attempt_id: "docs-1",
      producing_bot_id: "docs", producing_bot_name: "Rue", revision: REV, digest: DIGEST_E, size: 980,
      state: "moved", moved_to: "docs/invoice-date-ranges.md", selected_by: "person",
      selected_at: iso(now, 13), last_seen_at: iso(now, 8),
    }),
    deliverable({
      path: "web/src/features/invoices/dateRange.ts", task_id: "dates", attempt_id: "dates-1",
      producing_bot_id: "web", producing_bot_name: "Bea", revision: ALT_REV, digest: DIGEST_F, size: 1680,
      state: "presented", evidence: null, selected_by: "chief", selected_at: iso(now, 4), last_seen_at: null,
    }),
  ];

  const notices: SessionNotice[] = [
    {
      code: "checkpoint_requested", tone: "warning",
      reason: "Checkpoint requested; no answer yet. Work continues and was not cancelled.",
      task_id: "boundary", attempt_id: "boundary-2", bot_id: "api", worker_thread_id: "w-boundary-2",
      checkpoint: checkpointRequested,
    },
    {
      code: "verification_pending", tone: "warning", reason: "Checklist complete · Verification pending.",
      task_id: "dates", attempt_id: "dates-1", bot_id: "web", worker_thread_id: "w-dates-1",
    },
  ];

  const jobs: SessionJob[] = [
    deliveryJob(now, "job-invoice-test", "npm test -- invoices", "running", "w-boundary-2", 2, {
      output_tail: "✓ invoice range tests (14)\n› boundary checks still running\n",
    }),
    deliveryJob(now, "job-invoice-lint", "npm run lint", "failed", null, 6, {
      exit_code: big(1),
      failure_reason: "eslint: 2 errors in src/features/invoices/exportRange.ts",
      output_tail: "src/features/invoices/exportRange.ts\n  42:7  error  Unexpected constant condition\n",
    }),
    deliveryJob(now, "job-invoice-typecheck", "npm run typecheck", "finished", null, 9, {
      output_tail: "tsc --noEmit\nNo errors.\n",
    }),
    deliveryJob(now, "job-invoice-archive", "archive old invoice fixtures", "stopped", null, 22, {
      output_available: false, output_tail: null,
    }),
  ];

  return {
    thread_id: thread.id,
    project_id: thread.project_id,
    generated_at: now,
    environment: baseEnvironment(thread, ctx, goal.state),
    goal_acceptance: goal.plan?.acceptance ?? null,
    context: threadContext(thread, now, null),
    deliverables,
    workers: rawWorkers,
    shared_tasks: sharedTasks,
    background_jobs: jobs,
    notices,
  };
}

