/** mock-fixture: deterministic thread, task, and approval fixtures. Never shipped. */
import type { Approval, Run, RunState, ScheduledTask, TaskRun, Thread, WebhookDelivery } from "../../src/api/types.ts";
import { multiRepoThreadId } from "../multiRepo.ts";
import { iso, lifecycle, projects } from "./core.ts";

const run = (id: string, threadId: string, state: RunState, offset: number, error?: string): Run => ({
  id,
  thread_id: threadId,
  state,
  error: error ?? null,
  started_at: iso(offset),
  ended_at: state === "completed" || state === "failed" || state === "cancelled" || state === "interrupted" ? iso(offset + 90) : null,
});

export const baseThread = (
  id: string,
  projectId: string,
  title: string,
  engine: string,
  offset: number,
  over: Partial<Thread> = {},
): Thread => ({
  id,
  project_id: projectId,
  title,
  engine,
  model: null,
  cwd: projects.find((p) => p.id === projectId)?.path ?? "/",
  worktree: null,
  skill_profile: null,
  active_run: null,
  last_run_state: null,
  scratch: false,
  created_at: iso(offset - 600),
  updated_at: iso(offset),
  lifecycle: lifecycle(),
  ...over,
});

const manyTitles = [
  "Tidy CI matrix",
  "Bump Rust toolchain",
  "Explain run fencing",
  "Trace audit writes",
  "Fix clippy warnings",
  "Port path handling to Windows",
  "Review migration order",
  "Write store tests",
  "Add policy glob tests",
  "Drop unused feature flags",
  "Update release notes",
  "Check WAL checkpointing",
  "Refactor engine probe",
  "Trim startup logs",
  "Rename skill profile field",
  "Add terminal resize test",
  "Document tray behaviour",
  "Investigate flaky SSE test",
  "Cut 0.1.0 candidate",
  "Remove dead fixtures",
  "Harden origin checks",
  "Sort audit by id",
  "Measure SQLite writes",
  "Clean worktree on delete",
];

export function threads(): Thread[] {
  const list: Thread[] = [
    baseThread("t-approval", "p-app", "Add approval timeout handling to the run owner", "claude", -300, {
      model: "claude-opus-5-5",
      cwd: "/Users/dev/code/orbyn-engineering-app-wt/approval-timeout",
      active_run: run("r-approval", "t-approval", "awaiting_approval", -360),
      last_run_state: "awaiting_approval",
      worktree: {
        path: "/Users/dev/code/orbyn-engineering-app-wt/approval-timeout",
        branch: "approval-timeout",
        base: "main",
      },
    }),
    baseThread("t-done", "p-app", "Explain how the event log resumes", "claude", -1800, {
      last_run_state: "completed",
      model: "claude-opus-5-5",
    }),
    baseThread("t-tools", "p-app", "Tool call states", "claude", -1700, {
      last_run_state: "completed",
      model: "claude-opus-5-5",
    }),
    baseThread("t-summary-work", "p-app", "Summaries by action", "claude", -1600, {
      last_run_state: "completed",
      model: "claude-opus-5-5",
    }),
    baseThread("t-summary-outcomes", "p-app", "Summaries, four outcomes", "claude", -1500, {
      last_run_state: "completed",
      model: "claude-opus-5-5",
    }),
    baseThread("t-tools-live", "p-app", "Tool calls, running", "claude", -120, {
      active_run: run("r-tools-live", "t-tools-live", "running", -130),
      last_run_state: "running",
      model: "claude-opus-5-5",
    }),
    baseThread("t-failed", "p-app", "Upgrade tokio and fix the fallout", "codex", -3600, {
      last_run_state: "failed",
    }),
    baseThread("t-run-no-reply", "p-app", "Fix login redirect", "claude", -600, {
      last_run_state: "failed",
      model: "claude-opus-5-5",
    }),
    baseThread("t-run-session-lost", "p-app", "Fix login redirect", "claude", -540, {
      last_run_state: "failed",
      model: "claude-opus-5-5",
    }),
    baseThread("t-bg-stopped", "p-app", "Fix login redirect", "claude", -480, {
      last_run_state: "completed",
      model: "claude-opus-5-5",
    }),
    baseThread("t-bg-stopped-many", "p-app", "Keep the checks running", "claude", -420, {
      last_run_state: "completed",
      model: "claude-opus-5-5",
    }),
    baseThread("t-interrupted", "p-app", "Backfill audit rows after crash", "claude", -5400, {
      last_run_state: "interrupted",
    }),
    baseThread("t-unmanaged", "p-site", "Rewrite hero copy with aider", "aider", -7200, {
      last_run_state: "completed",
    }),
    baseThread("t-site-approval", "p-site", "Push a preview of the pricing page", "claude", -600, {
      active_run: run("r-site", "t-site-approval", "awaiting_approval", -640),
      last_run_state: "awaiting_approval",
    }),
    baseThread("t-empty", "p-site", "New thread", "claude", -9000),
    // A multi-repository thread (docs/multi-repo.md): the one the Repos chip and its dialog draw in the dev mock.
    baseThread(multiRepoThreadId, "p-app", "Apply the login redirect fix in two repositories", "claude", -2000, {
      model: "claude-opus-5-5",
      cwd: "/Users/dev/Library/Application Support/Orbyn/threads/t-multi-repo",
      last_run_state: "completed",
    }),
  ];
  manyTitles.forEach((title, at) => {
    list.push(
      baseThread(`t-many-${at}`, "p-app", title, at % 3 === 0 ? "codex" : "claude", -10000 - at * 3600, {
        last_run_state: at % 7 === 3 ? "failed" : at % 11 === 5 ? "cancelled" : "completed",
      }),
    );
  });
  return list;
}

