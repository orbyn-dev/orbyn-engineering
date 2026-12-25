import { describe, expect, it } from "vitest";
import type { SessionJob } from "../../../../../generated/SessionJob";
import type { SessionTask } from "../../../../../generated/SessionTask";
import type { SessionWorker } from "../../../../../generated/SessionWorker";
import type { ThreadSessionView } from "../../../../../generated/ThreadSessionView";
import {
  JOBS_ACTIVE,
  TASKS_ACTIVE,
  WORKERS_ACTIVE,
  foldPanelSections,
  foldSessionSections,
  jobCountSummary,
  sectionWouldFold,
  taskCountSummary,
} from "../sessionFold";
import {
  buildJobRows,
  buildTaskRows,
  buildWorkerRows,
  environmentRows,
  jobSourceLabel,
  verificationCopyOf,
} from "../sessionRows";
import { noticeCopyOf, recoveryRowsOf, taskDetailModel } from "../sessionNotices";
import { formatElapsedMs, shortClock, toCount } from "../sessionFormat";

const at = (hour: number, minute: number, day = 16) => new Date(2026, 11, day, hour, minute, 0, 0).toISOString();

const worker = (over: Partial<SessionWorker> & Pick<SessionWorker, "bot_id" | "bot_name">): SessionWorker => ({
  group: "settled",
  status_label: "Idle",
  queue_depth: 0,
  source: "goal",
  ...over,
});

const task = (over: Partial<SessionTask> & Pick<SessionTask, "id" | "title">): SessionTask => ({
  kind: "work",
  state: "pending",
  depends_on: [],
  blocked_by: [],
  verification: "not_required",
  attempts: [],
  ...over,
});

const secs = (n: number) => n as unknown as bigint;
const job = (over: Partial<SessionJob> & Pick<SessionJob, "task_id" | "title">): SessionJob => ({
  kind: "shell",
  state: "finished",
  started_at: at(10, 0),
  elapsed_secs: secs(38),
  stoppable: false,
  ...over,
});

const view = (over: Partial<ThreadSessionView> = {}): ThreadSessionView => ({
  thread_id: "lead",
  project_id: "p1",
  generated_at: at(11, 0),
  environment: { project_name: "Atlas", trusted: true, branch: "main", baseline_head: "e421c7abcdef" },
  workers: [],
  shared_tasks: [],
  background_jobs: [],
  notices: [],
  ...over,
});

