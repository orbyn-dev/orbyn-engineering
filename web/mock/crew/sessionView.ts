// QA mock for the thread-scoped session view (W5/W10 contract): GET /api/crew/threads/{id}/session,
// POST /session/deliverables (+ /remove), and the Local job-log read. Fixtures are invented for
// the app's mock scenarios; nothing here is recorded service data.
import type { DelegatedBotSummary } from "../../src/generated/DelegatedBotSummary.ts";
import type { Project } from "../../src/generated/Project.ts";
import type { SessionAttempt } from "../../src/generated/SessionAttempt.ts";
import type { SessionContext } from "../../src/generated/SessionContext.ts";
import type { SessionDeliverable } from "../../src/generated/SessionDeliverable.ts";
import type { SessionEnvironment } from "../../src/generated/SessionEnvironment.ts";
import type { SessionJob } from "../../src/generated/SessionJob.ts";
import type { SessionNotice } from "../../src/generated/SessionNotice.ts";
import type { SessionPlanItem } from "../../src/generated/SessionPlanItem.ts";
import type { SessionTask } from "../../src/generated/SessionTask.ts";
import type { SessionWorker } from "../../src/generated/SessionWorker.ts";
import type { Thread } from "../../src/generated/Thread.ts";
import type { ThreadSessionView } from "../../src/generated/ThreadSessionView.ts";
import { invoiceGoal } from "../crewGoal.ts";

interface MockResponse {
  status: number;
  body?: unknown;
}

export interface CrewSessionMockContext {
  scenario: string;
  threads: readonly Thread[];
  projects: readonly Project[];
  botsFor(threadId: string): readonly DelegatedBotSummary[];
  now: string;
}

/** Local mirrors of W5's SessionCheckpoint and W10's CrewJobLog until their generated TS is merged. */
interface CheckpointMirror {
  state: "requested" | "acknowledged";
  requested_at: string;
  episode: "stuck_quiet" | "possible_stall";
  acknowledged_at?: string | null;
  acknowledged_by?: "report" | "progress" | null;
  note?: string | null;
}
type Checkpointed<T> = T & { checkpoint?: CheckpointMirror };
interface JobLogMirror {
  text: string;
  next_cursor: number;
  truncated: boolean;
  ended: boolean;
  available: boolean;
}

const REV = "8eac531a023ebb8f03af271a200f311ee80b7405";
const ALT_REV = "05e2cff46914a5f6f4434b41b4948b809162c3c8";
const DIGEST_A = "a".repeat(64);
const DIGEST_B = "b".repeat(64);
const DIGEST_C = "c".repeat(64);
const DIGEST_D = "d".repeat(64);
const DIGEST_E = "e".repeat(64);
const DIGEST_F = "f".repeat(64);
const TAIL_BYTES = 64 * 1024;
const MINUTE = 60_000;
const big = (value: number): bigint => value as unknown as bigint;
const iso = (now: string, minutesAgo: number): string => new Date(Date.parse(now) - minutesAgo * MINUTE).toISOString();
const engineName = (engine: string): string => {
  switch (engine) {
    case "claude": return "Claude Code";
    case "codex": return "Codex";
    case "opencode": return "OpenCode";
    case "cursor": return "Cursor Agent";
    case "pi": return "Pi";
    default: return engine || "Unknown engine";
  }
};
const roleOfBot = (botId: string): "builder" | "reviewer" | "tester" | "custom" => {
  if (botId === "review" || botId.startsWith("review")) return "reviewer";
  if (botId === "qa" || botId === "tester" || botId.startsWith("test")) return "tester";
  if (botId === "web" || botId === "api" || botId === "build" || botId.startsWith("builder")) return "builder";
  return "custom";
};
const digestFor = (path: string): string => {
  let seed = 0;
  for (const char of path) seed = (seed * 31 + char.charCodeAt(0)) >>> 0;
  return (DIGEST_A + DIGEST_B + DIGEST_C + DIGEST_D + DIGEST_E + DIGEST_F).slice(0, 64).split("").map((char, index) => ((seed >> (index % 24)) & 1) ? char : char === "a" ? "b" : "a").join("");
};
const safePath = (value: unknown): string | null => {
  if (typeof value !== "string" || !value || value.length > 400) return null;
  if (value.startsWith("/") || value.includes("\\") || /[*?[\]{}]/.test(value)) return null;
  const parts = value.split("/");
  if (parts.some((part) => !part || part === "." || part === "..")) return null;
  return value;
};

