/** mock-fixture: deterministic data for the dev server and tests. Never shipped. */
import type {
  Approval,
  DeviceUsageSummary,
  EngineStatus,
  EngineTools,
  ToolEntry,
  ToolState,
  EngineUsage,
  FileDiff,
  ModelUsage,
  Project,
  Run,
  RunState,
  ScheduledTask,
  ServerInfo,
  Thread,
  UsageReport,
  WireThreadEvent,
  AgUiEvent,
  JsonValue,
  ServerSettings,
  TaskRun,
  UpdateStatus,
  WebhookDelivery,
  WorkspaceStatus,
  LimitsOverview,
} from "../src/api/types.ts";
import { multiRepoThreadId } from "./multiRepo.ts";

/** Fixed under test. In the dev server, "now" at startup, so ages read realistically. */
export const T0 = process.env.VITEST ? Date.UTC(2026, 9, 31, 9, 0, 0) : Date.now();
export const iso = (offsetSeconds: number) => new Date(T0 + offsetSeconds * 1000).toISOString();

export const info: ServerInfo = { version: "0.1.0", remote: false, platform: "macos", environment_label: "Test computer" };

export const projects: Project[] = [
  {
    id: "p-app",
    name: "orbyn-engineering-app",
    path: "/Users/dev/code/orbyn-engineering-app",
    trusted: true,
    is_git: true,
    managed: false,
    scratch: false,
    created_at: iso(-86400 * 3),
  },
  {
    id: "p-site",
    name: "marketing-site",
    path: "/Users/dev/code/marketing-site",
    trusted: true,
    is_git: true,
    managed: false,
    scratch: false,
    created_at: iso(-86400 * 2),
  },
  {
    id: "p-new",
    name: "vendor-sdk-with-a-rather-long-repository-name-for-layout",
    path: "/Users/dev/code/clients/acme/vendor-sdk-with-a-rather-long-repository-name-for-layout",
    trusted: false,
    is_git: false,
    managed: false,
    scratch: false,
    created_at: iso(-3600),
  },
];

const caps = (over: Partial<EngineStatus["capabilities"]> = {}): EngineStatus["capabilities"] => ({
  streaming: true,
  goal_control: false, decline_feedback: false,
  permission_modes: ["supervised", "auto_edits", "auto", "full_access"],
  approvals: true,
  resume: true,
  mcp: true,
  sandbox: true,
  managed: true,
  skill_delivery: ["native_plugin", "mcp_skill_server"],
  background_tasks: true,
  stop_task: true,
  steer: true,
  fork: true,
  revert: true,
  ...over,
});

export const engines: EngineStatus[] = [
  {
    id: "claude",
    name: "Claude Code",
    tier: "native",
    capabilities: caps(),
    installed: true,
    path: "/Users/dev/.local/bin/claude",
    version: "2.1.14",
    auth: "logged_in",
    installer: "npm",
    latest: "2.1.20",
    support: "tested",
    update_command: "npm install -g @anthropic-ai/claude-code",
    manual_hint: null,
    sign_in_command: "claude auth login",
    updating: false,
    problem: null,
    account: "sam@example.com",
  },
  {
    id: "codex",
    name: "Codex",
    tier: "native",
    capabilities: caps({ skill_delivery: ["native_skill_root", "mcp_skill_server"] }),
    installed: true,
    path: "/opt/homebrew/bin/codex",
    version: "0.58.0",
    auth: "logged_out",
    installer: "homebrew",
    latest: "0.58.0",
    support: "untested",
    update_command: null,
    manual_hint: "Installed outside a package manager Orbyn can prove. Update it the way you installed it.",
    sign_in_command: "codex login",
    updating: false,
    problem: null,
  },
  {
    id: "gemini",
    name: "Gemini CLI",
    tier: "acp",
    capabilities: caps({ resume: false, sandbox: false, skill_delivery: ["prompt_bootstrap"] }),
    installed: true,
    path: "/usr/local/bin/gemini",
    version: "0.9.2",
    auth: "unknown",
    installer: "unknown",
    latest: null,
    support: "below_minimum",
    update_command: null,
    manual_hint: "Update Gemini CLI with the tool you used to install it.",
    sign_in_command: null,
    updating: false,
    problem: "Version 0.9.2 is below the minimum Orbyn supports, 0.10.0.",
  },
  {
    id: "openbot",
    name: "OpenBot connector",
    tier: "agui",
    capabilities: caps({ mcp: false, sandbox: false, resume: false, skill_delivery: [] }),
    installed: true,
    path: "https://openbot.internal.example/agui",
    version: null,
    auth: "not_applicable",
    installer: "unknown",
    latest: null,
    support: "unknown",
    update_command: null,
    manual_hint: null,
    sign_in_command: null,
    updating: false,
    problem: null,
  },
  {
    id: "aider",
    name: "Aider (terminal)",
    tier: "terminal",
    capabilities: caps({
      streaming: false,
      approvals: false,
      resume: false,
      mcp: false,
      sandbox: false,
      managed: false,
      skill_delivery: [],
    }),
    installed: true,
    path: "/Users/dev/.local/bin/aider",
    version: "0.86.1",
    auth: "not_applicable",
    installer: "unknown",
    latest: null,
    support: "unknown",
    update_command: null,
    manual_hint: "Aider is a custom terminal engine. Update it yourself.",
    sign_in_command: null,
    updating: false,
    problem: null,
  },
  {
    id: "cursor",
    name: "Cursor",
    tier: "acp",
    capabilities: caps({ skill_delivery: [] }),
    installed: true,
    path: "/usr/local/bin/cursor-agent",
    version: null,
    auth: "not_applicable",
    installer: "unknown",
    latest: null,
    support: "unknown",
    update_command: null,
    manual_hint: null,
    sign_in_command: null,
    updating: false,
    problem: null,
  },
  {
    id: "deepseek",
    name: "DeepSeek",
    tier: "acp",
    capabilities: caps({ permission_modes: ["supervised", "auto_edits", "full_access"], skill_delivery: [] }),
    installed: true,
    path: "/usr/local/bin/dsh",
    version: null,
    auth: "not_applicable",
    installer: "npm",
    latest: null,
    support: "unknown",
    update_command: "npm install -g @deepseek-ai/dsh",
    manual_hint: "Install or update DeepSeek Harness with `npm i -g @deepseek-ai/dsh`, then refresh.",
    sign_in_command: null,
    updating: false,
    problem: null,
  },
  {
    id: "kimi",
    name: "Kimi Code",
    tier: "acp",
    capabilities: caps({ skill_delivery: [] }),
    installed: true,
    path: "/usr/local/bin/kimi",
    version: null,
    auth: "not_applicable",
    installer: "unknown",
    latest: null,
    support: "unknown",
    update_command: null,
    manual_hint: null,
    sign_in_command: null,
    updating: false,
    problem: null,
  },
  {
    id: "cursor-agent",
    name: "Cursor Agent",
    tier: "acp",
    capabilities: caps({ skill_delivery: [] }),
    installed: false,
    path: null,
    version: null,
    auth: "unknown",
    installer: "unknown",
    latest: null,
    support: "unknown",
    update_command: null,
    manual_hint: null,
    sign_in_command: null,
    updating: false,
    problem: "Not found on PATH.",
  },
];

const run = (id: string, threadId: string, state: RunState, offset: number, error?: string): Run => ({
  id,
  thread_id: threadId,
  state,
  error: error ?? null,
  started_at: iso(offset),
  ended_at: state === "completed" || state === "failed" || state === "cancelled" || state === "interrupted" ? iso(offset + 90) : null,
});