describe("session panel model", () => {
  it("reads bigint-typed and string counts without losing precision", () => {
    expect(toCount(1234)).toBe(1234);
    expect(toCount(1234n)).toBe(1234);
    expect(toCount("5800000")).toBe(5800000);
    expect(toCount("many")).toBeNull();
    expect(toCount(null)).toBeNull();
  });

  it("formats elapsed durations and 24-hour clocks like the frames", () => {
    expect(formatElapsedMs(38_000)).toBe("38 s");
    expect(formatElapsedMs(12 * 60_000)).toBe("12 min");
    expect(formatElapsedMs(80 * 60_000)).toBe("1 h 20 min");
    expect(shortClock(at(10, 41))).toBe("10:41");
    expect(shortClock("not-a-date")).toBeNull();
  });

  it("orders workers attention, running, waiting, settled, newest first inside a group", () => {
    const rows = buildWorkerRows([
      worker({ bot_id: "U4", bot_name: "U4", group: "waiting", last_activity_at: at(10, 20) }),
      worker({ bot_id: "U2", bot_name: "U2", role: "builder", group: "running", last_activity_at: at(10, 41), mode: "supervised" }),
      worker({ bot_id: "U1", bot_name: "U1", group: "attention", last_activity_at: at(10, 10) }),
      worker({ bot_id: "U5", bot_name: "U5", group: "settled", last_activity_at: at(10, 50) }),
      worker({ bot_id: "U3", bot_name: "U3", group: "running", last_activity_at: at(10, 30) }),
    ], [], Date.parse(at(10, 43)));
    expect(rows.map((row) => row.worker.bot_id)).toEqual(["U1", "U2", "U3", "U4", "U5"]);
    expect(rows[1]!.name).toBe("U2 · Builder");
    expect(rows[1]!.modeLabel).toBe("Ask before changes");
  });

  it("keeps unknown elapsed and tokens unknown instead of guessing", () => {
    const rows = buildWorkerRows([
      worker({ bot_id: "U2", bot_name: "U2", group: "running", cumulative_tokens: 5_800_000n, context_percent: 51.4, last_activity_at: at(10, 41) }),
    ], [], Date.parse(at(10, 50)));
    expect(rows[0]!.elapsed).toBeNull();
    expect(rows[0]!.tokens).toBe(5_800_000);
    expect(rows[0]!.contextPercent).toBe(51);
    expect(rows[0]!.lastActivityAt).toBe(at(10, 41));
  });

  it("derives elapsed from the linked attempt start, not from last activity", () => {
    const t = task({
      id: "T-controls", title: "Shared controls", state: "in_progress",
      attempts: [{ task_id: "a2", bot_id: "U2", bot_name: "U2", state: "running", started_at: at(10, 31), superseded: false }],
    });
    const rows = buildWorkerRows([
      worker({ bot_id: "U2", bot_name: "U2", group: "running", task_id: "T-controls", last_activity_at: at(10, 41) }),
    ], [t], Date.parse(at(10, 43)));
    expect(rows[0]!.elapsed).toBe("12 min");
    expect(rows[0]!.taskTitle).toBe("Shared controls");
  });

  it("reads task states, blocked-by names and verification without claiming a result", () => {
    const tasks: SessionTask[] = [
      task({ id: "T-controls", title: "Shared controls", state: "in_progress", owner_bot_id: "U2", owner_bot_name: "U2", verification: "pending",
        attempts: [{ task_id: "a2", bot_id: "U2", bot_name: "U2", state: "running", started_at: at(10, 31), superseded: false }] }),
      task({ id: "T-keyboard", title: "Keyboard check", state: "blocked", blocked_by: ["T-controls"], verification: "not_required" }),
      task({ id: "T-complete", title: "Read dialog code", state: "completed", owner_bot_name: "U2", verification: "not_required",
        attempts: [{ task_id: "a1", bot_id: "U2", bot_name: "U2", state: "succeeded", ended_at: at(10, 18), superseded: false }] }),
      task({ id: "T-unknown", title: "Keyboard fixture", state: "completed", owner_bot_name: "Chief of Staff", verification: "unknown" }),
      task({ id: "T-ready", title: "Docs check", state: "pending", verification: "not_required" }),
    ];
    const rows = buildTaskRows(tasks);
    expect(rows[0]!.meta).toBe("In progress");
    expect(rows[0]!.detail).toBe("In progress · U2");
    expect(rows[1]!.detail).toBe("Blocked by U2");
    expect(rows[2]!.meta).toBe("Complete");
    expect(rows[2]!.detail).toBe("Complete · U2 · 10:18");
    expect(rows[3]!.meta).toBe("Verification unknown");
    expect(rows[3]!.detail).toContain("Complete · Chief of Staff");
    expect(rows[4]!.meta).toBe("Ready");
    expect(rows[4]!.detail).toBe("Ready until dispatch confirmed");
    expect(verificationCopyOf("unknown").label).toBe("Completed · Verification unknown");
    expect(verificationCopyOf("pending").label).toBe("Checklist complete · Verification pending");
    expect(verificationCopyOf("verified").label).toBe("Verified");
    expect(verificationCopyOf("not_required").label).toBe("Not required");
  });

  it("counts shared tasks and jobs full, omitting zero segments", () => {
    const tasks = [
      task({ id: "a", title: "a", state: "completed" }),
      task({ id: "b", title: "b", state: "completed" }),
      task({ id: "c", title: "c", state: "in_progress" }),
      task({ id: "d", title: "d", state: "blocked" }),
      task({ id: "e", title: "e", state: "blocked" }),
    ];
    expect(taskCountSummary(tasks)).toBe("5 · 2 complete · 1 in progress · 2 blocked");
    const jobs = [
      job({ task_id: "j1", title: "run", state: "running" }),
      job({ task_id: "j2", title: "build", state: "finished" }),
      job({ task_id: "j3", title: "lint", state: "failed" }),
    ];
    expect(jobCountSummary(jobs)).toBe("3 · 1 running · 2 settled");
    expect(jobCountSummary(jobs.map((entry) => ({ ...entry, state: "finished" as const })))).toBe("3 · 3 settled");
  });

  it("attaches jobs to a worker only by reporting thread id and keeps others at thread level", () => {
    const workers = [worker({ bot_id: "U2", bot_name: "U2", worker_thread_id: "w2" })];
    const tasks = [task({ id: "T", title: "T", attempts: [
      { task_id: "a1", bot_id: "U2", bot_name: "U2", state: "succeeded", superseded: true, worker_thread_id: "w-old" },
      { task_id: "a2", bot_id: "U2", bot_name: "U2", state: "running", superseded: false, worker_thread_id: "w2" },
    ] })];
    expect(jobSourceLabel(job({ task_id: "j1", title: "npm test", worker_thread_id: "w2" }), workers, tasks)).toBe("U2 attempt 2");
    expect(jobSourceLabel(job({ task_id: "j2", title: "vitest run" }), workers, tasks)).toBe("thread level");
    expect(jobSourceLabel(job({ task_id: "j3", title: "unknown", worker_thread_id: "w-other" }), workers, tasks)).toBe("worker thread");
    const rows = buildJobRows([job({ task_id: "j1", title: "npm test", state: "running", elapsed_secs: secs(120), worker_thread_id: "w2" })], workers, tasks);
    expect(rows[0]!.detail).toBe("Running · 2 min · U2 attempt 2");
    expect(rows[0]!.meta).toBe("2 min");
  });

  it("folds the 23-row example to ten rows by lowest hidden weight", () => {
    const workers = [
      worker({ bot_id: "U3", bot_name: "U3", group: "attention", status_label: "Needs permission", last_activity_at: at(10, 41) }),
      worker({ bot_id: "U2", bot_name: "U2", group: "running", status_label: "Working", last_activity_at: at(10, 41) }),
      worker({ bot_id: "U4", bot_name: "U4", group: "waiting", status_label: "Waiting for U2", last_activity_at: at(10, 35) }),
    ];
    const tasks: SessionTask[] = [
      task({ id: "T1", title: "Shared controls", state: "in_progress", owner_bot_name: "U2" }),
      task({ id: "T2", title: "Keyboard check", state: "blocked", blocked_by: ["T1"] }),
      task({ id: "T3", title: "Focus order review", state: "blocked", blocked_by: ["T1"] }),
      task({ id: "T4", title: "Escape behaviour review", state: "blocked", blocked_by: ["T1"] }),
      task({ id: "T5", title: "Integration", state: "blocked", blocked_by: ["T1"] }),
      task({ id: "T6", title: "Final check", state: "blocked", blocked_by: ["T1"] }),
      task({ id: "T7", title: "Read dialog code", state: "completed", verification: "not_required" }),
      task({ id: "T8", title: "Map Escape", state: "completed", verification: "not_required" }),
    ];
    const jobs: SessionJob[] = [
      job({ task_id: "j1", title: "npm test", state: "running", elapsed_secs: secs(120) }),
      job({ task_id: "j2", title: "vitest", state: "running", elapsed_secs: secs(240) }),
      job({ task_id: "j3", title: "docs", state: "running", elapsed_secs: secs(360) }),
      ...[1, 2, 3, 4, 5, 6].map((n) => job({ task_id: "jc" + n, title: "done " + n, state: "finished" })),
      ...[1, 2].map((n) => job({ task_id: "jf" + n, title: "failed " + n, state: "failed" })),
      job({ task_id: "js", title: "stopped", state: "stopped" }),
    ];
    const workerRows = buildWorkerRows(workers, tasks, Date.parse(at(10, 45)));
    const taskRows = buildTaskRows(tasks);
    const jobRows = buildJobRows(jobs, workers, tasks);
    const fold = foldPanelSections(workerRows, taskRows, jobRows);
    expect(fold.workers.rows).toHaveLength(3);
    expect(fold.workers.folded).toBe(false);
    expect(fold.tasks.rows).toHaveLength(4);
    expect(fold.tasks.folded).toBe(true);
    expect(fold.tasks.hiddenCount).toBe(4);
    expect(fold.tasks.hiddenLabel).toBe("2 blocked, 2 complete");
    expect(fold.jobs.rows).toHaveLength(3);
    expect(fold.jobs.folded).toBe(true);
    expect(fold.jobs.hiddenCount).toBe(9);
    expect(fold.jobs.hiddenLabel).toBe("6 complete, 2 failed, 1 stopped");
    expect(fold.workers.rows.length + fold.tasks.rows.length + fold.jobs.rows.length).toBe(10);
  });

  it("does not auto-fold exactly ten activity rows", () => {
    const fold = foldPanelSections(
      buildWorkerRows([worker({ bot_id: "U2", bot_name: "U2", group: "running" }), worker({ bot_id: "U3", bot_name: "U3", group: "waiting" })], [], Date.now()),
      buildTaskRows([
        task({ id: "T1", title: "Shared controls", state: "in_progress" }),
        task({ id: "T2", title: "Read dialog code", state: "completed" }),
        task({ id: "T3", title: "Keyboard review", state: "blocked", blocked_by: ["T1"] }),
      ]),
      buildJobRows([
        job({ task_id: "j1", title: "npm test", state: "running" }),
        job({ task_id: "j2", title: "vitest", state: "running" }),
        job({ task_id: "j3", title: "build", state: "finished" }),
        job({ task_id: "j4", title: "docs", state: "finished" }),
        job({ task_id: "j5", title: "lint", state: "failed" }),
      ], [], []),
    );
    expect(fold.workers.folded).toBe(false);
    expect(fold.tasks.folded).toBe(false);
    expect(fold.jobs.folded).toBe(false);
    expect(fold.workers.rows.length + fold.tasks.rows.length + fold.jobs.rows.length).toBe(10);
  });

  it("folds the lower section first on a tie and stops once within budget", () => {
    const sections = [
      { key: "workers" as const, rows: [1, 2], active: () => true, hiddenLabel: () => "hidden" },
      { key: "tasks" as const, rows: [1, 2, 3, 4], active: (_row: number, _i?: number) => true, hiddenLabel: () => "hidden" },
      { key: "jobs" as const, rows: [1, 2, 3, 4], active: () => true, hiddenLabel: () => "hidden" },
    ];
    // Workers keep all 2 (no settled rows); tasks keep 4 active (hidden 0); jobs keep 4 (hidden 0) -> no candidate.
    const none = foldSessionSections(sections, { budget: 9 });
    expect(none.every((section) => !section.folded)).toBe(true);
    // Two sections with equal hidden weight: tasks and jobs both keep 2 of 4 and hide 2; budget 8 forces one fold.
    const two = [
      { key: "workers" as const, rows: [1, 2], active: () => true, hiddenLabel: () => "hidden" },
      { key: "tasks" as const, rows: [1, 2, 3, 4], active: (row: number) => row <= 2, hiddenLabel: () => "2 hidden tasks" },
      { key: "jobs" as const, rows: [1, 2, 3, 4], active: (row: number) => row <= 2, hiddenLabel: () => "2 hidden jobs" },
    ];
    const fold = foldSessionSections(two, { budget: 8 });
    expect(fold.find((section) => section.key === "jobs")?.folded).toBe(true);
    expect(fold.find((section) => section.key === "tasks")?.folded).toBe(false);
    expect(fold.find((section) => section.key === "workers")?.folded).toBe(false);
  });

  it("never hard-truncates when the budget cannot be met, and keeps an expanded section open", () => {
    const tasks = [1, 2, 3, 4].map((n) => task({ id: "T" + n, title: "Task " + n, state: n <= 2 ? "in_progress" : "completed" }));
    const jobs = [1, 2, 3, 4].map((n) => job({ task_id: "j" + n, title: "Job " + n, state: n <= 2 ? "running" : "finished" }));
    const taskRows = buildTaskRows(tasks);
    const jobRows = buildJobRows(jobs, [], tasks);
    const expanded = new Set<"tasks">(["tasks"]);
    const folded = foldPanelSections([], taskRows, jobRows, expanded, { budget: 3 });
    expect(folded.tasks.rows).toHaveLength(4);
    expect(folded.tasks.folded).toBe(false);
    expect(folded.jobs.folded).toBe(true);
    expect(folded.jobs.rows).toHaveLength(2);
    // The total can still exceed the budget: nothing is truncated further.
    expect(folded.tasks.rows.length + folded.jobs.rows.length).toBe(6);
    expect(sectionWouldFold(taskRows, TASKS_ACTIVE)).toBe(true);
    expect(sectionWouldFold([...jobRows].slice(0, 2), JOBS_ACTIVE)).toBe(false);
    const unexpanded = foldPanelSections([], taskRows, jobRows, new Set(), { budget: 3 });
    expect(unexpanded.tasks.folded).toBe(true);
    expect(unexpanded.jobs.folded).toBe(true);
  });

  it("renders environment facts and leaves unreported host/runtime unknown", () => {
    const rows = environmentRows(view().environment);
    const find = (label: string) => rows.find((row) => row.label === label);
    expect(find("Project")?.value).toBe("Atlas");
    expect(find("Checkout")?.value).toBe("Atlas · main");
    expect(find("Execution host")).toMatchObject({ value: "Unknown", missing: true });
    expect(find("Runtime")).toMatchObject({ value: "Unknown", missing: true });
    expect(find("Baseline")?.value).toBe("e421c7a");
    expect(environmentRows({ project_name: "Atlas", trusted: false }).find((row) => row.label === "Goal")?.value).toBe("No goal");
  });

  it("builds monitoring notices with the worker and task named, and preserves the reason", () => {
    const fixture = view({
      workers: [worker({ bot_id: "U2", bot_name: "U2", worker_thread_id: "w2", group: "running" })],
      shared_tasks: [task({ id: "T1", title: "Shared controls", state: "completed", owner_bot_id: "U2", owner_bot_name: "U2", verification: "pending" })],
    });
    const pending = noticeCopyOf(
      { code: "verification_pending", tone: "warning", reason: "Checklist complete · Verification pending.", task_id: "T1", bot_id: "U2", worker_thread_id: "w2" },
      fixture,
    );
    expect(pending.title).toBe("Checklist complete · Verification pending · U2 · Shared controls");
    expect(pending.body).toContain("Dependent work stays held until the required check arrives");
    const quiet = noticeCopyOf(
      { code: "possible_stall", tone: "warning", reason: "No meaningful result, changed artifact or check progress for 15 min.", task_id: "T1", bot_id: "U2", worker_thread_id: "w2" },
      fixture,
    );
    expect(quiet.title).toBe("Stuck on one to-do · U2 · Shared controls");
    expect(quiet.body).toContain("No meaningful result");
    expect(quiet.body).not.toMatch(/checkpoint was requested/i);
    const repeat = noticeCopyOf({ code: "repeat_calls", tone: "warning", reason: "Repeated identical grep calls (4) are activity without progress.", bot_id: "U2", worker_thread_id: "w2" }, fixture);
    expect(repeat.title).toBe("Repeated identical calls · U2");
    const unknown = noticeCopyOf({ code: "verification_unknown", tone: "warning", reason: "Completed · Verification unknown.", task_id: "T1" }, fixture);
    expect(unknown.title).toBe("Completed · Verification unknown · Shared controls");
  });

  it("renders W5 overlap, redistribution and lost-plan notices without claiming cancellation", () => {
    const fixture = view({
      workers: [
        worker({ bot_id: "U4", bot_name: "U4", worker_thread_id: "w4", group: "running", status_label: "Working", last_activity_at: at(10, 41) }),
        worker({ bot_id: "U5", bot_name: "U5", worker_thread_id: "w5", group: "running", status_label: "Working", last_activity_at: at(10, 42) }),
        worker({ bot_id: "U3", bot_name: "U3", group: "running", status_label: "Working", last_activity_at: at(10, 40) }),
      ],
      shared_tasks: [task({ id: "T1", title: "Focus order", state: "in_progress", owner_bot_id: "U4", owner_bot_name: "U4" })],
    });
    const overlap = noticeCopyOf({
      code: "write_overlap", tone: "warning",
      reason: "U4 and U5 both write src/features/settings/controls; hold the new write, keep one owner, or split the paths.",
      task_id: "T1", attempt_id: "a5", bot_id: "U5", worker_thread_id: "w5",
    }, fixture);
    expect(overlap.title).toBe("Unexpected overlap · U5");
    expect(overlap.tone).toBe("wait");
    expect(overlap.body).toContain("both write src/features/settings/controls");
    expect(overlap.body).toContain("Intentional review and shared reads are not overlap");
    expect(overlap.body).toContain("nothing was deleted or stopped");
    const move = noticeCopyOf({
      code: "redistributable_work", tone: "neutral",
      reason: "Focus order can move to idle U3 (Builder) within the approved plan; 2 waiting step(s) would start sooner.",
      task_id: "T1", bot_id: "U3", worker_thread_id: null,
    }, fixture);
    expect(move.title).toBe("Remaining work can move · Focus order");
    expect(move.tone).toBe("info");
    expect(move.body).toContain("Moving active work would need a checkpoint");
    const lost = noticeCopyOf({
      code: "worker_plan_lost", tone: "warning",
      reason: "U4's local to-dos (3 unfinished) did not reappear after compaction; restore its own plan once before dependent writes.",
      task_id: "T1", attempt_id: "a4", bot_id: "U4", worker_thread_id: "w4",
    }, fixture);
    expect(lost.title).toBe("Plan lost after compaction · U4 · Focus order");
    expect(lost.tone).toBe("wait");
    expect(lost.body).toContain("Only a confirmed loss is reported");
    expect(lost.body).toContain("never replaces the worker's own plan");
  });

  it("keeps shared-task brief separate from per-step fields the session view does not carry", () => {
    const tasks = [
      task({ id: "T1", title: "Shared controls", state: "in_progress", owner_bot_name: "U2", owner_bot_id: "U2", verification: "pending",
        attempts: [
          { task_id: "a1", bot_id: "U2", bot_name: "U2", state: "succeeded", evidence: "old.log", superseded: true, writer_head: "aaaa111" },
          { task_id: "a2", bot_id: "U2", bot_name: "U2", state: "running", evidence: "keyboard-check.log", started_at: at(10, 31), superseded: false, writer_head: "e421c7abcdef" },
        ] }),
    ];
    const goal = { id: "g1", plan: { objective: "Make notification controls shared.", acceptance: "Escape returns focus.", delivery: "patch", steps: [] }, checks: ["keyboard fixture"], state: "active", attempts: [], created_at: at(10, 0), updated_at: at(10, 0) } as never;
    const detail = taskDetailModel(tasks[0]!, tasks, goal);
    expect(detail.brief).toBe("Make notification controls shared.");
    expect(detail.acceptance).toBe("Escape returns focus.");
    expect(detail.checks).toEqual(["keyboard fixture"]);
    expect(detail.plannedOwner).toBeNull();
    expect(detail.actualOwner).toBe("U2");
    expect(detail.taskRevision).toBeNull();
    expect(detail.gitCandidate).toBe("e421c7a");
    expect(detail.attempts[0]).toMatchObject({ superseded: true, evidence: "old.log" });
    expect(detail.attempts[1]).toMatchObject({ workerThreadId: null, evidence: "keyboard-check.log" });
    const noGoal = taskDetailModel(tasks[0]!, tasks, null);
    expect(noGoal.brief).toBeNull();
  });

  it("surfaces interrupted and failed workers for recovery without claiming completion", () => {
    const fixture = view({
      workers: [
        worker({ bot_id: "U2", bot_name: "U2", group: "attention", status_label: "Interrupted", worker_thread_id: "w2", last_activity_at: at(10, 58), task_id: "T1" }),
        worker({ bot_id: "U3", bot_name: "U3", group: "running", status_label: "Working" }),
      ],
      shared_tasks: [task({ id: "T1", title: "Shared controls", state: "in_progress" })],
    });
    const rows = recoveryRowsOf(fixture);
    expect(rows).toHaveLength(1);
    expect(rows[0]).toMatchObject({ name: "U2", status: "Interrupted", taskTitle: "Shared controls", lastActivity: "10:58", botId: "U2" });
    expect(WORKERS_ACTIVE(buildWorkerRows(fixture.workers, fixture.shared_tasks, Date.parse(at(11, 0)))[0]!)).toBe(true);
  });

  it("uses the additive W5 session fields for environment, workers, tasks and jobs", () => {
    const env = {
      project_name: "Atlas", trusted: true, branch: "main", baseline_head: "e421c7abcdef",
      goal_state: "active", execution_host: "local_service", execution_host_os: "macos",
      runtime_engine: "claude", runtime_name: "Claude Code", runtime_version: "2.1.0", runtime_tier: "native", runtime_installed: true,
      profile_kind: "native",
    };
    const envRows = environmentRows(env);
    const envRow = (label: string) => envRows.find((row) => row.label === label);
    expect(envRow("Execution host")).toMatchObject({ value: "Local service · this Mac" });
    expect(envRow("Runtime")).toMatchObject({ value: "Claude Code · 2.1.0 · native" });
    expect(envRow("Profile")).toMatchObject({ value: "Native engine profile" });
    expect(environmentRows({ ...env, execution_host: null, execution_host_os: null }).find((row) => row.label === "Execution host")).toMatchObject({ value: "Unknown", missing: true });
    expect(environmentRows({ ...env, runtime_installed: false }).find((row) => row.label === "Runtime")?.value).toBe("Claude Code · 2.1.0 · native · not installed");
    expect(environmentRows({ ...env, profile_kind: "acp" }).find((row) => row.label === "Profile")?.value).toBe("Orbyn-owned ACP profile");
    expect(environmentRows({ ...env, execution_host: "remote_runner", execution_host_os: "linux" }).find((row) => row.label === "Execution host")?.value).toBe("remote_runner · this Linux machine");

    const tasks = [
      task({ id: "T1", title: "Shared controls", state: "in_progress", owner_bot_id: "U2", owner_bot_name: "U2", verification: "pending",
        brief: "Focus the dialog when it opens.", write_scope: ["src/features/settings/**"], planned_role: "builder",
        planned_owner: "U2", task_revision: "rev-7", candidate_revision: "e421c7abcdef", acceptance_checks: ["npm test -- keyboard", "npm run lint"] }),
    ];
    const workers = buildWorkerRows([
      worker({
        bot_id: "U2", bot_name: "U2", role: "builder", group: "running", status_label: "Working", task_id: "T1",
        attempt_id: "a2", attempt_number: 2, elapsed_secs: 12n * 60n, context_percent: 51, cumulative_tokens: 5_800_000n,
        plan: [{ text: "Read the dialog code", status: "completed" }, { text: "Add the focus trap", status: "in_progress" }, { text: "Run the fixture", status: "pending" }],
        plan_revision: 4, plan_updated_at: at(10, 40), last_known_at: at(10, 41), approval_id: "approval-1",
        failure_event_id: "w2:9", verified_result: true, candidate_revision: "e421c7abcdef",
        worker_thread_id: "w2",
      }),
    ], tasks, Date.parse(at(10, 43)));
    expect(workers[0]).toMatchObject({
      attemptId: "a2", attemptNumber: 2, elapsed: "12 min", planRevision: 4, lastKnownAt: at(10, 41),
      approvalId: "approval-1", failureEventId: "w2:9", verifiedResult: true, candidateRevision: "e421c7abcdef",
    });
    expect(workers[0]!.plan).toHaveLength(3);
    expect(workers[0]!.planUpdatedAt).toBe(at(10, 40));

    const goal = { id: "g1", plan: { objective: "Goal objective fallback.", acceptance: "Plan acceptance.", delivery: "patch", steps: [] }, checks: ["npm test"], state: "active", attempts: [], created_at: at(9, 0), updated_at: at(10, 0) } as never;
    const detail = taskDetailModel(tasks[0]!, tasks, goal, "Goal acceptance text.");
    expect(detail).toMatchObject({
      brief: "Focus the dialog when it opens.", briefSource: "task",
      writeScope: ["src/features/settings/**"], plannedRole: "builder", plannedOwner: "U2",
      taskRevision: "rev-7", candidateRevision: "e421c7abcdef", gitCandidate: "e421c7a",
      acceptanceChecks: ["npm test -- keyboard", "npm run lint"], acceptance: "Goal acceptance text.",
    });
    const noBrief = taskDetailModel({ ...tasks[0]!, brief: null }, tasks, goal, null);
    expect(noBrief).toMatchObject({ brief: "Goal objective fallback.", briefSource: "goal", acceptance: "Plan acceptance." });
    const nothing = taskDetailModel({ ...tasks[0]!, brief: null }, tasks, null, null);
    expect(nothing).toMatchObject({ brief: null, briefSource: null, acceptance: null, taskRevision: "rev-7", plannedOwner: "U2" });

    const failed = buildJobRows([job({ task_id: "jf", title: "npm run build", state: "failed", elapsed_secs: secs(60), exit_code: 1n, failure_reason: "type error in settings.ts", output_available: false })], [], tasks)[0]!;
    expect(failed).toMatchObject({ exitCode: 1, failureReason: "type error in settings.ts", outputAvailable: false, outputTail: null, meta: "Failed" });
    expect(failed.detail).toBe("Failed · exit 1 · 1 min · type error in settings.ts · thread level");
    const preview = buildJobRows([job({ task_id: "jp", title: "vitest", state: "running", elapsed_secs: secs(120), output_available: true, output_tail: "2 passed" })], [], tasks)[0]!;
    expect(preview).toMatchObject({ outputAvailable: true, outputTail: "2 passed", meta: "2 min" });
    expect(preview.detail).toBe("Running · 2 min · thread level");
  });

  it("does not cross-match attempts across bots when worker_thread_id is null or undefined", () => {
    const tasks = [
      task({
        id: "T1",
        title: "Shared task",
        state: "in_progress",
        attempts: [
          {
            task_id: "T1",
            bot_id: "U1",
            bot_name: "U1",
            state: "running",
            superseded: false,
            started_at: at(10, 0),
            ended_at: null,
            evidence: null,
            writer_head: null,
            worker_thread_id: null,
            checkpoint: null,
          },
        ],
      }),
    ];
    const rows = buildWorkerRows(
      [worker({ bot_id: "U2", bot_name: "U2", group: "running", task_id: "T1", worker_thread_id: null })],
      tasks,
      Date.parse(at(10, 5)),
    );
    expect(rows[0]!.startedAt).toBeNull();
    expect(rows[0]!.attemptNumber).toBeNull();
  });

  it("computes finished job duration from started_at..ended_at instead of elapsed time since completion", () => {
    const now = Date.parse(at(12, 0));
    const finished = buildJobRows(
      [job({ task_id: "j-done", title: "build", state: "finished", started_at: at(10, 0), ended_at: at(10, 2), elapsed_secs: null })],
      [],
      [],
      now,
    )[0]!;
    expect(finished.duration).toBe("2 min");
    expect(finished.detail).toBe("Complete · 2 min · thread level");

    const missingStart = buildJobRows(
      [job({ task_id: "j-nostart", title: "build", state: "finished", started_at: "", ended_at: at(10, 2), elapsed_secs: null })],
      [],
      [],
      now,
    )[0]!;
    expect(missingStart.duration).toBeNull();
  });
});