function baseEnvironment(thread: Thread, ctx: CrewSessionMockContext, goalState: string | null): SessionEnvironment {
  const project = ctx.projects.find((candidate) => candidate.id === thread.project_id);
  return {
    project_name: project?.name ?? thread.project_id,
    trusted: project?.trusted ?? true,
    branch: thread.worktree?.branch ?? "main",
    worktree: thread.worktree?.path ?? null,
    baseline_head: REV,
    goal_state: goalState,
    execution_host: "local_service",
    execution_host_os: "macos",
    runtime_engine: thread.engine,
    runtime_name: engineName(thread.engine),
    runtime_version: "2.1.0",
    runtime_tier: "native",
    runtime_installed: true,
    profile_kind: "native",
  };
}

function threadContext(thread: Thread, now: string, attemptId: string | null): SessionContext {
  return {
    at: iso(now, 12),
    schema: 1,
    attempt_id: attemptId,
    engine: thread.engine,
    context_sent: true,
    after_compaction: false,
    instructions_state: "complete",
    instructions_complete: true,
    sources: [
      { kind: "instruction", name: "AGENTS.md", origin: "checkout", evidence: "available", included: true },
      { kind: "context", name: "orbyn_context", origin: "orbyn", evidence: "included_by_orbyn", included: true },
    ],
  };
}

const deliveryJob = (now: string, taskId: string, title: string, state: string, worker: string | null, minutesAgo: number, overrides: Partial<SessionJob> = {}): SessionJob => {
  const running = state === "running";
  const elapsed = 48 + minutesAgo * 7;
  return {
    task_id: taskId,
    kind: "shell",
    title,
    state,
    started_at: iso(now, minutesAgo),
    ended_at: running ? null : iso(now, Math.max(0, minutesAgo - 1)),
    elapsed_secs: big(elapsed),
    stoppable: running,
    worker_thread_id: worker,
    output_available: true,
    output_tail: running ? "$ " + title + "\n" + "… running checks\n" : "$ " + title + "\n" + "done\n",
    ...overrides,
  };
};

// ---------------------------------------------------------------------------------------------
// t-done under crew-invoice / crew-decisions / invoice-*: the invoice goal's plan, attempts,
// workers, jobs, notices and deliverables (all five deliverable states).
// ---------------------------------------------------------------------------------------------