const baseThread = (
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

let seqCounter = 0;
const logOf = (threadId: string, runId: string, offset: number, events: AgUiEvent[]) =>
  events.map((event, at): WireThreadEvent => ({
    seq: 0,
    thread_id: threadId,
    run_id: runId,
    ts: iso(offset + at * 2),
    event: event,
  }));

export function sequence(events: WireThreadEvent[]): WireThreadEvent[] {
  seqCounter = 0;
  return events.map((event) => ({ ...event, seq: ++seqCounter }));
}

const user = (id: string, text: string): AgUiEvent[] => [
  { type: "TEXT_MESSAGE_START", messageId: id, role: "user" },
  { type: "TEXT_MESSAGE_CONTENT", messageId: id, delta: text },
  { type: "TEXT_MESSAGE_END", messageId: id },
];

const assistant = (id: string, text: string): AgUiEvent[] => [
  { type: "TEXT_MESSAGE_START", messageId: id, role: "assistant" },
  { type: "TEXT_MESSAGE_CONTENT", messageId: id, delta: text },
  { type: "TEXT_MESSAGE_END", messageId: id },
];

const reasoning = (id: string, text: string): AgUiEvent[] => [
  { type: "REASONING_MESSAGE_START", messageId: id, role: "assistant" },
  { type: "REASONING_MESSAGE_CONTENT", messageId: id, delta: text },
  { type: "REASONING_MESSAGE_END", messageId: id },
];

const tool = (id: string, name: string, args: string, result: string): AgUiEvent[] => [
  { type: "TOOL_CALL_START", toolCallId: id, toolCallName: name },
  { type: "TOOL_CALL_ARGS", toolCallId: id, delta: args },
  { type: "TOOL_CALL_END", toolCallId: id },
  { type: "TOOL_CALL_RESULT", messageId: `${id}-r`, toolCallId: id, content: result, role: "tool" },
];

/** The outcome the driver reports for a call that has no exit code: a read, an edit, a fetch. */
const succeeded = (id: string): AgUiEvent => ({ type: "CUSTOM", name: "tool.outcome", value: { toolCallId: id, outcome: "success" } });

/** A call the engine started and ended without ever answering it. */
const unanswered = (id: string, name: string, args: string): AgUiEvent[] => [
  { type: "TOOL_CALL_START", toolCallId: id, toolCallName: name },
  { type: "TOOL_CALL_ARGS", toolCallId: id, delta: args },
  { type: "TOOL_CALL_END", toolCallId: id },
];

/** The exit code the driver reports once a command ends. */
const exited = (id: string, exitCode: number): AgUiEvent => ({ type: "CUSTOM", name: "tool.finished", value: { toolCallId: id, exitCode } });

const hundredLines = Array.from({ length: 214 }, (_, at) => `  ✓ e2e/case-${String(at + 1).padStart(2, "0")}.spec.ts ${40 + (at % 9) * 7}ms`).join("\n");

const approvalSnapshot = (approval: Approval): AgUiEvent => ({
  type: "ACTIVITY_SNAPSHOT",
  messageId: `approval-${approval.id}`,
  activityType: "approval",
  content: approval as unknown as JsonValue,
  replace: true,
});

export const approvalEvent = approvalSnapshot;

const longAnswer = `The log is the source of truth. Every run event is stored in \`thread_events\` first, then broadcast, so delivery to a client is only a projection.

## How a client resumes

1. The client keeps the highest \`seq\` it has applied.
2. On reconnect it sends that value as \`Last-Event-ID\`.
3. The service replays everything after it, then follows live.

Nothing is lost, because a live subscriber is added **before** the replay query runs. Duplicates are possible at that seam, which is why the client drops a \`seq\` it has already seen.

\`\`\`rust
// Replay first, then follow live, so a reconnecting client misses nothing.
let mut live = bus.subscribe(thread_id);
let replay = store.events_after(thread_id, last_seq)?;
for event in replay.into_iter().chain(live.dedupe_after(last_seq)) {
    sink.send(event).await?;
}
\`\`\`

| Case | Result |
| --- | --- |
| Tab sleeps for an hour | Full replay from the last seq |
| Service restarts mid-run | Run becomes \`interrupted\`, stream replays to the end |
| Same event twice | Second copy is dropped by \`seq\` |

> A snapshot is not an event barrier. Only \`seq\` orders the log.

See [the AG-UI event spec](https://docs.ag-ui.com/concepts/events) for the event names. A very long path to check wrapping: \`crates/orbyn-core/src/runs/owner/fencing/compare_and_set_previous_state_transition.rs\`.
`;

const longToolOutput = Array.from(
  { length: 60 },
  (_, at) => `test approvals::tests::case_${String(at).padStart(3, "0")}_expires_open_approvals_when_the_driver_exits ... ok`,
).join("\n");

/** The mock's imported thread, for the transcript-imported scenario and its frame. */
export function importedThread(): Thread {
  return baseThread("t-imported", "p-app", "Redirect loop on logout", "claude", -240, {
    model: "claude-opus-5-5",
    source: "orbyn-transcript",
    imported_at: "2026-11-22T10:00:00Z",
  });
}

/** The imported history as ordinary log events, with no tool calls or reasoning. */
export function importedLog(): WireThreadEvent[] {
  return sequence([
    ...logOf("t-imported", "r-imported", -240, [
      { type: "RUN_STARTED", threadId: "t-imported", runId: "r-imported" },
      ...user("u1", "The logout page redirects back to itself in a loop."),
      ...assistant("a1", "The cookie is cleared after the redirect has already fired, so the next request still looks signed in. I would clear it first."),
      ...user("u2", "Do that, then check the sign-in page does the same."),
      ...assistant("a2", "Done: the cookie is cleared before the redirect, and the sign-in page already did it in that order."),
      { type: "RUN_FINISHED", threadId: "t-imported", runId: "r-imported", outcome: { type: "success" } },
    ]),
  ]);
}

export function invoiceWorkers() {
  return [
    { id: "dates", title: "Review date validation", result: "Reviewed date validation." },
    { id: "fixture", title: "Review CSV fixture", result: "CSV fixture mismatch." },
  ].map(({ id, title, result }) => {
    const threadId = `t-invoice-${id}`;
    const runId = `r-invoice-${id}`;
    const thread = baseThread(threadId, "p-app", title, "claude", -100, {
      lifecycle: { ...lifecycle(), parent_thread_id: "t-done", relation: "subagent" },
      last_run_state: "completed",
    });
    const events = sequence(logOf(threadId, runId, -118, [
      { type: "RUN_STARTED", threadId, runId },
      ...user("request", title), ...assistant("review", result),
      { type: "RUN_FINISHED", threadId, runId, outcome: { type: "success" } },
    ]));
    return { thread, events };
  });
}

/** A pair of unsuccessful edits with separate event IDs. A finished turn need not mean a successful edit. */
export function invoiceLog(withReceipt = false): WireThreadEvent[] {
  const stamp = { plan_id: "plan-t-done-1", revision: 2, constraints_masked: true };
  const receipts: AgUiEvent[] = withReceipt ? [
    { type: "CUSTOM", name: "session_plan.prepared", value: { ...stamp, attempt: 1 } },
    { type: "CUSTOM", name: "session_plan.prepared", value: { ...stamp, attempt: 2 } },
    { type: "CUSTOM", name: "session_plan.included", value: { ...stamp, attempt: 2 } },
  ] : [];
  const edit = (id: string, reason: string): AgUiEvent[] => [
    ...tool(id, "Edit", JSON.stringify({ file_path: "invoices.csv", old_string: "12/07", new_string: "2026-07-12" }), reason),
    { type: "CUSTOM", name: "tool.outcome", value: { toolCallId: id, outcome: "failure" } },
  ];
  return sequence([
    ...logOf("t-done", "r-done", -16388, [
      { type: "RUN_STARTED", threadId: "t-done", runId: "r-done" },
      ...user("request", "Check the invoice dates and verify the exported CSV."),
      ...receipts,
      ...tool("read", "Read", '{"file_path":"invoices.csv"}', "invoice,date,total"), succeeded("read"),
      ...tool("check", "Bash", '{"command":"npm test -- invoices"}', "Invoice export checks passed."), exited("check", 0),
    ]),
    ...logOf("t-done", "r-done", -132, [
      { type: "CUSTOM", name: "skill.loaded", value: {
        skill_id: "invoice-export", source: "library", digest: "7a".repeat(32),
        library_revision: "a41c9e2c0ffee0123456789abcdef0123456789a",
      } },
      ...edit("date-1", "The selected date occurs twice."),
      ...edit("date-2", "The export changed after the file was read."),
      ...assistant("report", "Two edits failed. Review the invoice dates before changing the export."),
      { type: "RUN_FINISHED", threadId: "t-done", runId: "r-done", outcome: { type: "success" } },
    ]),
  ]);
}

/** One mention, one repeated Library receipt, then distinct Device loads in a later turn. */
export function invoiceSkillsLog(): WireThreadEvent[] {
  const receipt = (skill_id: string, source: "library" | "device"): AgUiEvent => ({
    type: "CUSTOM", name: "skill.loaded", value: {
      skill_id, source, digest: (source === "library" ? "7a" : "8b").repeat(32),
      library_revision: source === "library" ? "a41c9e2c0ffee0123456789abcdef0123456789a" : null,
    },
  });
  const turn = (runId: string, start: number, request: string, loads: AgUiEvent[], report: string) =>
    logOf("t-done", runId, start, [
      { type: "RUN_STARTED", threadId: "t-done", runId },
      ...user(runId + "-request", request),
      ...loads,
      ...assistant(runId + "-reply", report),
      { type: "RUN_FINISHED", threadId: "t-done", runId, outcome: { type: "success" } },
    ]);
  return sequence([
    ...turn("r-mention", -350, "What does invoice-export cover?", [], "It covers invoice dates and CSV output."),
    ...turn("r-export", -240, "Check the invoice dates and verify the exported CSV.",
      [receipt("invoice-export", "library"), receipt("invoice-export", "library")],
      "The export contains two dates that need review."),
    ...turn("r-done", -120, "Compare the local checks.",
      [receipt("invoice-export", "device"), receipt("csv-review", "device")],
      "Both local checks flagged the date format."),
  ]);
}

/** Isolate the long Activity preview from the small session, receipt and Crew fixtures. */
export function invoiceOutcomeLog() {
  const at = (seconds: number, events: AgUiEvent[]) => logOf("t-done", seconds >= 16230 ? "r-check" : "r-done", 0, events)
    .map((event, i) => ({ ...event, ts: new Date(Date.UTC(2026, 11, 13, 9, 0, seconds + 2 * i)).toISOString() }));
  const failed = (id: string, reason: string): AgUiEvent[] => [
    ...tool(id, "Edit", '{"file_path":"invoices.csv"}', reason),
    { type: "CUSTOM", name: "tool.outcome", value: { toolCallId: id, outcome: "failure" } },
  ];
  return sequence([
    ...at(-8, [{ type: "RUN_STARTED", threadId: "t-done", runId: "r-done" },
      ...user("request", "Check the invoice dates and verify the exported CSV.")]),
    ...Array.from({ length: 529 }, (_, index) => {
      const id = `check-${index}`;
      return at(index * 30, [...tool(id, "Bash", '{"command":"npm test -- invoices"}', "Done"), exited(id, 0)]);
    }).flat(),
    ...at(16080, failed("dates-1", "The selected date occurs twice.")),
    ...at(16140, failed("dates-2", "The export changed after the file was read.")),
    ...at(16220, [{ type: "RUN_FINISHED", threadId: "t-done", runId: "r-done", outcome: { type: "success" } }]),
    ...at(16230, [{ type: "RUN_STARTED", threadId: "t-done", runId: "r-check" },
      ...user("verify", "Inspect the invoice file again.")]),
    ...["first", "second", "third"].flatMap((id, i) => at(16240 + i * 10, [
      ...tool(id, "Read", '{"path":"invoices.csv"}', "invoice,date,total"), succeeded(id),
    ])),
    ...at(16270, [...assistant("report", "Two edits failed. Review the invoice dates before changing the export."),
      { type: "RUN_FINISHED", threadId: "t-done", runId: "r-check", outcome: { type: "success" } }]),
  ]);
}

export function logs(): Record<string, WireThreadEvent[]> {
  const pending = pendingApprovals();
  const [ap1, ap2, ap3] = pending as [Approval, Approval, Approval];
  return {
    "t-approval": sequence(
      logOf("t-approval", "r-approval", -360, [
        { type: "RUN_STARTED", threadId: "t-approval", runId: "r-approval" },
        ...user("u1", "When the driver exits with an approval still open, the engine hangs. Expire it and send a denial."),
        ...reasoning("rs1", "The approval lifecycle says driver exit expires open approvals and the engine receives a denial. I should find where the driver exit is observed, then check whether the compare-and-set covers a late decision."),
        ...tool("c1", "Read", '{"path":"crates/orbyn-core/src/run_owner.rs"}', "pub struct RunOwner {\n    run_id: RunId,\n    epoch: OwnerEpoch,\n    ...\n}"),
        ...tool("c2", "Grep", '{"pattern":"expire_open","path":"crates/orbyn-core/src"}', "crates/orbyn-core/src/approvals.rs:88: pub fn expire_open(&self, run: RunId)"),
        {
          type: "ACTIVITY_SNAPSHOT",
          messageId: "plan-1",
          activityType: "plan",
          content: { steps: [
            { title: "Find where driver exit is observed", status: "completed" },
            { title: "Expire open approvals on exit", status: "in_progress" },
            { title: "Send the denial to the engine", status: "pending" },
            { title: "Add a regression test", status: "pending" },
          ] },
          replace: true,
        },
        ...assistant("a1", "`expire_open` exists but is only called on cancel. I'll call it from the exit path and add a test. I need to run the tests and edit two files."),
        {
          type: "ACTIVITY_SNAPSHOT",
          messageId: "diff-1",
          activityType: "diff",
          content: { files: [
            { path: "crates/orbyn-core/src/approvals.rs", additions: 14, deletions: 2 },
            { path: "crates/orbyn-core/src/run_owner.rs", additions: 6, deletions: 1 },
          ] },
          replace: true,
        },
        approvalSnapshot(ap1),
        approvalSnapshot(ap2),
      ]),
    ),
    "t-site-approval": sequence(
      logOf("t-site-approval", "r-site", -640, [
        { type: "RUN_STARTED", threadId: "t-site-approval", runId: "r-site" },
        ...user("u1", "Deploy a preview of the pricing page."),
        ...assistant("a1", "The build passed. Publishing the preview needs your approval."),
        approvalSnapshot(ap3),
      ]),
    ),
    "t-done": sequence([
      ...logOf("t-done", "r-done", -1900, [
        { type: "RUN_STARTED", threadId: "t-done", runId: "r-done" },
        ...user("u1", "Explain how the event log resumes after a reconnect. Include the edge cases."),
        ...reasoning("rs1", "I should read the architecture document first, then the store query."),
        ...tool("c1", "Read", '{"path":"docs/architecture.md"}', "## Event stream\n\nEvery run event is stored in `thread_events` with a per-thread `seq`, then broadcast."),
        ...tool("c2", "Bash", '{"command":"cargo test -p orbyn-core events"}', longToolOutput),
        ...assistant("a1", longAnswer),
        { type: "RUN_FINISHED", threadId: "t-done", runId: "r-done", outcome: { type: "success" } },
      ]),
    ]),
    "t-tools": sequence([
      ...logOf("t-tools", "r-tools", -1800, [
        { type: "RUN_STARTED", threadId: "t-tools", runId: "r-tools" },
        ...user("u1", "Run the tests and check the redirect still works."),
        ...tool("c1", "Bash", '{"command":"git status --short"}', " M auth/redirect.ts\n M auth/redirect.test.ts\n?? auth/next.ts"),
        exited("c1", 0),
        ...tool("c2", "Bash", JSON.stringify({ command: 'rg -n "next" auth/redirect.ts auth/session.ts' }), "auth/redirect.ts:13:  const next = req.query.next"),
        exited("c2", 0),
        ...tool("c3", "Bash", '{"command":"npm test -- --reporter=dot"}', " ✓ auth/redirect.test.ts (6)\n ✗ e2e/login.spec.ts › returns to the page after sign-in\n   AssertionError: expected \"/home\" to equal \"/settings\"\n\n Tests  1 failed | 47 passed (48)"),
        exited("c3", 1),
        ...tool("c4", "Read", '{"file_path":"/Users/dev/code/orbyn-engineering-app/auth/redirect.ts","offset":12,"limit":7}', "    12→export function after(req) {\n    13→  const next = req.query.next\n    14→  if (!next) return \"/\"\n    15→  const url = new URL(next, req.origin)\n    16→  if (url.host !== req.host) return \"/\"\n    17→  return url.pathname + url.search\n    18→}"),
        succeeded("c4"),
        ...tool("c5", "Read", '{"file_path":"/Users/dev/code/orbyn-engineering-app/auth/session.ts"}', "     1→export const session = {}"),
        succeeded("c5"),
        ...tool("c6", "Edit", JSON.stringify({ file_path: "/Users/dev/code/orbyn-engineering-app/auth/redirect.ts", old_string: '  return "/home"', new_string: '  const next = req.query.next\n  return inside(next) ? next : "/"' }), "The file has been updated."),
        succeeded("c6"),
        ...tool("c7", "Write", JSON.stringify({ file_path: "/Users/dev/code/orbyn-engineering-app/auth/next.ts", content: 'export function inside(next) {\n  if (!next) return false\n  return !next.startsWith("//")\n}' }), "File created successfully at: /Users/dev/code/orbyn-engineering-app/auth/next.ts"),
        succeeded("c7"),
        ...tool("c8", "Grep", '{"pattern":"AGENTS.md"}', "AGENTS.md:1:# Orbyn Engineering library instructions\nCLAUDE.md:3:@AGENTS.md\ndocs/agents/roles.md:14:Read AGENTS.md before you edit"),
        succeeded("c8"),
        ...tool("c9", "LS", '{"path":"/Users/dev/code/orbyn-engineering-app/auth"}', "- /Users/dev/code/orbyn-engineering-app/auth/\n  - redirect.ts\n  - redirect.test.ts\n  - session.ts"),
        succeeded("c9"),
        ...tool("c10", "WebFetch", '{"url":"https://cheatsheetseries.owasp.org/cheatsheets/Unvalidated_Redirects_and_Forwards_Cheat_Sheet.html"}', "Redirects and forwards are common. Check the destination against an allowlist."),
        succeeded("c10"),
        ...tool("c11", "mcp__orbyn-memory__find", '{"query":"login redirect","scope":"project","limit":5}', "Redirects must stay on the app's own host"),
        succeeded("c11"),
        ...tool("c12", "Bash", '{"command":"python3 -m unittest discover -s tests -v"}', hundredLines),
        exited("c12", 0),
        ...tool("c13", "Bash", '{"command":"git diff --exit-code auth/"}', ""),
        exited("c13", 0),
        ...assistant("a1", "The redirect ignored `next`. I changed it and the tests now expect the original page."),
        { type: "RUN_FINISHED", threadId: "t-tools", runId: "r-tools", outcome: { type: "success" } },
      ]),
    ]),
    "t-summary-work": sequence([
      ...logOf("t-summary-work", "r-summary-work", -1600, [
        { type: "RUN_STARTED", threadId: "t-summary-work", runId: "r-summary-work" },
        ...user("u1", "Run the tests, fix what fails and check the docs link."),
        ...tool("s1", "Read", '{"file_path":"/Users/dev/code/orbyn-engineering-app/auth/redirect.ts"}', "export function after(req) {}"),
        succeeded("s1"),
        ...tool("s2", "Read", '{"file_path":"/Users/dev/code/orbyn-engineering-app/auth/session.ts"}', "export const session = {}"),
        succeeded("s2"),
        ...tool("s3", "Read", '{"file_path":"/Users/dev/code/orbyn-engineering-app/auth/next.ts"}', "export function inside(next) {}"),
        succeeded("s3"),
        ...tool("s4", "Edit", JSON.stringify({ file_path: "/Users/dev/code/orbyn-engineering-app/auth/redirect.ts", old_string: "a", new_string: "b" }), "The file has been updated."),
        succeeded("s4"),
        ...tool("s5", "Edit", JSON.stringify({ file_path: "/Users/dev/code/orbyn-engineering-app/auth/next.ts", old_string: "a", new_string: "b" }), "The file has been updated."),
        succeeded("s5"),
        ...["npm test auth", "npm run lint", "npm run typecheck", "git diff --stat", "npm run build"].flatMap((command, at) => [
          ...tool(`s${6 + at}`, "Bash", JSON.stringify({ command }), at === 1 ? "2 problems (1 error)" : "ok"),
          exited(`s${6 + at}`, at === 1 ? 1 : 0),
        ]),
        ...["redirect", "next", "session"].flatMap((pattern, at) => [
          ...tool(`s${11 + at}`, "Grep", JSON.stringify({ pattern }), "auth/redirect.ts:13"),
          succeeded(`s${11 + at}`),
        ]),
        ...tool("s14", "WebFetch", '{"url":"https://docs.example.com/redirects"}', "Redirects and forwards"),
        succeeded("s14"),
        ...unanswered("s15", "WebFetch", '{"url":"https://docs.example.com/login"}'),
        ...assistant("a1", "The failing test is fixed. I could not confirm the docs link: the page fetch returned no result."),
        { type: "RUN_FINISHED", threadId: "t-summary-work", runId: "r-summary-work", outcome: { type: "success" } },
      ]),
    ]),
    "t-summary-outcomes": sequence([
      ...logOf("t-summary-outcomes", "r-summary-outcomes", -1500, [
        { type: "RUN_STARTED", threadId: "t-summary-outcomes", runId: "r-summary-outcomes" },
        ...user("u1", "Run the tests, the linter and the build."),
        ...tool("o1", "Bash", '{"command":"npm test auth"}', "ok"),
        exited("o1", 0),
        ...tool("o2", "Bash", '{"command":"npm run lint"}', "2 problems (1 error)"),
        exited("o2", 1),
        ...unanswered("o3", "Bash", '{"command":"git fetch origin"}'),
        ...tool("o4", "Bash", '{"command":"npm run build"}', "built"),
        ...assistant("a1", "The fetch ended without a result and the build reported no outcome, so the summary counts neither as passed."),
        { type: "RUN_FINISHED", threadId: "t-summary-outcomes", runId: "r-summary-outcomes", outcome: { type: "success" } },
      ]),
    ]),
    "t-tools-live": sequence([
      ...logOf("t-tools-live", "r-tools-live", -130, [
        { type: "RUN_STARTED", threadId: "t-tools-live", runId: "r-tools-live" },
        ...user("u1", "Run the tests."),
        ...tool("l1", "Bash", '{"command":"git status --short"}', " M auth/redirect.ts"),
        exited("l1", 0),
        { type: "TOOL_CALL_START", toolCallId: "l2", toolCallName: "Bash" },
        { type: "TOOL_CALL_ARGS", toolCallId: "l2", delta: '{"command":"python3 -m unittest discover -s tests -v"}' },
        { type: "CUSTOM", name: "tool.output", value: { toolCallId: "l2", delta: "  ✓ e2e/case-01.spec.ts 47ms\n  ✓ e2e/case-02.spec.ts 54ms\n  … e2e/case-03.spec.ts" } },
      ]),
    ]),
    "t-failed": sequence(
      logOf("t-failed", "r-failed", -3700, [
        { type: "RUN_STARTED", threadId: "t-failed", runId: "r-failed" },
        ...user("u1", "Upgrade tokio to the latest release and fix whatever breaks."),
        ...tool("c1", "Bash", '{"command":"cargo update -p tokio"}', "Updating tokio v1.40.0 -> v1.48.0"),
        { type: "TEXT_MESSAGE_START", messageId: "a1", role: "assistant" },
        { type: "TEXT_MESSAGE_CONTENT", messageId: "a1", delta: "The update applied. Three call sites use a removed" },
        { type: "RUN_ERROR", message: "Codex exited unexpectedly with status 137.", code: "engine_exit" },
      ]),
    ),
    "t-interrupted": sequence(
      logOf("t-interrupted", "r-int", -5500, [
        { type: "RUN_STARTED", threadId: "t-interrupted", runId: "r-int" },
        ...user("u1", "Backfill the missing audit rows."),
        ...assistant("a1", "Audit rows are append-only, so a backfill has to be new rows that name the gap."),
      ]),
    ),
    "t-unmanaged": sequence(
      logOf("t-unmanaged", "r-un", -7300, [
        { type: "RUN_STARTED", threadId: "t-unmanaged", runId: "r-un" },
        ...user("u1", "Rewrite the hero copy to be shorter."),
        ...assistant("a1", "Done in the terminal session. See the Terminal panel for the output."),
        { type: "RUN_FINISHED", threadId: "t-unmanaged", runId: "r-un", outcome: { type: "success" } },
      ]),
    ),
    "t-run-no-reply": sequence(
      logOf("t-run-no-reply", "r-nr", -610, [
        { type: "RUN_STARTED", threadId: "t-run-no-reply", runId: "r-nr" },
        ...user("u1", "Find out why login sends people back to /home instead of the page they were on."),
        { type: "RUN_ERROR", message: "No reply: the engine finished without answering. Send your message again.", code: "engine_failed" },
      ]),
    ),
    "t-run-session-lost": sequence(
      logOf("t-run-session-lost", "r-sl", -550, [
        { type: "RUN_STARTED", threadId: "t-run-session-lost", runId: "r-sl" },
        ...user("u1", "Find out why login sends people back to /home instead of the page they were on."),
        { type: "RUN_ERROR", message: "The engine lost this conversation.", code: "engine_failed" },
      ]),
    ),
    "t-bg-stopped": sequence(
      logOf("t-bg-stopped", "r-bs", -490, [
        { type: "RUN_STARTED", threadId: "t-bg-stopped", runId: "r-bs" },
        ...user("u1", "Start the dev server, then fix the redirect."),
        ...tool("c1", "Bash", '{"command":"pnpm dev --port 5173"}', "VITE v7 ready on http://localhost:5173"),
        ...assistant("a1", "The redirect now uses next when it points inside the app. I left the dev server and a review running."),
        { type: "CUSTOM", name: "background.stopped", value: { taskId: "b1", taskType: "local_bash", description: "pnpm dev --port 5173" } },
        { type: "CUSTOM", name: "background.stopped", value: { taskId: "b2", taskType: "local_agent", description: "Review every caller of after() in the auth module for open redirects and report any that pass the next parameter through unchecked" } },
        { type: "RUN_FINISHED", threadId: "t-bg-stopped", runId: "r-bs", outcome: { type: "success" } },
      ]),
    ),
    "t-bg-stopped-many": sequence(
      logOf("t-bg-stopped-many", "r-bm", -430, [
        { type: "RUN_STARTED", threadId: "t-bg-stopped-many", runId: "r-bm" },
        ...user("u1", "Review the redirect, check the tests, and keep the dev server and type checker running."),
        ...assistant("a1", "The redirect is fixed. The review and the other work were still running when I finished."),
        { type: "CUSTOM", name: "background.stopped", value: { taskId: "b1", taskType: "local_agent", description: "Review callers of after()" } },
        { type: "CUSTOM", name: "background.stopped", value: { taskId: "b2", taskType: "local_agent", description: "Check the login tests for stale redirects" } },
        { type: "CUSTOM", name: "background.stopped", value: { taskId: "b3", taskType: "local_bash", description: "pnpm dev --port 5173" } },
        { type: "CUSTOM", name: "background.stopped", value: { taskId: "b4", taskType: "local_bash", description: "pnpm typecheck --watch" } },
        { type: "CUSTOM", name: "background.stopped", value: { taskId: "b5", taskType: "monitor" } },
        { type: "RUN_FINISHED", threadId: "t-bg-stopped-many", runId: "r-bm", outcome: { type: "success" } },
      ]),
    ),
  };
}

export const replyEvents = (runId: string, threadId: string, prompt: string, messageId: string): AgUiEvent[] => [
  { type: "RUN_STARTED", threadId, runId },
  ...user(`u-${messageId}`, prompt),
  ...reasoning(`r-${messageId}`, "This mock run replays a fixed script so the interface can be checked without an engine."),
  ...tool(`c-${messageId}`, "Read", '{"path":"README.md"}', "# orbyn-engineering-app"),
];

export const replyText =
  "This is a **scripted reply** from the mock service. It streams in small pieces so you can check `reconnect`, ordering and cancel.\n\n- The text arrives word by word\n- Each word has its own `seq`\n\nStop the run with Cancel, or wait for it to finish.";

export const diffs: Record<string, FileDiff[]> = {
  "t-approval": [
    {
      path: "crates/orbyn-core/src/approvals.rs",
      status: "modified",
      additions: 14,
      deletions: 2,
      patch: `@@ -84,8 +84,20 @@ impl Approvals {
     /// Expires every open approval for a run and denies the engine.
-    pub fn expire_open(&self, run: RunId) {
-        self.store.expire(run);
+    pub fn expire_open(&self, run: RunId) -> Result<usize> {
+        let expired = self.store.expire_pending(run)?;
+        for approval in &expired {
+            self.notify_denied(approval)?;
+        }
+        Ok(expired.len())
     }
+
+    fn notify_denied(&self, approval: &Approval) -> Result<()> {
+        self.waiters
+            .take(&approval.id)
+            .map_or(Ok(()), |waiter| waiter.send(Decision::Deny))
+    }
 
     pub fn decide(&self, id: &ApprovalId, allow: bool) -> Result<Outcome> {
         self.store.compare_and_set(id, Pending, allow.into())
`,
    },
    {
      path: "crates/orbyn-core/src/run_owner.rs",
      status: "modified",
      additions: 6,
      deletions: 1,
      patch: `@@ -212,7 +212,12 @@ impl RunOwner {
     async fn on_driver_exit(&mut self, status: ExitStatus) -> Result<()> {
-        self.finish(status.into()).await
+        // Open approvals must not outlive the process that asked.
+        self.approvals.expire_open(self.run_id)?;
+        self.finish(status.into()).await
     }
`,
      // One hunk, fully in the index: the Changes tab turns Revert hunk and Edit a line off for it.
      hunk_staging: ["staged"],
    },
    {
      path: "crates/orbyn-core/tests/approval_expiry_with_a_long_test_file_name_to_check_row_wrapping.rs",
      status: "added",
      additions: 22,
      deletions: 0,
      patch: `@@ -0,0 +1,22 @@
+use orbyn_core::testing::harness;
+
+#[tokio::test]
+async fn driver_exit_expires_open_approvals() {
+    let run = harness().await.start_run().await;
+    let approval = run.request_approval("cargo test").await;
+    run.kill_driver().await;
+    assert_eq!(approval.state().await, ApprovalState::Expired);
+}
`,
    },
  ],
  "t-done": [],
};

export const fsTree: Record<string, { parent: string | null; entries: { name: string; is_git?: boolean }[] }> = {
  "/Users/dev": {
    parent: "/Users",
    entries: [{ name: "code" }, { name: "Documents" }, { name: "Downloads" }],
  },
  "/Users": { parent: "/", entries: [{ name: "dev" }, { name: "Shared" }] },
  "/": { parent: null, entries: [{ name: "Users" }, { name: "opt" }] },
  "/Users/dev/code": {
    parent: "/Users/dev",
    entries: [
      { name: "orbyn-engineering-app", is_git: true },
      { name: "marketing-site", is_git: true },
      { name: "payments-service", is_git: true },
      { name: "scratch" },
    ],
  },
};

/** The frozen comparison state: six recent threads, one working, 43 settled. */
export function referenceState(now: number) {
  const ago = (seconds: number) => new Date(now - seconds * 1000).toISOString();
  const project = (id: string, name: string): Project => ({
    id,
    name,
    path: `/Users/dev/code/${name}`,
    trusted: true,
    is_git: true,
    managed: false,
    scratch: false,
    created_at: ago(864000),
  });
  const refProjects = [project("rp-1", "draftdesk"), project("rp-2", "orbitkit"), project("rp-3", "ledgerline")];
  const row = (
    id: string,
    projectId: string,
    title: string,
    branch: string,
    seconds: number,
    state: RunState = "completed",
  ): Thread => ({
    id,
    project_id: projectId,
    title,
    engine: "claude",
    model: "Opus 5.5",
    cwd: `/Users/dev/code/${projectId}`,
    worktree: { path: `/Users/dev/code/${projectId}-wt/${branch}`, branch, base: "main" },
    scratch: false,
    skill_profile: null,
    active_run: null,
    last_run_state: state,
    created_at: ago(seconds + 600),
    updated_at: ago(seconds),
  });
  const started = ago(25);
  const active: Thread = {
    ...row("rt-active", "rp-1", "Add Archive Export For Drafts", "main", 18, "running"),
    active_run: { id: "rr-active", thread_id: "rt-active", state: "running", error: null, started_at: started, ended_at: null },
  };
  const refThreads: Thread[] = [
    row("rt-1", "rp-1", "Offline drafts and sync status page do", "dev/offline-drafts-sync", 7 * 60),
    row("rt-2", "rp-1", "Require sign-in before exporting", "dev/require-sign-in-export", 29 * 60),
    row("rt-3", "rp-2", "Built-in Log Viewer Filters", "dev/log-viewer-filters", 3700),
    row("rt-4", "rp-3", "Reserve ledgerline on npm for pre-release", "main", 7300),
    row("rt-5", "rp-1", "Dark Theme Report Polish", "dev/dark-report", 4 * 3600),
    row("rt-6", "rp-3", "Disk and memory check", "dev/health", 90),
    active,
    ...Array.from({ length: 43 }, (_, at) =>
      row(`rt-old-${at}`, at % 2 ? "rp-2" : "rp-3", `Settled task ${at + 1}`, "main", 2 * 86400 + at * 3600),
    ),
  ];
  const tool = (id: string, name: string): AgUiEvent => ({ type: "TOOL_CALL_START", toolCallId: id, toolCallName: name });
  const at = (seconds: number, event: AgUiEvent, seq: number): WireThreadEvent => ({
    seq,
    thread_id: "rt-active",
    run_id: "rr-active",
    ts: ago(seconds),
    event,
  });
  const events: AgUiEvent[] = [
    { type: "RUN_STARTED", threadId: "rt-active", runId: "rr-active" },
    ...user("ru1", "Add archive export to drafts with 4 parallel tasks"),
    ...reasoning("rr1", "Four independent pieces can run at the same time."),
    tool("rc1", "Export button"),
    tool("rc2", "Archive API"),
    tool("rc3", "Archive tests"),
    tool("rc4", "Archive docs"),
    ...assistant("ra1", "Okay, starting the four export tasks."),
  ];
  const stamps = [45, 45, 45, 45, 39, 35, 30, 25, 23, 21, 19, 18, 18, 18];
  const log = events.map((event, index) => at(stamps[index] ?? 18, event, index + 1));
  return { projects: refProjects, threads: refThreads, logs: { "rt-active": log } as Record<string, WireThreadEvent[]> };
}

const rev = (seed: string) => `${seed}0c1d2e3f4a5b6c7d8e9f0a1b2c3d4e5f6a7b`.slice(0, 40);

export const incoming = [
  { sha: rev("a1b2c3d"), subject: "Add statechart review guidance" },
  { sha: rev("d4e5f6a"), subject: "Tighten worktree cleanup rules" },
];

export function workspaceStatus(list: Project[], configured = true): WorkspaceStatus {
  return {
    configured,
    default_url: "https://example.com/orbyn/skills.git",
    library: configured
      ? {
          path: "/Users/dev/Library/Application Support/Orbyn/workspace",
          adopted: false,
          revision: rev("8ede3c4"),
          branch: "main",
          dirty: false,
          dirty_files: [],
          upstream: "origin/main",
          ahead: 0,
          behind: 2,
          previous_revision: rev("51fa223"),
          native_skills: true,
          problem: null,
        }
      : null,
    targets: list.map((project, at) => ({
      project_id: project.id,
      path: project.path,
      git_root: project.path,
      revision: rev(at === 0 ? "c16b80a" : "85a1821"),
      branch: "main",
      dirty: at === 1,
      worktrees:
        at === 0
          ? [
              {
                path: "/Users/dev/code/orbyn-engineering-app-wt/approval-timeout",
                branch: "approval-timeout",
                revision: rev("9c8d7e6"),
                dirty: false,
              },
            ]
          : [],
      instructions: ["AGENTS.md"],
      same_name_skills: at === 0 ? ["tdd"] : [],
      problem: null,
    })),
  };
}


export function updateStatus(behind: number): UpdateStatus {
  return {
    checked_at: new Date(T0 - 600_000).toISOString(),
    error: null,
    engines: [
      { id: "claude", current: "2.1.14", latest: "2.1.20", support: "tested", can_apply: true, blocked_reason: null },
      { id: "codex", current: "0.58.0", latest: "0.58.0", support: "untested", can_apply: false, blocked_reason: null },
    ],
    library: {
      current: rev("8ede3c4"),
      latest: rev("a1b2c3d"),
      behind,
      ahead: 0,
      dirty: false,
      incoming: behind > 0 ? incoming : [],
      can_apply: true,
      blocked_reason: null,
    },
    app: {
      current: "0.1.0",
      latest: "0.2.0",
      notes: "## Changes\n\n- Faster thread loading\n- Fixes terminal resize on Windows",
      mode: "desktop",
      phase: "available",
      release_id: "fixture-release-1",
      operation: 0,
      can_apply: true,
      blocked_reason: null,
      unconfigured: false,
    },
  };
}

export const serverSettings = (): ServerSettings => ({
  auto_settle: { after_days: null, on_merge: false, keep_pull_requests: true },
  snooze_presets: [],
  title_instructions: null,
});

export const slashCommands = [
  { name: "review", description: "Review the current diff", source: "engine" },
  { name: "clear", description: "Start with a clean context", source: "engine" },
];

export const lifecycle = (): NonNullable<Thread["lifecycle"]> => ({
  pinned_at: null,
  archived_at: null,
  settled_at: null,
  snoozed_until: null,
  unread: false,
  auto_settle: null,
  position: 0,
  parent_thread_id: null,
  relation: null,
  permission_mode: "supervised",
});

export const usageEngines = (): EngineUsage[] => {
  const days = [
    { date: iso(-86_400).slice(0, 10), tokens: 1_250_000, estimated_cost: 1.25 },
    { date: iso(0).slice(0, 10), tokens: 3_000_000, estimated_cost: 3 },
  ];
  return [
    {
      engine: "claude",
      status: "scanned",
      files_scanned: 3,
      files_skipped: 0,
      history_path: "~/.claude/projects",
      models: [
        {
          model: "claude-sonnet",
          input_tokens: 120_000,
          output_tokens: 90_000,
          cache_read_tokens: 4_000_000,
          cache_write_tokens: 40_000,
          estimated_cost: 4.25,
          cost_split: { input: 0.36, output: 1.35, cache_read: 1.2, cache_write: 1.34 },
          tiers: [{ tier: "standard", tokens: 4_250_000, estimated_cost: 4.25 }],
          unpriced_tokens: 0,
          days,
        },
      ],
      days,
    },
  ];
};

const shiftIso = (baseIso: string, deltaMs: number): string => {
  const parsed = Date.parse(baseIso);
  return Number.isNaN(parsed) ? baseIso : new Date(parsed + deltaMs).toISOString();
};

const makeMockEngine = (
  engine: string,
  historyPath: string,
  modelName: string,
  input: number,
  output: number,
  cached: number,
  cost: number | null,
  baseIso: string,
): EngineUsage => {
  const total = input + output + cached;
  const yesterdayTokens = Math.floor(total * 0.35);
  const todayTokens = total - yesterdayTokens;
  const yesterdayCost = cost === null ? null : Number((cost * 0.35).toFixed(4));
  const todayCost = cost === null ? null : Number((cost - (yesterdayCost ?? 0)).toFixed(4));
  const days = [
    { date: shiftIso(baseIso, -86_400_000).slice(0, 10), tokens: yesterdayTokens, estimated_cost: yesterdayCost },
    { date: baseIso.slice(0, 10), tokens: todayTokens, estimated_cost: todayCost },
  ];
  const model: ModelUsage = {
    model: modelName,
    input_tokens: input,
    output_tokens: output,
    cache_read_tokens: cached,
    cache_write_tokens: 0,
    estimated_cost: cost,
    cost_split: cost === null ? null : { input: cost * 0.4, output: cost * 0.4, cache_read: cost * 0.2, cache_write: 0 },
    tiers: [{ tier: "standard", tokens: total, estimated_cost: cost }],
    unpriced_tokens: cost === null ? total : 0,
    days,
  };
  return {
    engine,
    status: "scanned",
    files_scanned: 4,
    files_skipped: 0,
    history_path: historyPath,
    models: [model],
    days,
  };
};

const mergeMockEngines = (lists: readonly EngineUsage[][]): EngineUsage[] => {
  const byEngine = new Map<string, EngineUsage>();
  for (const list of lists) {
    for (const entry of list) {
      const existing = byEngine.get(entry.engine);
      if (!existing) {
        byEngine.set(entry.engine, {
          ...entry,
          models: [...entry.models],
          days: entry.days.map((day) => ({ ...day })),
        });
        continue;
      }
      const dayMap = new Map(existing.days.map((day) => [day.date, { ...day }]));
      for (const day of entry.days) {
        const prev = dayMap.get(day.date);
        if (!prev) {
          dayMap.set(day.date, { ...day });
        } else {
          prev.tokens += day.tokens;
          if (day.estimated_cost !== null) prev.estimated_cost = (prev.estimated_cost ?? 0) + day.estimated_cost;
        }
      }
      byEngine.set(entry.engine, {
        ...existing,
        files_scanned: existing.files_scanned + entry.files_scanned,
        files_skipped: existing.files_skipped + entry.files_skipped,
        models: [...existing.models, ...entry.models],
        days: [...dayMap.values()].sort((a, b) => a.date.localeCompare(b.date)),
      });
    }
  }
  return [...byEngine.values()];
};

export const usageReportForDevice = (device: string | null, nowIso: string): UsageReport | null => {
  const macScanned = nowIso;
  const linuxScanned = shiftIso(nowIso, -2 * 3_600_000);
  const winScanned = shiftIso(nowIso, -26 * 3_600_000);

  const perDevice: { summary: DeviceUsageSummary; engines: EngineUsage[] }[] = [
    {
      summary: {
        device_id: "mac-self",
        device_name: "MacBook Pro",
        os: "macos",
        is_self: true,
        scanned_at: macScanned,
        total_tokens: 6_700_000,
        total_cost: 6.35,
        engines: ["claude", "codex", "cursor"],
      },
      engines: [
        ...usageEngines(),
        makeMockEngine("codex", "~/.codex/sessions", "gpt-5.2-codex", 350_000, 150_000, 1_300_000, 2.1, macScanned),
        makeMockEngine("cursor", "~/.cursor/chats", "cursor-fast", 400_000, 250_000, 0, null, macScanned),
      ],
    },
    {
      summary: {
        device_id: "linux-ws",
        device_name: "Linux Workstation",
        os: "linux",
        is_self: false,
        scanned_at: linuxScanned,
        total_tokens: 3_950_000,
        total_cost: 3.7,
        engines: ["codex", "opencode", "pi"],
      },
      engines: [
        makeMockEngine("codex", "~/.codex/sessions", "gpt-5.2-codex", 450_000, 250_000, 1_700_000, 2.8, linuxScanned),
        makeMockEngine("opencode", "~/.opencode/history", "qwen-coder", 600_000, 300_000, 200_000, 0.9, linuxScanned),
        makeMockEngine("pi", "~/.pi/sessions", "pi-default", 300_000, 150_000, 0, null, linuxScanned),
      ],
    },
    {
      summary: {
        device_id: "win-pc",
        device_name: "Windows Desktop",
        os: "windows",
        is_self: false,
        scanned_at: winScanned,
        total_tokens: 2_400_000,
        total_cost: 6.6,
        engines: ["claude", "grok"],
      },
      engines: [
        makeMockEngine("claude", "~/.claude/projects", "claude-opus", 300_000, 200_000, 1_000_000, 5.25, winScanned),
        makeMockEngine("grok", "~/.grok/history", "grok-3", 500_000, 400_000, 0, 1.35, winScanned),
      ],
    },
  ];

  const devices = perDevice.map((entry) => entry.summary);
  if (device === null || device === "" || device === "all") {
    return {
      host_id: "mock",
      scanned_at: nowIso,
      engines: mergeMockEngines(perDevice.map((entry) => entry.engines)),
      devices,
      selected_device: "all",
    };
  }
  const matched = perDevice.find(
    (entry) => entry.summary.device_id === device || (device === "local" && entry.summary.is_self),
  );
  if (!matched) return null;
  return {
    host_id: matched.summary.device_id,
    scanned_at: matched.summary.scanned_at,
    engines: matched.engines,
    devices,
    selected_device: device,
  };
};

const effort = {
  id: "effort",
  label: "Reasoning",
  values: [
    { id: "low", label: "Low", default: false },
    { id: "medium", label: "Medium", default: true },
    { id: "high", label: "High", default: false },
  ],
};

const deepseekEffort = {
  id: "config:reasoning_effort",
  label: "Reasoning",
  values: [
    { id: "low", label: "Low", default: false },
    { id: "medium", label: "Medium", default: true },
    { id: "high", label: "High", default: false },
    { id: "max", label: "Max", default: false },
  ],
};

export const engineModels = (engine: string) => ({
  engine,
  source: "documented",
  error: null,
  fallback: false,
  checked_at: iso(0),
  models:
    engine === "deepseek"
      ? [
          {
            id: "deepseek-reasoner",
            label: "DeepSeek Reasoner",
            description: null,
            is_default: true,
            custom: false,
            options: [deepseekEffort],
          },
          {
            id: "deepseek-chat",
            label: "DeepSeek Chat",
            description: null,
            is_default: false,
            custom: false,
            options: [deepseekEffort],
          },
        ]
      : [
          { id: "sonnet", label: "Claude Sonnet", description: null, is_default: true, custom: false, options: [effort] },
          { id: "opus", label: "Claude Opus", description: null, is_default: false, custom: false, options: [effort] },
          { id: "haiku", label: "Claude Haiku", description: null, is_default: false, custom: false, options: [] },
        ],
});

/** The Pull requests page's rows in every data state, with the details the service adds. */
const listed = (
  number: number,
  title: string,
  over: Record<string, unknown> = {},
  project = "p-app",
) => ({
  project_id: project,
  pull: {
    number,
    title,
    url: "https://github.com/orbyn-dev/orbyn-engineering/pull/" + number,
    state: "open",
    head: "feat/" + title.toLowerCase().replace(/[^a-z]+/g, "-").slice(0, 14),
    base: "main",
    author: "riley",
    draft: false,
    updated_at: iso(-240),
    labels: [],
    review_state: null,
    checks_state: "pass",
    checks: { total: 4, passing: 4, failing: 0, running: 0, failing_names: [] as string[] },
    ...over,
  },
});
/** One pull request page per state, for the screens that draw each: 201 running, 202 failed, 203 review asked of you, 204 changes requested, 205 approved, 206 conflict, 207 merged, 208 closed, 209 draft, 210 opened by the signed-in person. */
export const pageStates: Record<number, { pull: Record<string, unknown>; mergeable: string; reviewers: string[]; askedYou?: boolean }> = (() => {
  const base = (number: number, over: Record<string, unknown>, mergeable = "mergeable", reviewers = ["sam"], askedYou = false) => ({
    pull: {
      number,
      title: "Return to the page people came from",
      url: "https://github.com/orbyn-dev/orbyn-engineering/pull/" + number,
      state: "open",
      head: "fix/login",
      base: "main",
      author: "riley",
      draft: false,
      updated_at: iso(-240),
      labels: [],
      review_state: null,
      checks_state: "pass",
      checks: { total: 4, passing: 4, failing: 0, running: 0, failing_names: [] as string[] },
      ...over,
    },
    mergeable,
    reviewers,
    askedYou,
  });
  const running = { checks_state: "pending", checks: { total: 4, passing: 2, failing: 0, running: 2, failing_names: [] as string[] } };
  return {
    201: base(201, running),
    202: base(202, { checks_state: "fail", checks: { total: 4, passing: 3, failing: 1, running: 0, failing_names: ["e2e (macOS)"] } }),
    203: base(203, { review_state: "review_required" }, "mergeable", ["you"], true),
    // Changes asked of the signed-in person's own pull request: the one that needs them.
    204: base(204, { review_state: "changes_requested", author: "you" }),
    205: base(205, { review_state: "approved" }),
    206: base(206, { review_state: "approved" }, "conflicting"),
    207: base(207, { state: "merged", review_state: "approved" }),
    208: base(208, { state: "closed", review_state: "approved" }),
    209: base(209, { draft: true, ...running }, "mergeable", []),
    210: base(210, { author: "you", review_state: "review_required" }),
  };
})();
export const pageChecks = (number: number) => {
  const names = ["lint", "unit", "e2e (macOS)", "e2e (Linux)"];
  const pull = pageStates[number]?.pull as { checks?: { failing: number; running: number } } | undefined;
  return names.map((name, at) => ({
    name,
    state: pull?.checks?.failing && at === 2 ? "fail" : pull?.checks?.running && at >= 2 ? "pending" : "pass",
    url: "https://github.com/orbyn-dev/orbyn-engineering/actions/runs/" + (900 + at),
    workflow: "CI",
    description: pull?.checks?.failing && at === 2 ? "login ignores unsafe next values" : null,
  }));
};
export const pageFiles = () => [
  { path: "auth/redirect.ts", previous_path: null, status: "modified", additions: 2, deletions: 1, patch: "@@ -14,4 +14,4 @@\n export function after(req) {\n-  return \"/home\"\n+  return inside(next) ? next : \"/\"\n }", viewed: false },
  { path: "auth/redirect.test.ts", previous_path: null, status: "modified", additions: 2, deletions: 2, patch: "@@ -1,2 +1,2 @@\n-old\n+new", viewed: false },
];

/** The linked pull request's forge comments: one unresolved review thread and one resolved. */
export const pullConversation = () => ({
  comments: [],
  threads: [
    {
      id: "th-redirect", resolved: false, path: "auth/redirect.ts", line: 15,
      comments: [{
        id: "c-redirect", kind: "review", author: "sam-reyes", body: "Does inside() reject //evil.com?",
        created_at: iso(-420), path: "auth/redirect.ts", line: 15,
      }],
    },
    {
      id: "th-test", resolved: true, path: "auth/redirect.test.ts", line: 8,
      comments: [{
        id: "c-test", kind: "review", author: "riley-chen", body: "Added the case for a protocol-relative next value.",
        created_at: iso(-360), path: "auth/redirect.test.ts", line: 8,
      }],
    },
  ],
});

export const pullList = () => [
  listed(142, "Return to the page people came from", {
    updated_at: iso(-240),
    review_state: "approved",
    checks_state: "fail",
    checks: { total: 4, passing: 3, failing: 1, running: 0, failing_names: ["e2e (macOS)"] },
  }),
  listed(139, "Project icon picker", {
    updated_at: iso(-7200),
    review_state: "changes_requested",
    checks_state: "fail",
    checks: { total: 5, passing: 2, failing: 3, running: 0, failing_names: ["e2e (macOS)", "e2e (Linux)", "docs build"] },
  }),
  listed(138, "Usage cost filters", {
    updated_at: iso(-18000),
    checks_state: "pending",
    checks: { total: 4, passing: 1, failing: 0, running: 2, failing_names: [] },
  }),
  listed(137, "Settings scoped rows", { updated_at: iso(-90000) }),
  listed(3, "Calendar feed token", {
    updated_at: iso(-100000),
    checks: { total: 4, passing: 2, failing: 0, running: 0, failing_names: [] },
  }, "p-site"),
  listed(131, "Rename workspace", {
    updated_at: iso(-180000),
    checks_state: "none",
    checks: { total: 2, passing: 0, failing: 0, running: 0, failing_names: [] },
  }),
  listed(136, "Flaky E2E shard", { updated_at: iso(-260000), checks_state: "none", checks: { total: 0, passing: 0, failing: 0, running: 0, failing_names: [] } }, "p-site"),
  listed(57, "Footer links", { updated_at: iso(-270000), draft: true, checks_state: "none", checks: undefined }),
];
export const pullDetails = () => [
  { project_id: "p-app", number: 142, created_at: iso(-86400), requested_reviewers: [{ name: "riley-chen", kind: "user" }, { name: "sam-reyes", kind: "user" }, { name: "marilyn", kind: "user" }], comment_count: 12, viewer_review_state: "approved" },
  { project_id: "p-app", number: 139, created_at: iso(-172800), requested_reviewers: [{ name: "riley-chen", kind: "user" }, { name: "sam-reyes", kind: "user" }, { name: "marilyn", kind: "user" }], comment_count: 3, viewer_review_state: "changes_requested" },
  { project_id: "p-app", number: 138, created_at: iso(-200000), requested_reviewers: [{ name: "riley-chen", kind: "user" }, { name: "sam-reyes", kind: "user" }, { name: "marilyn", kind: "user" }], comment_count: 1, viewer_review_state: "commented" },
  { project_id: "p-app", number: 137, created_at: iso(-300000), requested_reviewers: [{ name: "riley-chen", kind: "user" }, { name: "sam-reyes", kind: "user" }, { name: "marilyn", kind: "user" }], comment_count: 2, viewer_review_state: "dismissed" },
  { project_id: "p-site", number: 3, created_at: iso(-310000), requested_reviewers: [{ name: "orbyn-dev/web", kind: "team" }, { name: "sam-reyes", kind: "user" }, { name: "marilyn", kind: "user" }], comment_count: 5, viewer_review_state: "pending" },
  { project_id: "p-app", number: 131, created_at: iso(-400000), requested_reviewers: [{ name: "you", kind: "user" }, { name: "sam-reyes", kind: "user" }, { name: "marilyn", kind: "user" }], comment_count: 0, viewer_review_state: "none" },
  { project_id: "p-site", number: 136, created_at: iso(-500000), requested_reviewers: [{ name: "riley-chen", kind: "user" }, { name: "sam-reyes", kind: "user" }, { name: "marilyn", kind: "user" }], comment_count: 1, viewer_review_state: "none" },
  { project_id: "p-app", number: 203, requested_reviewers: [{ name: "you", kind: "user" }], comment_count: 3, viewer_review_state: "none" },
  { project_id: "p-app", number: 205, requested_reviewers: [], comment_count: 3, viewer_review_state: "approved", approval_count: 1 },
  { project_id: "p-app", number: 210, requested_reviewers: [{ name: "sam", kind: "user" }], comment_count: 3, viewer_review_state: "none" },
  // A forge that gives none of these: every cell shows an en dash.
  { project_id: "p-app", number: 57 },
];

export const pulls = () => [
  {
    project_id: "orbyn-engineering-app",
    pull: {
      number: 42,
      title: "Add approval timeouts",
      url: "https://example.com/pull/42",
      state: "open",
      head: "approval-timeout",
      base: "main",
      author: "dev",
      draft: false,
      updated_at: iso(-600),
      labels: ["bug"],
      review_state: "approved",
      checks_state: "passing",
    },
  },
];

/** Skills shown only by the development mock API. */
export const skills = [
  { name: "orbyn-workflow", category: "Workflow and planning", description: "Coordinate the stages of engineering work.", enabled: true },
  { name: "architect", category: "Engineering practice", description: "Shape interfaces and responsibilities.", enabled: true },
  { name: "tdd", category: "Engineering practice", description: "Plan and verify focused behavior tests.", enabled: true },
  { name: "orbyn-security-audit", category: "Artifact investigation and REA maintenance", description: "Review a specified design or source boundary.", enabled: true },
  { name: "stack-diagram", category: "Product design", description: "Illustrate components and their relationships.", enabled: true },
  { name: "reflect", category: "Workflow and planning", description: "Manage approved local engineering notes.", enabled: true },
  { name: "orbyn-ui-design", category: "Product design", description: "Shape product flows and interfaces.", enabled: true },
  { name: "social-preview", category: "Social content and visuals", description: "Prepare previews for an announcement.", enabled: true },
  { name: "orbyn-upstream-review", category: "Engineering practice", description: "Inspect changes in upstream references.", enabled: true },
];

/** What an engine reports as available, as the service sends it: Claude after a run, Codex when asked. */
export function engineTools(engine: string): EngineTools {
  const entry = (name: string, state: ToolState, extra: Partial<ToolEntry> = {}): ToolEntry => ({ name, state, ...extra });
  if (engine.startsWith("codex")) {
    return {
      engine, source: "check", checked_at: "2026-11-08T14:02:00Z", reported: true, incomplete: false,
      not_reported: ["builtin"],
      groups: [
        { id: "orbyn", count: 5, items: [] },
        { id: "mcp", count: 1, items: [entry("filesystem", "ready", { tools: 14, description: "Read files in the project" })] },
        { id: "connectors", count: 3, items: [
          entry("GitHub", "ready", { description: "Repositories, issues and pull requests", source: "Codex app" }),
          entry("Gmail", "needs_sign_in", { description: "Search and read mail", source: "Codex app", sign_in_url: "https://chatgpt.com/apps/gmail" }),
          entry("Google Calendar", "starting", { description: "Read your calendar", source: "Codex app" }),
        ] },
        { id: "plugins", count: 1, items: [entry("orbyn-skills", "ready", { description: "3 commands" })] },
        { id: "skills", count: 39, items: [] },
      ],
    };
  }
  return {
    engine, source: "check+run", checked_at: "2026-11-08T14:02:00Z", reported: true, incomplete: false, not_reported: [],
    groups: [
      { id: "builtin", count: 3, items: ["Bash", "Read", "Edit"].map((name) => entry(name, "ready")) },
      { id: "orbyn", count: 5, items: [] },
      { id: "mcp", count: 2, items: [
        entry("github", "ready", { tools: 26, description: "Repos, issues and pull requests" }),
        entry("postgres-dev", "failed", { description: "Read-only queries on the dev database", reason: "Couldn’t start. Command not found.", detail: "Command not found: pg-mcp" }),
      ] },
      { id: "connectors", count: 2, items: [
        entry("Vercel", "ready", { description: "Deployments and logs", source: "claude.ai connector" }),
        entry("Google Drive", "needs_sign_in", { description: "Search and read your Drive files", source: "claude.ai connector", sign_in_url: "https://claude.ai/settings/connectors" }),
      ] },
      { id: "plugins", count: 1, items: [entry("orbyn-skills", "ready", { description: "3 commands · 2 agents" })] },
      { id: "skills", count: 39, items: [] },
    ],
  };
}

/** What GET /api/limits answers on the Limits scenarios: only Codex gives a window (the driver's own Claude windows are never drawn). */
export function limits(scenario: string, checkedAt: string): LimitsOverview {
  const window = (id: string, label: string, minutes: number, used: number, resetsInSeconds: number) => ({
    id, label, used_percent: used, window_minutes: minutes, resets_at: iso(resetsInSeconds),
  });
  const claude = {
    engine: "claude", checked_at: checkedAt, limits: {}, plan: "Personal",
    windows: [window("five_hour", "5 hours", 300, 41, 4800)],
  };
  const codex = (...windows: ReturnType<typeof window>[]) => ({ engine: "codex", checked_at: checkedAt, limits: {}, plan: null, windows });
  const weekly = window("secondary", "7 days", 10080, 62, 3 * 86_400);
  switch (scenario) {
    case "limits-near":
      return { pooled: [], engines: [claude, codex(window("primary", "5 hours", 300, 93, 38 * 60), weekly)], unavailable: [] };
    case "limits-reached":
      return { pooled: [], engines: [claude, codex(window("primary", "5 hours", 300, 100, 62 * 60), { ...weekly, used_percent: 71 })], unavailable: [] };
    case "limits-signedout":
      return { pooled: [], engines: [claude], unavailable: [{ engine: "codex", reason: "Not signed in." }] };
    case "limits-error":
      return { pooled: [], engines: [], unavailable: [{ engine: "codex", reason: "The engine did not answer." }] };
    case "limits-claude":
      return { pooled: [], engines: [claude], unavailable: [] };
    case "limits-providers":
      return { pooled: [], engines: [], unavailable: [] };
    default:
      return { pooled: [], engines: [claude, codex(weekly)], unavailable: [] };
  }
}

/**
 * DEV AND TEST ONLY: the "codemode" scenario's thread log (docs/code-mode.md). It replaces the log of t-approval with a search, a
 * describe, a finished run, a run that paused on an approval, and the approval itself with a `via`. The run records behind
 * them are in mock/codemode.ts. The approval's `via` is display-only and not on the wire yet.
 */
export function codeModeLog(): WireThreadEvent[] {
  const server = "mcp__orbyn_engineering__";
  const script = ["const all = await tools.orbyn_thread_list({});", "const failed = [];", "for (const t of all) {", "  const r = await tools.orbyn_thread_read({ thread_id: t.id });", '  if (r.status === "failed") failed.push(t.id);', "}", "console.log(failed.length + ' of ' + all.length + ' failed');", "await tools.orbyn_thread_send({ thread_id: failed[0], prompt: 'Re-run the failing test and report back.' });", "return failed;"].join("\n");
  const first = (id: string, runId: string, status: "completed" | "paused") =>
    tool(id, `${server}orbyn_code_run`, JSON.stringify({ code: script }), JSON.stringify(status === "completed" ? { status, runId, result: ["t_52"], logs: ["1 of 3 failed"] } : { status, runId, pending: [{ tool: "orbyn_thread_send", call: 5 }] }));
  return sequence(
    logOf("t-approval", "r-approval", -360, [
      { type: "RUN_STARTED", threadId: "t-approval", runId: "r-approval" },
      ...user("u1", "Find the threads that failed and ask the first one to re-run its test."),
      ...assistant("a0", "I will check every thread with one script instead of one call each."),
      ...tool("c1", `${server}orbyn_code_search`, '{"query":"send a message to a thread","detail":"summary","limit":10}', JSON.stringify({ results: [{ path: "orbyn_thread_send", description: "Queue a message on a thread." }, { path: "orbyn_thread_search", description: "Threads in this project matching every word." }] })),
      ...tool("c2", `${server}orbyn_code_describe`, '{"paths":["orbyn_thread_send","orbyn_thread_sned"]}', JSON.stringify({ declarations: ["/** Queue a message on a thread. */\ndeclare function orbyn_thread_send(args: {\n  thread_id: string;\n  prompt: string;\n}): Promise<unknown>;"], unknown: ["orbyn_thread_sned"] })),
      ...first("c3", "run_done", "completed"),
      ...first("c4", "run_paused", "paused"),
      codeModeApprovalSnapshot(),
    ]),
  );
}

const codeModeApprovalSnapshot = (): AgUiEvent => approvalSnapshot(codeModeApproval());

/** MOCK ONLY: the pending approval an inner call of the paused run asked for, with the `via` the backend will add. */
export function codeModeApproval(): Approval {
  return {
    id: "ap-code",
    thread_id: "t-approval",
    run_id: "r-approval",
    kind: "tool",
    summary: "Use orbyn_project_create in /Users/dev/code/orbyn-planner-experiments",
    detail: { tool: "orbyn_project_create", folder: "/Users/dev/code/orbyn-planner-experiments", name: "Planner experiments", options: { git_init: true, template: "empty" }, files: ["README.md", "notes/ideas.md"] },
    state: "pending",
    decided_by: null,
    decided_at: null,
    created_at: iso(-60),
    via: { code_run: "run_paused", call: 5, script_sha256: "3f9a1c8d2b7e4f60a1b2c3d4e5f60718293a4b5c6d7e8f9012345678901e07" },
  } as Approval;
}