/** A task's last firings, newest first, one of each outcome the service reports. */
export function taskRuns(taskId: string): TaskRun[] {
  const run = (at: number, minutes: number | null, outcome: string, extra: Partial<TaskRun> = {}): TaskRun => ({
    id: `${taskId}-run-${-at}`, task_id: taskId, source: "schedule", started_at: iso(at * 86400),
    ended_at: minutes === null ? null : iso(at * 86400 + minutes * 60), outcome, thread_id: minutes === null ? null : `${taskId}-thread-${-at}`, error: null, ...extra,
  });
  return [
    run(1, null, "queued"),
    run(0, 6, "running", { ended_at: null }),
    run(-1, 9, "completed"),
    run(-2, 4, "failed", { error: "The agent stopped." }),
    run(-3, 2, "cancelled"),
    run(-4, 11, "interrupted"),
    run(-5, null, "refused", { error: "webhook answer 401" }),
    run(-6, null, "skipped", { error: "limit window 92% used" }),
  ];
}

/** What reached a webhook: a known sender, one the service only knows by its User-Agent, and one with none. */
export function webhookDeliveries(taskId: string): WebhookDelivery[] {
  const one = (id: string, status: string, at: number, extra: Partial<WebhookDelivery> = {}): WebhookDelivery => ({
    id, task_id: taskId, status, received_at: iso(at), headers: {}, body: "{}", prompt: null, thread_id: null, ...extra,
  });
  return [
    one("dlv-1", "accepted", -600, { from: "GitHub", thread_id: "t-done" }),
    one("dlv-2", "filtered", -3600, { from: "GitLab" }),
    one("dlv-3", "bad_signature", -90000, { from: `Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36 Edg/124.0` }),
    one("dlv-4", "duplicate", -90600),
  ];
}

/** How many conversations each engine keeps in its own history folder. */
export const nativeSessionCounts: Record<string, number> = { claude: 12, codex: 6 };

export function scheduledTasks(): ScheduledTask[] {
  return [
    {
      id: "task-review",
      project_id: "p-app",
      thread_id: "t-approval",
      name: "Daily review",
      prompt: "Review the open changes.",
      engine: "claude",
      schedule: { kind: "interval", every_minutes: 30, time: null, weekdays: [], utc_offset_minutes: 0, only_on_success: false },
      enabled: true,
      signature: null,
      has_secret: false,
      filters: [],
      dedupe: null,
      max_age_seconds: null,
      timestamp_path: null,
      next_run_at: iso(600),
      last_run_at: iso(-1200),
      last_status: "started",
      created_at: iso(-86400),
    },
    {
      id: "task-hook",
      project_id: "p-app",
      thread_id: "t-approval",
      name: "Incoming hook",
      prompt: "Handle the webhook.",
      engine: "claude",
      schedule: { kind: "webhook", every_minutes: null, time: null, weekdays: [], utc_offset_minutes: 0, only_on_success: false },
      enabled: false,
      signature: null,
      has_secret: false,
      filters: [],
      dedupe: null,
      max_age_seconds: null,
      timestamp_path: null,
      next_run_at: null,
      last_run_at: null,
      last_status: "never",
      created_at: iso(-86400),
    },
    {
      id: "task-elsewhere",
      project_id: "p-app",
      thread_id: "t-done",
      name: "Explain the event log",
      prompt: "Explain how the event log resumes.",
      engine: "claude",
      schedule: { kind: "fixed_time", every_minutes: null, time: "09:00", weekdays: [1, 2, 3, 4, 5], utc_offset_minutes: 0, only_on_success: false },
      enabled: true,
      signature: null,
      has_secret: false,
      filters: [],
      dedupe: null,
      max_age_seconds: null,
      timestamp_path: null,
      next_run_at: null,
      last_run_at: null,
      last_status: "never",
      created_at: iso(-86400),
    },
  ];
}

export function pendingApprovals(): Approval[] {
  return [
    {
      id: "ap-1",
      thread_id: "t-approval",
      run_id: "r-approval",
      kind: "command",
      summary: "Run the core test suite",
      detail: { command: "cargo test -p orbyn-core approval", cwd: "/Users/dev/code/orbyn-engineering-app-wt/approval-timeout" },
      state: "pending",
      decided_by: null,
      decided_at: null,
      via: null,
      created_at: iso(-320),
    },
    {
      id: "ap-2",
      thread_id: "t-approval",
      run_id: "r-approval",
      kind: "file_change",
      summary: "Edit 2 files in crates/orbyn-core",
      detail: { paths: ["crates/orbyn-core/src/approvals.rs", "crates/orbyn-core/src/run_owner.rs"] },
      state: "pending",
      decided_by: null,
      decided_at: null,
      via: null,
      created_at: iso(-300),
    },
    {
      id: "ap-3",
      thread_id: "t-site-approval",
      run_id: "r-site",
      kind: "network",
      summary: "Publish a preview deployment",
      detail: { url: "https://preview.example.com/deploy", method: "POST" },
      state: "pending",
      decided_by: null,
      decided_at: null,
      via: null,
      created_at: iso(-620),
    },
  ];
}

/** The mock's imported thread, for the transcript-imported scenario and its frame. */
export function importedThread(): Thread {
  return baseThread("t-imported", "p-app", "Redirect loop on logout", "claude", -240, {
    model: "claude-opus-5-5",
    source: "orbyn-transcript",
    imported_at: "2026-11-22T10:00:00Z",
  });
}