function invoiceView(thread: Thread, ctx: CrewSessionMockContext): ThreadSessionView {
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

  const checkpointRequested: CheckpointMirror = {
    state: "requested", requested_at: iso(now, 6), episode: "possible_stall",
    note: "Share what changed so far; no need to stop.",
  };
  const checkpointAcknowledged: CheckpointMirror = {
    state: "acknowledged", requested_at: iso(now, 13), episode: "stuck_quiet",
    acknowledged_at: iso(now, 10), acknowledged_by: "progress",
  };
  const workerPlan: SessionPlanItem[] = [
    { text: "Read the invoice export range logic", status: "completed" },
    { text: "Apply the account time zone to the upper bound", status: "in_progress" },
  ];
  const workerSeeds: { stepId: string; attempt: (typeof attempts)[number]; group: string; status: string; elapsed: number; checkpoint?: CheckpointMirror; plan?: SessionPlanItem[] }[] = [];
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
  const rawWorkers: Checkpointed<SessionWorker>[] = workerSeeds.map((seed) => {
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

  const notices: Checkpointed<SessionNotice>[] = [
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
    workers: rawWorkers as SessionWorker[],
    shared_tasks: sharedTasks,
    background_jobs: jobs,
    notices: notices as SessionNotice[],
  };
}

// ---------------------------------------------------------------------------------------------
// Generic threads (crew, crew-goals, default): curated tasks for the QA threads, a small generic
// board for the rest, with workers, jobs, notices, context and deliverables.
// ---------------------------------------------------------------------------------------------

interface TaskSeed {
  id: string;
  title: string;
  kind: "work" | "check" | "review";
  state: "in_progress" | "completed" | "blocked" | "pending";
  depends_on?: string[];
  checks?: string[];
  scope?: string[];
  brief?: string;
}

function taskSeeds(thread: Thread): TaskSeed[] {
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
      return [
        { id: "resume-trace", title: "Trace how the event log resumes after reload", kind: "work", state: "completed",
          brief: "Find where replay resumes and document the boundary.",
          scope: ["docs/event-log-resume.md", "src/features/eventLog/resume.ts"] },
        { id: "resume-check", title: "Verify replay continues from the last event", kind: "check", state: "blocked",
          depends_on: ["resume-trace"], checks: ["npm test -- event-log"] },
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

function genericView(thread: Thread, ctx: CrewSessionMockContext): ThreadSessionView {
  const now = ctx.now;
  const seeds = taskSeeds(thread);
  const completed = new Set(seeds.filter((seed) => seed.state === "completed").map((seed) => seed.id));
  const blockedByOf = (seed: TaskSeed) => (seed.depends_on ?? []).filter((dep) => !completed.has(dep));
  const taskIdOfAttempt = (taskId: string) => taskId + "-1";
  const workerThreadOf = (taskId: string) => "w-" + taskIdOfAttempt(taskId);

  const sharedTasks: SessionTask[] = seeds.map((seed, index) => {
    const blocked = blockedByOf(seed);
    const state = blocked.length > 0 ? "blocked" : seed.state;
    const hasAttempt = seed.state === "in_progress" || seed.state === "completed";
    const attemptTaskId = taskIdOfAttempt(seed.id);
    const running = seed.state === "in_progress";
    const attempts: SessionAttempt[] = hasAttempt ? [{
      task_id: attemptTaskId,
      bot_id: "build",
      bot_name: "Builder",
      state: running ? "running" : "succeeded",
      worker_thread_id: workerThreadOf(seed.id),
      started_at: iso(now, running ? 12 : 24),
      ended_at: running ? null : iso(now, 9),
      evidence: null,
      superseded: false,
      writer_head: running ? null : REV,
    }] : [];
    return {
      id: seed.id,
      title: seed.title,
      kind: seed.kind,
      state,
      depends_on: [...(seed.depends_on ?? [])],
      blocked_by: blocked,
      owner_bot_id: hasAttempt ? "build" : null,
      owner_bot_name: hasAttempt ? "Builder" : null,
      verification: seed.state === "completed" ? "pending" : seed.kind === "check" && state === "blocked" ? "unknown" : "pending",
      brief: seed.brief ?? null,
      write_scope: seed.scope ?? [],
      planned_role: seed.kind === "check" ? "tester" : seed.kind === "review" ? "reviewer" : "builder",
      planned_owner: null,
      task_revision: "rev-" + (index + 1),
      candidate_revision: hasAttempt ? REV : null,
      acceptance_checks: seed.checks ?? [],
      attempts,
    };
  });

  const runningSeed = seeds.find((seed) => seed.state === "in_progress") ?? null;
  const runningTask = runningSeed ? sharedTasks.find((task) => task.id === runningSeed.id) ?? null : null;
  const runningAttempt = runningTask?.attempts[0] ?? null;
  const completedTask = sharedTasks.find((task) => task.state === "completed") ?? null;
  const completedAttempt = completedTask?.attempts[0] ?? null;

  const checkpointRequested: CheckpointMirror = {
    state: "requested", requested_at: iso(now, 6), episode: "possible_stall",
    note: "Share what changed so far; no need to stop.",
  };
  const checkpointAcknowledged: CheckpointMirror = {
    state: "acknowledged", requested_at: iso(now, 14), episode: "stuck_quiet",
    acknowledged_at: iso(now, 11), acknowledged_by: "progress",
  };
  const workerPlan: SessionPlanItem[] = [
    { text: "Read the current implementation", status: "completed" },
    { text: "Make the smallest change", status: "in_progress" },
    { text: "Run the project check", status: "pending" },
  ];
  const rawWorkers: Checkpointed<SessionWorker>[] = [];
  if (runningAttempt && runningTask) {
    const checkpoint = thread.id === "t-approval" ? checkpointAcknowledged : thread.id === "t-tools-live" ? checkpointRequested : undefined;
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
      plan: workerPlan,
      plan_revision: 2,
      plan_updated_at: iso(now, 1),
      last_known_at: iso(now, 1),
      verified_result: null,
      candidate_revision: null,
      ...(checkpoint ? { checkpoint } : {}),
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
      plan: [],
      last_known_at: iso(now, 9),
      verified_result: true,
      candidate_revision: REV,
    });
  }
  // A waiting Reviewer row on the main threads, when the board has a reviewer step.
  const reviewTask = sharedTasks.find((task) => task.kind === "review" || task.kind === "check");
  if (reviewTask && thread.id !== "t-failed") {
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

  const noticeList: Checkpointed<SessionNotice>[] = [];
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
  if (completedTask && completedAttempt) {
    noticeList.push({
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
            state: "verified", evidence: "npm test -- event-log", selected_by: "person", selected_at: iso(now, 8), last_seen_at: null,
          }),
          row({
            path: "src/features/eventLog/resume.ts", task_id: "resume-trace", attempt_id: "resume-trace-1",
            producing_bot_id: "build", producing_bot_name: "Builder", revision: REV, digest: DIGEST_B, size: 2260,
            state: "presented", evidence: null, selected_by: "chief", selected_at: iso(now, 5), last_seen_at: null,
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

  return {
    thread_id: thread.id,
    project_id: thread.project_id,
    generated_at: now,
    environment: baseEnvironment(thread, ctx, "active"),
    goal_acceptance: "The change is verified by its checks and existing behaviour stays intact.",
    context: threadContext(thread, now, null),
    deliverables,
    workers: rawWorkers as SessionWorker[],
    shared_tasks: sharedTasks,
    background_jobs: jobs,
    notices: noticeList as SessionNotice[],
  };
}

const isInvoiceThread = (thread: Thread, scenario: string): boolean =>
  thread.id === "t-done" && (
    scenario === "crew-invoice" || scenario === "crew-decisions" || scenario.startsWith("invoice-") ||
    scenario.startsWith("crew-step-watch-") || thread.title === "Check invoice dates"
  );

function viewOf(thread: Thread, ctx: CrewSessionMockContext): ThreadSessionView {
  return isInvoiceThread(thread, ctx.scenario) ? invoiceView(thread, ctx) : genericView(thread, ctx);
}

// ---------------------------------------------------------------------------------------------
// Job logs: first poll returns the bounded tail (64 KiB, truncated when earlier bytes were skipped),
// later polls return the delta since the cursor. Unknown jobs/threads are 404 not_found.
// ---------------------------------------------------------------------------------------------

function fullLogOf(job: SessionJob): string {
  const header = "$ " + job.title + "\n";
  if (job.state === "running") {
    const lines: string[] = [];
    for (let index = 1; index <= 1400; index++) {
      lines.push("line " + index + ": still running " + job.title + " · token=[redacted]");
    }
    lines.push("› running; output continues");
    return header + "env: ORBYN_TOKEN=[redacted]\n" + lines.join("\n") + "\n";
  }
  if (job.state === "failed") {
    return header + "env: ORBYN_TOKEN=[redacted]\n✗ " + job.title + "\n" + (job.failure_reason ?? "Command failed.") + "\n" +
      (job.exit_code !== undefined && job.exit_code !== null ? "exit code " + Number(job.exit_code) + "\n" : "");
  }
  if (job.state === "stopped") {
    return header + "… stopped before finishing\n";
  }
  return header + "✓ " + job.title + "\n" + (job.elapsed_secs !== undefined && job.elapsed_secs !== null ? "done in " + Number(job.elapsed_secs) + " s\n" : "done\n");
}

function jobLogOf(job: SessionJob, cursor: number | null): JobLogMirror {
  if (job.output_available === false) {
    return { text: "", next_cursor: 0, truncated: false, ended: job.state !== "running", available: false };
  }
  const full = fullLogOf(job);
  const ended = job.state !== "running";
  if (cursor === null || cursor < 0 || cursor > full.length) {
    const tail = full.length > TAIL_BYTES ? full.slice(full.length - TAIL_BYTES) : full;
    return { text: tail, next_cursor: full.length, truncated: tail.length < full.length, ended, available: true };
  }
  return { text: full.slice(cursor), next_cursor: full.length, truncated: false, ended, available: true };
}

export function createCrewSessionMock() {
  let extraDeliverables = new Map<string, SessionDeliverable[]>();
  let removedPaths = new Map<string, Set<string>>();

  const reset = () => {
    extraDeliverables = new Map();
    removedPaths = new Map();
  };

  const mergedView = (thread: Thread, ctx: CrewSessionMockContext): ThreadSessionView => {
    const base = viewOf(thread, ctx);
    const removed = removedPaths.get(thread.id) ?? new Set<string>();
    const extras = extraDeliverables.get(thread.id) ?? [];
    const byPath = new Map<string, SessionDeliverable>();
    for (const row of [...(base.deliverables ?? []), ...extras]) if (!removed.has(row.path)) byPath.set(row.path, row);
    return { ...base, deliverables: [...byPath.values()] };
  };

  const findThread = (threadId: string, ctx: CrewSessionMockContext): Thread | undefined =>
    ctx.threads.find((thread) => thread.id === threadId);

  return {
    reset,
    handle(method: string, path: string, body: unknown, searchParams: URLSearchParams, ctx: CrewSessionMockContext): MockResponse | null {
      const sessionMatch = /^\/api\/crew\/threads\/([^/]+)\/session(?:\/(deliverables(?:\/remove)?))?$/.exec(path);
      if (sessionMatch) {
        const threadId = decodeURIComponent(sessionMatch[1] ?? "");
        const thread = findThread(threadId, ctx);
        if (!thread) return { status: 404, body: { code: "not_found", message: "Thread not found." } };
        const suffix = sessionMatch[2] ?? "";
        if (!suffix && method === "GET") return { status: 200, body: structuredClone(mergedView(thread, ctx)) };
        if (suffix === "deliverables" && method === "POST") {
          const input = (typeof body === "object" && body !== null ? body : {}) as { task_id?: unknown; path?: unknown };
          const requestedTask = typeof input.task_id === "string" ? input.task_id : "";
          const requestedPath = safePath(input.path);
          if (!requestedPath) return { status: 400, body: { code: "invalid_input", message: "That file path is not a workspace-relative path." } };
          const view = mergedView(thread, ctx);
          const task = view.shared_tasks.find((candidate) => candidate.id === requestedTask || candidate.attempts.some((attempt) => attempt.task_id === requestedTask));
          if (!task) return { status: 400, body: { code: "invalid_input", message: "That task is not part of this session." } };
          const attempt = task.attempts.find((candidate) => candidate.task_id === requestedTask) ?? task.attempts[0];
          if (!attempt) return { status: 400, body: { code: "invalid_input", message: "That task has no recorded attempt yet; only work with a recorded attempt can present a file." } };
          const existing = view.deliverables?.find((row) => row.path === requestedPath);
          if (existing) return { status: 200, body: structuredClone(existing) };
          const row: SessionDeliverable = {
            path: requestedPath,
            task_id: attempt.task_id,
            attempt_id: attempt.task_id,
            producing_bot_id: attempt.bot_id,
            producing_bot_name: attempt.bot_name,
            revision: attempt.writer_head ?? task.candidate_revision ?? REV,
            digest: digestFor(requestedPath),
            size: big(512 + requestedPath.length * 37),
            state: "presented",
            evidence: null,
            selected_by: "person",
            selected_at: ctx.now,
            last_seen_at: null,
          };
          removedPaths.get(thread.id)?.delete(requestedPath);
          extraDeliverables.set(thread.id, [...(extraDeliverables.get(thread.id) ?? []).filter((entry) => entry.path !== requestedPath), row]);
          return { status: 200, body: structuredClone(row) };
        }
        if (suffix === "deliverables/remove" && method === "POST") {
          const input = (typeof body === "object" && body !== null ? body : {}) as { path?: unknown };
          const requestedPath = safePath(input.path);
          if (!requestedPath) return { status: 400, body: { code: "invalid_input", message: "That file path is not a workspace-relative path." } };
          const removed = removedPaths.get(thread.id) ?? new Set<string>();
          removed.add(requestedPath);
          removedPaths.set(thread.id, removed);
          extraDeliverables.set(thread.id, (extraDeliverables.get(thread.id) ?? []).filter((entry) => entry.path !== requestedPath));
          return { status: 200, body: undefined };
        }
        return { status: 405, body: { code: "method_not_allowed", message: "Method not allowed." } };
      }

      const jobLogMatch = /^\/api\/crew\/threads\/([^/]+)\/jobs\/([^/]+)\/log$/.exec(path);
      if (jobLogMatch && method === "GET") {
        const threadId = decodeURIComponent(jobLogMatch[1] ?? "");
        const jobId = decodeURIComponent(jobLogMatch[2] ?? "");
        const thread = findThread(threadId, ctx);
        if (!thread) return { status: 404, body: { code: "not_found", message: "Thread not found." } };
        const job = mergedView(thread, ctx).background_jobs.find((candidate) => candidate.task_id === jobId);
        if (!job) return { status: 404, body: { code: "not_found", message: "Job not found." } };
        const raw = searchParams.get("cursor");
        const parsed = raw === null || raw.trim() === "" ? null : Number(raw);
        const cursor = parsed !== null && Number.isSafeInteger(parsed) ? parsed : null;
        return { status: 200, body: jobLogOf(job, cursor) };
      }
      return null;
    },
  };
}
