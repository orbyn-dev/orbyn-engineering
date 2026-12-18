// DEVELOPMENT ONLY. Preview frames for the Crew session panel, direct bot composer, to-dos,
// execution explanation and Explain Search. Fixtures are invented and match the committed design
// frames (session-panel, crew-direct-stopped, crew-todos-expanded, crew-context, crew-search-all-chats).
import { allChatsSearchRoute } from "./crewSearchFrames.mjs";

const minutesAgo = (minutes) => new Date(Date.now() - minutes * 60_000).toISOString();
export const after = (hour, minute, second = 0) => new Date(2026, 11, 16, hour, minute, second).toISOString();

const planSteps = [
  { title: "Read the dialog code and keyboard fixture", status: "completed" },
  { title: "Audit the current focus order", status: "completed" },
  { title: "Map Escape and close behaviour", status: "completed" },
  { title: "Add the focus trap to the settings dialog", status: "in_progress" },
  { title: "Update the keyboard handler for Escape", status: "pending" },
  { title: "Verify Escape returns focus to the trigger", status: "pending" },
  { title: "Check the narrow dialog layout", status: "pending" },
  { title: "Run the keyboard fixture for the current revision", status: "pending" },
  { title: "Compare with the settings dialog", status: "pending" },
  { title: "Report evidence and open questions to Chief", status: "pending" },
];

const threadContext = {
  at: minutesAgo(4),
  schema: 1,
  attempt_id: "run-chief",
  engine: "claude",
  context_sent: true,
  after_compaction: false,
  instructions_complete: true,
  omitted: [],
  required_restored: [],
  sources: [
    { kind: "instruction", name: "AGENTS.md", origin: "checkout", evidence: "included_by_orbyn", version: "9f2c00000000000041be", bytes: 4200, included: true },
    { kind: "context", name: "orbyn_context", origin: "orbyn", evidence: "included_by_orbyn", version: "c14d0000000000005a78", bytes: 2000, included: true },
    { kind: "provider", name: "provider_context", origin: "claude", evidence: "unknown", note: "The provider owns its prompt and reports no delivery receipt; inclusion by Orbyn is not confirmation that a provider delivered or the model applied it." },
  ],
};

const workerContext = {
  at: after(10, 8, 15),
  schema: 1,
  attempt_id: "run-1",
  engine: "claude",
  context_sent: true,
  after_compaction: true,
  instructions_complete: false,
  omitted: ["docs/CLAUDE.md"],
  required_restored: ["instructions", "brief", "orbyn_context"],
  sources: [
    { kind: "instruction", name: "AGENTS.md", origin: "checkout", evidence: "available", version: "9f2c00000000000041be", bytes: 1200, included: true },
    { kind: "instruction", name: "AGENTS.md", origin: "checkout", evidence: "available", version: "4b81000000000000cd2f", bytes: 800, included: true },
    { kind: "instruction", name: "CLAUDE.md", origin: "checkout", evidence: "unknown", version: "1234567890abcdef", bytes: 900, included: false },
    { kind: "context", name: "orbyn_context", origin: "orbyn", evidence: "included_by_orbyn", version: "c14d0000000000005a78", bytes: 1600, included: true },
    { kind: "brief", name: "attempt_brief", origin: "crew", evidence: "included_by_orbyn", version: "7e0a00000000000092f1", bytes: 900, included: true },
    { kind: "skills", name: "selected_skills", origin: "skills_inventory", evidence: "selected", version: "0d3f0000000000008b64", count: 12, required: ["orbyn-ui-design"] },
    { kind: "provider", name: "provider_context", origin: "claude", evidence: "unknown", note: "The provider owns its prompt and reports no delivery receipt; inclusion by Orbyn is not confirmation that a provider delivered or the model applied it." },
  ],
};

// After the committed checkpoint: two steps change state and one is added, all bot-local.
const planStepsAfter = planSteps
  .map((step, index) =>
    index === 3 ? { ...step, status: "completed" }
      : index === 4 ? { ...step, status: "in_progress" }
        : index === 5 ? { ...step, status: "completed" }
          : step)
  .concat([{ title: "Document shared controls", status: "pending" }]);

export const sessionFixture = {
  thread_id: "t-approval",
  project_id: "p-app",
  generated_at: minutesAgo(0),
  goal_acceptance: "Escape closes the dialog and returns focus to the trigger.",
  context: threadContext,
  questions: [
    {
      id: "q-approval", thread_id: "w-build", worker_thread_id: "w-build", task_id: "T-controls", state: "pending",
      asked_at: minutesAgo(2), decided_at: null, answer_option_labels: [],
      prompts: [{
        header: "Command approval", question: "Run cargo test -p orbyn-core approval in the worktree?",
        options: ["Allow once", "Always allow this command", "Deny"], multi_select: false, allow_other: false, secret: false,
      }],
    },
    {
      id: "q-keyboard", thread_id: "w-build", worker_thread_id: "w-build", task_id: "T-controls", state: "answered",
      asked_at: minutesAgo(6), decided_at: minutesAgo(5), answer_option_labels: ["Dialog focus trap", "Escape returns focus"],
      prompts: [{
        header: "Scope", question: "Which keyboard checks should run for this revision?",
        options: ["Dialog focus trap", "Narrow layout", "Escape returns focus"], multi_select: true, allow_other: true, secret: false,
      }],
    },
    {
      id: "q-passcode", thread_id: "w-build", worker_thread_id: "w-build", task_id: "T-controls", state: "answered",
      asked_at: minutesAgo(9), decided_at: minutesAgo(8), answer_option_labels: [],
      prompts: [{
        header: "Sign-in", question: "Enter the staging passcode to verify the dialog",
        options: [], multi_select: false, allow_other: false, secret: true,
      }],
    },
    {
      id: "q-review", thread_id: "w-review", worker_thread_id: "w-review", task_id: "T-keyboard", state: "answered",
      asked_at: minutesAgo(20), decided_at: minutesAgo(18), answer_option_labels: ["Pass"],
      prompts: [{
        header: "Review", question: "Does the keyboard check pass for the current candidate?",
        options: ["Pass", "Needs changes"], multi_select: false, allow_other: false, secret: false,
      }],
    },
    {
      id: "q-research", thread_id: "w-research", worker_thread_id: "w-research", task_id: null, state: "expired",
      asked_at: minutesAgo(30), decided_at: minutesAgo(28), answer_option_labels: [],
      prompts: [{
        header: "Data source", question: "Which changelog should the summary use?",
        options: ["Latest release", "Unreleased"], multi_select: false, allow_other: true, secret: false,
      }],
    },
    {
      id: "q-plan", thread_id: "t-approval", worker_thread_id: null, task_id: null, state: "dismissed",
      asked_at: minutesAgo(40), decided_at: minutesAgo(39), answer_option_labels: [],
      prompts: [{
        header: "Plan", question: "Should the migration note be included?",
        options: ["Yes", "No"], multi_select: false, allow_other: false, secret: false,
      }],
    },
  ],
  deliverables: [
    {
      path: "src/features/settings/controls/keyboard.ts", task_id: "T-controls", attempt_id: "T-controls",
      producing_bot_id: "build", producing_bot_name: "U2 · Builder", revision: "e421c7abcdef0123456789",
      digest: "a".repeat(64), size: 1840, state: "verified", evidence: "keyboard check",
      selected_by: "person", selected_at: minutesAgo(12), last_seen_at: null,
    },
    {
      path: "docs/shared-controls.md", task_id: "T-controls", attempt_id: "T-controls",
      producing_bot_id: "design", producing_bot_name: "U1 · Designer", revision: "e421c7abcdef0123456789",
      digest: "b".repeat(64), size: 920, state: "changed", current_digest: "c".repeat(64), current_size: 1010,
      selected_by: "person", selected_at: minutesAgo(11), last_seen_at: null,
    },
    {
      path: "fixtures/keyboard/missing.json", task_id: "T-keyboard", attempt_id: "T-keyboard",
      producing_bot_id: "review", producing_bot_name: "U3 · Reviewer", revision: "e421c7abcdef0123456789",
      digest: "d".repeat(64), size: 320, state: "missing",
      selected_by: "person", selected_at: minutesAgo(10), last_seen_at: minutesAgo(5),
    },
    {
      path: "docs/moved-guide.md", task_id: "T-controls", attempt_id: "T-controls",
      producing_bot_id: "build", producing_bot_name: "U2 · Builder", revision: "e421c7abcdef0123456789",
      digest: "e".repeat(64), size: 640, state: "moved", moved_to: "docs/guides/keyboard.md",
      selected_by: "person", selected_at: minutesAgo(9), last_seen_at: minutesAgo(4),
    },
    {
      path: "src/features/settings/controls/narrow.ts", task_id: "T-controls", attempt_id: "T-controls",
      producing_bot_id: "chief", producing_bot_name: "Chief of Staff", revision: "e421c7abcdef0123456789",
      digest: "f".repeat(64), size: 420, state: "presented", evidence: null,
      selected_by: "chief", selected_at: minutesAgo(3), last_seen_at: null,
    },
  ],
  environment: {
    project_name: "Atlas", trusted: true, branch: "main", baseline_head: "e421c7abcdef0123456789",
    goal_state: "active", execution_host: "local_service", execution_host_os: "macos",
    runtime_engine: "claude", runtime_name: "Claude Code", runtime_version: "2.1.0", runtime_tier: "native", runtime_installed: true,
    profile_kind: "native",
  },
  workers: [
    {
      bot_id: "review", bot_name: "U3", role: "reviewer", group: "attention", status_label: "Needs permission",
      queue_depth: 0, source: "channel", last_activity_at: minutesAgo(2), worker_thread_id: "w-review", task_id: "T-keyboard",
      attempt_id: "T-keyboard", attempt_number: 1, approval_id: "approval-keyboard-7", failure_event_id: "w-review:7",
      last_known_at: minutesAgo(2), plan: [{ text: "Read the keyboard fixture", status: "in_progress" }], plan_revision: 1,
    },
    {
      bot_id: "build", bot_name: "U2", role: "builder", group: "running", status_label: "Working",
      queue_depth: 0, source: "channel", context_percent: 51, cumulative_tokens: 5800000, mode: "supervised",
      last_activity_at: minutesAgo(1), worker_thread_id: "w-build", task_id: "T-controls",
      attempt_id: "T-controls", attempt_number: 2, elapsed_secs: 720,
      plan: planSteps, plan_revision: 3, plan_updated_at: minutesAgo(1), last_known_at: minutesAgo(1),
      verified_result: false, candidate_revision: "e421c7abcdef0123456789",
      context: workerContext,
    },
    {
      bot_id: "research", bot_name: "U4", role: "researcher", group: "waiting", status_label: "Waiting for U2",
      queue_depth: 0, source: "channel", last_activity_at: minutesAgo(8), worker_thread_id: "w-research",
      last_known_at: minutesAgo(8),
    },
  ],
  shared_tasks: [
    {
      id: "T-controls", title: "Shared controls", kind: "work", state: "in_progress", depends_on: [], blocked_by: [],
      owner_bot_id: "build", owner_bot_name: "U2", verification: "pending",
      brief: "Make the notification controls shared with the team, with keyboard access.",
      write_scope: ["src/features/settings/**", "src/features/notifications/**", "src/features/settings/controls/narrow.ts"], planned_role: "builder", planned_owner: "U2",
      task_revision: "rev-12", candidate_revision: "e421c7abcdef0123456789",
      acceptance_checks: ["npm test -- keyboard", "npm run lint"],
      attempts: [
        {
          task_id: "T-controls", bot_id: "build", bot_name: "U2", state: "running",
          worker_thread_id: "w-build", started_at: minutesAgo(12), ended_at: null,
          evidence: null, superseded: false, writer_head: "e421c7abcdef0123456789",
        },
      ],
    },
    { id: "T-keyboard", title: "Keyboard check", kind: "check", state: "blocked", depends_on: ["T-controls"], blocked_by: ["T-controls"], owner_bot_id: null, owner_bot_name: null, verification: "not_required", planned_role: "tester", acceptance_checks: ["npm test -- keyboard"], attempts: [] },
    { id: "T-focus", title: "Focus order review", kind: "review", state: "blocked", depends_on: ["T-controls"], blocked_by: ["T-controls"], owner_bot_id: null, owner_bot_name: null, verification: "not_required", attempts: [] },
    { id: "T-escape", title: "Escape behaviour review", kind: "review", state: "blocked", depends_on: ["T-controls"], blocked_by: ["T-controls"], owner_bot_id: null, owner_bot_name: null, verification: "not_required", attempts: [] },
    { id: "T-integrate", title: "Integration", kind: "work", state: "blocked", depends_on: ["T-controls"], blocked_by: ["T-controls"], owner_bot_id: null, owner_bot_name: null, verification: "not_required", attempts: [] },
    { id: "T-final", title: "Final check", kind: "check", state: "blocked", depends_on: ["T-controls"], blocked_by: ["T-controls"], owner_bot_id: null, owner_bot_name: null, verification: "not_required", attempts: [] },
    {
      id: "T-read", title: "Read dialog code", kind: "work", state: "completed", depends_on: [], blocked_by: [],
      owner_bot_id: "build", owner_bot_name: "U2", verification: "not_required",
      attempts: [{ task_id: "T-read", bot_id: "build", bot_name: "U2", state: "succeeded", worker_thread_id: "w-build", started_at: minutesAgo(21), ended_at: minutesAgo(18), evidence: null, superseded: false, writer_head: null }],
    },
    { id: "T-map", title: "Map Escape and close behaviour", kind: "work", state: "completed", depends_on: [], blocked_by: [], owner_bot_id: "build", owner_bot_name: "U2", verification: "not_required", attempts: [] },
  ],
  background_jobs: [
    { task_id: "job-k2", kind: "shell", title: "npm test -- keyboard", state: "running", started_at: minutesAgo(2), ended_at: null, elapsed_secs: 120, stoppable: true, worker_thread_id: "w-build" },
    { task_id: "job-k5", kind: "shell", title: "vitest run settings", state: "running", started_at: minutesAgo(4), ended_at: null, elapsed_secs: 240, stoppable: true, worker_thread_id: null },
    { task_id: "job-k6", kind: "shell", title: "docs link check", state: "running", started_at: minutesAgo(6), ended_at: null, elapsed_secs: 360, stoppable: false, worker_thread_id: null },
    ...Array.from({ length: 6 }, (_, index) => ({
      task_id: "job-c" + index, kind: "shell", title: "job " + (index + 1), state: "finished",
      started_at: minutesAgo(30 + index), ended_at: minutesAgo(28 + index), elapsed_secs: 38 + index, stoppable: false, worker_thread_id: null,
    })),
    ...Array.from({ length: 2 }, (_, index) => ({
      task_id: "job-f" + index, kind: "shell", title: "lint workspace " + (index + 1), state: "failed",
      started_at: minutesAgo(40 + index), ended_at: minutesAgo(39 + index), elapsed_secs: 12, stoppable: false, worker_thread_id: null,
      exit_code: index === 0 ? 1 : 2,
      failure_reason: index === 0 ? "vitest: settings.spec.ts expected Escape to return focus" : "eslint: 2 errors in settings.ts",
      output_available: index === 0,
      output_tail: index === 0 ? "FAIL src/settings.spec.ts\n  Escape returns focus to the trigger\n  expected: trigger, received: dialog" : null,
    })),
    { task_id: "job-s0", kind: "shell", title: "fixture upload", state: "stopped", started_at: minutesAgo(50), ended_at: minutesAgo(47), elapsed_secs: 180, stoppable: false, worker_thread_id: null },
  ],
  notices: [
    {
      code: "verification_pending", tone: "warning",
      reason: "Checklist complete · Verification pending.",
      task_id: "T-controls", attempt_id: "T-controls", bot_id: "build", worker_thread_id: "w-build",
    },
  ],
};

export const botsFixture = {
  thread_id: "t-approval",
  state: "active",
  bots: [
    {
      thread_id: "t-approval", bot_id: "build", bot_name: "Builder", role: "builder", face_shape: "hex", face_color: "blue",
      state: "executing", status_label: "Working", active_task_id: "T-controls", queue_depth: 0,
      worker_thread_id: "w-build", context_percent: 51,
    },
    {
      thread_id: "t-approval", bot_id: "review", bot_name: "Reviewer", role: "reviewer", face_shape: "arch", face_color: "emerald",
      state: "paused", status_label: "Needs permission", active_task_id: "T-keyboard", queue_depth: 0,
      worker_thread_id: "w-review",
    },
    {
      thread_id: "t-approval", bot_id: "research", bot_name: "Researcher", role: "researcher", face_shape: "circle", face_color: "violet",
      state: "queued", status_label: "Waiting for U2", active_task_id: null, queue_depth: 1,
      worker_thread_id: "w-research",
    },
  ],
  goal: null,
};

const workerThreadFixture = {
  id: "w-build", project_id: "p-app", title: "Crew @build", engine: "claude", model: null,
  cwd: "/repo/atlas", worktree: { branch: "crew/build", path: "/repo/atlas-wt/build" }, skill_profile: null,
  scratch: false, created_at: minutesAgo(30), updated_at: minutesAgo(1),
  active_run: null, last_run_state: "completed",
  lifecycle: {
    pinned_at: null, archived_at: null, settled_at: null, snoozed_until: null, unread: false, auto_settle: null,
    position: 0, parent_thread_id: "t-approval", relation: "crew", permission_mode: "supervised",
  },
};

const runEvent = (seq, event) => ({
  seq, thread_id: "w-build", run_id: "run-1", ts: after(10, 5 + Math.floor(seq / 4), seq % 60), event,
});

const workerEvents = [
  runEvent(1, { type: "RUN_STARTED", threadId: "w-build", runId: "run-1" }),
  runEvent(2, { type: "TEXT_MESSAGE_START", messageId: "u1", role: "user" }),
  runEvent(3, { type: "TEXT_MESSAGE_CONTENT", messageId: "u1", delta: "You are Crew bot Builder.\n\nTask:\nMake the notification controls shared with the team, with keyboard access." }),
  runEvent(4, { type: "TEXT_MESSAGE_END", messageId: "u1" }),
  runEvent(5, { type: "ACTIVITY_SNAPSHOT", messageId: "plan-1", activityType: "plan", content: { steps: planSteps }, replace: null }),
  runEvent(6, { type: "TOOL_CALL_START", toolCallId: "tc-1", toolCallName: "Grep" }),
  runEvent(7, { type: "TOOL_CALL_ARGS", toolCallId: "tc-1", delta: JSON.stringify({ pattern: "Escape", path: "src" }) }),
  runEvent(8, { type: "TOOL_CALL_END", toolCallId: "tc-1" }),
  runEvent(9, { type: "TOOL_CALL_RESULT", messageId: "tr-1", toolCallId: "tc-1", content: "3 matches", role: "tool" }),
  runEvent(10, { type: "TEXT_MESSAGE_START", messageId: "a1", role: "assistant" }),
  runEvent(11, { type: "TEXT_MESSAGE_CONTENT", messageId: "a1", delta: "I'm checking the focus order in the settings dialog. Escape currently lands on the dialog container instead of the trigger." }),
  runEvent(12, { type: "TEXT_MESSAGE_END", messageId: "a1" }),
  runEvent(13, { type: "CUSTOM", name: "context.compacting", value: { trigger: "auto" } }),
  runEvent(14, { type: "CUSTOM", name: "context.compacted", value: { trigger: "auto", beforeTokens: 18100, afterTokens: 10420 } }),
  runEvent(15, {
    type: "CUSTOM", name: "context.injection",
    value: {
      schema: 1, worker: "w-build", attempt: "run-1", task: "T-controls", engine: "claude",
      sources: [
        { kind: "instruction", name: "AGENTS.md", origin: "checkout", path: "AGENTS.md", scope: "", version: "9f2c00000000000041be", bytes: 1200, evidence: "available", state: "available", included: true },
        { kind: "instruction", name: "AGENTS.md", origin: "checkout", path: "web/AGENTS.md", scope: "web", version: "4b81000000000000cd2f", bytes: 800, evidence: "available", state: "available", included: true },
        { kind: "instruction", name: "CLAUDE.md", origin: "checkout", path: "docs/CLAUDE.md", scope: "docs", version: "1234567890abcdef", bytes: 900, evidence: "unknown", state: "omitted", included: false, reason: "unreadable" },
        { kind: "context", name: "orbyn_context", origin: "orbyn", version: "c14d0000000000005a78", bytes: 1600, evidence: "included_by_orbyn", included: true },
        { kind: "brief", origin: "crew", version: "7e0a00000000000092f1", bytes: 900, evidence: "included_by_orbyn" },
        { kind: "skills", origin: "skills_inventory", version: "0d3f0000000000008b64", count: 12, inventory_complete: true, evidence: "selected", required: ["orbyn-ui-design"] },
        { kind: "provider", origin: "claude", evidence: "unknown" },
      ],
      instructions: { complete: false, added: [], changed: ["web/AGENTS.md"], removed: [], omitted: ["docs/CLAUDE.md"] },
      after_compaction: true,
      context_sent: true,
      provider_confirmation: "unknown",
      restore: {
        required_restored: ["instructions", "brief", "orbyn_context"],
        instruction_paths: ["AGENTS.md", "web/AGENTS.md"],
        tool_calls_replayed: 0,
        skill_bodies_redelivered: 0,
        note: "Orbyn re-sent its own run context after a compaction; unchanged provider-held material is not assumed retained and no tool call or skill body is replayed.",
      },
    },
  }),
  // --- after the committed checkpoint (seq 14): plan update, changed files, a passed and a failed check, a pending approval ---
  runEvent(16, { type: "ACTIVITY_SNAPSHOT", messageId: "plan-2", activityType: "plan", content: { steps: planStepsAfter }, replace: null }),
  runEvent(17, {
    type: "ACTIVITY_SNAPSHOT", messageId: "diff-2", activityType: "diff",
    content: { files: [
      { path: "src/features/settings/controls/narrow.ts", additions: 18, deletions: 4 },
      { path: "docs/shared-controls.md", additions: 22, deletions: 0 },
    ] },
    replace: null,
  }),
  runEvent(18, { type: "TOOL_CALL_START", toolCallId: "tc-2", toolCallName: "Edit" }),
  runEvent(19, { type: "TOOL_CALL_ARGS", toolCallId: "tc-2", delta: JSON.stringify({ file_path: "src/features/settings/controls/narrow.ts" }) }),
  runEvent(20, { type: "TOOL_CALL_END", toolCallId: "tc-2" }),
  runEvent(21, { type: "TOOL_CALL_RESULT", messageId: "tr-2", toolCallId: "tc-2", content: "Edited 1 file", role: "tool" }),
  runEvent(22, { type: "CUSTOM", name: "tool.outcome", value: { toolCallId: "tc-2", outcome: "success" } }),
  runEvent(23, { type: "TOOL_CALL_START", toolCallId: "tc-3", toolCallName: "Bash" }),
  runEvent(24, { type: "TOOL_CALL_ARGS", toolCallId: "tc-3", delta: JSON.stringify({ command: "npm test -- keyboard" }) }),
  runEvent(25, { type: "TOOL_CALL_END", toolCallId: "tc-3" }),
  runEvent(26, { type: "TOOL_CALL_RESULT", messageId: "tr-3", toolCallId: "tc-3", content: "12 passed", role: "tool" }),
  runEvent(27, { type: "CUSTOM", name: "tool.finished", value: { toolCallId: "tc-3", exitCode: 0 } }),
  runEvent(28, { type: "TOOL_CALL_START", toolCallId: "tc-4", toolCallName: "Bash" }),
  runEvent(29, { type: "TOOL_CALL_ARGS", toolCallId: "tc-4", delta: JSON.stringify({ command: "cargo test -p orbyn-core approval" }) }),
  runEvent(30, { type: "TOOL_CALL_END", toolCallId: "tc-4" }),
  runEvent(31, { type: "TOOL_CALL_RESULT", messageId: "tr-4", toolCallId: "tc-4", content: "1 failed", role: "tool" }),
  runEvent(32, { type: "CUSTOM", name: "tool.finished", value: { toolCallId: "tc-4", exitCode: 1 } }),
  runEvent(33, {
    type: "ACTIVITY_SNAPSHOT", messageId: "approval-1", activityType: "approval",
    content: { id: "approval-kb", kind: "command", summary: "Run cargo test -p orbyn-core approval", state: "pending", detail: {} },
    replace: null,
  }),
  runEvent(34, {
    type: "CUSTOM", name: "skill.loaded",
    value: {
      skill_id: "orbyn-ui-design", source: "library", digest: "a".repeat(64), library_revision: "b".repeat(40),
      file: "SKILL.md", original_digest: "a".repeat(64), original_bytes: 4200, delivered_bytes: 4200, truncated: false, pinned: true,
    },
  }),
  runEvent(35, {
    type: "CUSTOM", name: "skill.loaded",
    value: {
      skill_id: "how", source: "device", digest: "d".repeat(64), library_revision: null,
      file: "references/guide.md", original_digest: "e".repeat(64), original_bytes: 12000, delivered_bytes: 1800, truncated: true, pinned: true,
    },
  }),
  runEvent(36, { type: "CUSTOM", name: "skill.unavailable", value: { skill_id: "review", source: "library", file: "SKILL.md", reason: "revoked", pinned: true } }),
  runEvent(37, { type: "RUN_FINISHED", threadId: "w-build", runId: "run-1", outcome: { type: "success" } }),
];

const sessionRoute = { route: "**/api/crew/threads/t-approval/session", json: sessionFixture };
const botsRoute = { route: "**/api/crew/threads/t-approval/bots", json: botsFixture };
export const workerThreadRoute = { route: "**/api/threads/w-build", json: workerThreadFixture };
const workerEventsRoute = { route: "**/api/threads/w-build/events*", events: workerEvents };

// The deliverables frame uses a lighter session view so the Deliverables section sits above the fold.
const deliverablesSessionRoute = {
  route: "**/api/crew/threads/t-approval/session",
  json: {
    ...sessionFixture,
    context: null,
    questions: undefined,
    workers: [],
    shared_tasks: [],
    background_jobs: [],
    notices: [],
    // Three selected files as in the design frame: verified, changed and missing; moved/presented are covered by tests.
    // One selected file plus the full guarantee callout fit the 760 px frame; changed/missing/moved/presented
    // states are covered by tests and the task-detail frame (presented).
    deliverables: sessionFixture.deliverables.filter((deliverable) => ["verified"].includes(deliverable.state)),
  },
};
// The task-detail frame keeps one worker, one task and one presented deliverable, and lists the task's observed changes.
const taskDeliverablesSessionRoute = {
  route: "**/api/crew/threads/t-approval/session",
  json: {
    ...sessionFixture,
    environment: sessionFixture.environment,
    context: null,
    questions: undefined,
    workers: [],
    shared_tasks: sessionFixture.shared_tasks
      .filter((task) => task.id === "T-controls")
      .map((task) => ({ ...task, planned_role: undefined, planned_owner: undefined, brief: undefined, verification: "verified" })),
    background_jobs: [],
    notices: [],
    deliverables: sessionFixture.deliverables.filter((deliverable) => deliverable.path.endsWith("keyboard.ts")),
  },
};
const workerDiffRoute = {
  route: "**/api/threads/w-build/diff*",
  json: [
    { path: "src/features/settings/controls/keyboard.ts", status: "modified", additions: 18, deletions: 4, patch: "" },
    { path: "docs/shared-controls.md", status: "added", additions: 22, deletions: 0, patch: "" },
  ],
};

// Queue edit/remove fixtures for the direct bot pane (Pass 621): queued rows carry the waiting prompt.
const directQueuedMessages = [
  {
    id: "msg-queued-1", thread_id: "t-approval", project_id: "p-app", bot_id: "build", client_message_id: "cmsg-q1",
    action: "queue", status: "queued", queued_text: "Focus the dialog when it opens.", task_id: "task-q1",
    worker_thread_id: null, reason: null, created_at: minutesAgo(4), updated_at: minutesAgo(4),
  },
  {
    id: "msg-queued-2", thread_id: "t-approval", project_id: "p-app", bot_id: "build", client_message_id: "cmsg-q2",
    action: "queue", status: "queued", queued_text: "Also check Escape returns focus to the trigger.", task_id: "task-q2",
    worker_thread_id: null, reason: null, created_at: minutesAgo(3), updated_at: minutesAgo(3),
  },
  {
    id: "msg-delivered-1", thread_id: "t-approval", project_id: "p-app", bot_id: "build", client_message_id: "cmsg-d1",
    action: "steer", status: "delivered", queued_text: null, task_id: "task-d1",
    worker_thread_id: null, reason: null, created_at: minutesAgo(6), updated_at: minutesAgo(5),
  },
];
export const directMessagesRoute = {
  route: "**/api/crew/threads/t-approval/bots/build/messages",
  json: { thread_id: "t-approval", bot_id: "build", messages: directQueuedMessages },
};
// One message already removed (from another window): the server row is declined with the removal reason and no prompt.
const directRemovedMessagesRoute = {
  route: "**/api/crew/threads/t-approval/bots/build/messages",
  json: {
    thread_id: "t-approval", bot_id: "build",
    messages: [
      directQueuedMessages[0],
      {
        id: "msg-removed-1", thread_id: "t-approval", project_id: "p-app", bot_id: "build", client_message_id: "cmsg-r1",
        action: "queue", status: "declined", queued_text: null, task_id: "task-r1", worker_thread_id: null,
        reason: "Removed before it started.", created_at: minutesAgo(5), updated_at: minutesAgo(2),
      },
      directQueuedMessages[2],
    ],
  },
};
// Stopped bot with waiting messages: Continue + the queued rows with Edit/Remove (park is deferred and not shown).
const stoppedBotsRoute = {
  route: "**/api/crew/threads/t-approval/bots",
  json: {
    ...botsFixture,
    bots: botsFixture.bots.map((bot) => bot.bot_id === "build"
      ? { ...bot, state: "dormant", status_label: "Stopped · changes kept", queue_depth: 2 }
      : bot),
  },
};


export const click = (role, name, more = {}) => ({ do: "click", role, name, ...more });

export const openBotPane = [
  click("button", "Session panel"),
  click("button", "U2 · Builder", { prefix: true }),
];

export const crewSessionFrames = {
  // session-panel frame: Environment, Workers, Shared tasks, Background jobs with 23 rows folded to ten.
  "crew-session-panel": {
    route: "#/threads/t-approval",
    scenario: "crew",
    pre: [sessionRoute],
    steps: [click("button", "Session panel")],
    wait: 1200,
  },
  "session-panel-narrow": {
    route: "#/threads/t-approval",
    scenario: "crew",
    width: 420,
    pre: [sessionRoute],
    steps: [click("button", "Session panel")],
    wait: 1200,
  },
  // crew-todos-expanded: the worker's own ten to-dos in source order.
  "crew-todos-expanded": {
    route: "#/threads/t-approval",
    scenario: "crew",
    pre: [sessionRoute, botsRoute, workerThreadRoute, workerEventsRoute],
    steps: [...openBotPane, click("button", "To-dos", { prefix: true })],
    wait: 1400,
  },
  // crew-context: per-worker context inclusion with evidence levels.
  "crew-context": {
    route: "#/threads/t-approval",
    scenario: "crew",
    pre: [sessionRoute, botsRoute, workerThreadRoute, workerEventsRoute],
    steps: [...openBotPane, click("button", "Explain execution", { prefix: true })],
    wait: 1400,
  },
  // crew-questions: the selected worker's recorded questions (pending, answered labels, secret prompt without an answer).
  "crew-questions": {
    route: "#/threads/t-approval",
    scenario: "crew",
    pre: [sessionRoute, botsRoute, workerThreadRoute, workerEventsRoute],
    steps: [...openBotPane, click("button", "Explain execution", { prefix: true }), click("tab", "Questions")],
    wait: 1400,
  },
  // crew-deliverables: the session panel Deliverables section with verified, changed, missing, moved and presented files.
  "crew-deliverables": {
    route: "#/threads/t-approval",
    scenario: "crew",
    pre: [deliverablesSessionRoute],
    steps: [click("button", "Session panel")],
    wait: 1200,
  },
  // crew-task-deliverables: task detail lists observed changed files, presents one and removes a presented file.
  "crew-task-deliverables": {
    route: "#/threads/t-approval",
    scenario: "crew",
    pre: [taskDeliverablesSessionRoute, botsRoute, workerThreadRoute, workerEventsRoute, workerDiffRoute],
    steps: [
      click("button", "Session panel"),
      click("button", "Shared controls · In progress", { prefix: true }),
    ],
    wait: 1600,
  },
  // crew-direct-stopped: stopped bot with two waiting messages, queued rows offering Edit/Remove and Continue.
  "crew-direct-stopped": {
    route: "#/threads/t-approval",
    scenario: "crew",
    pre: [sessionRoute, stoppedBotsRoute, workerThreadRoute, workerEventsRoute, directMessagesRoute],
    steps: [...openBotPane],
    wait: 1400,
  },
  // crew-direct-edit: inline editing of a queued message, prefilled from the waiting prompt, with Save/Cancel.
  "crew-direct-edit": {
    route: "#/threads/t-approval",
    scenario: "crew",
    pre: [sessionRoute, botsRoute, workerThreadRoute, workerEventsRoute, directMessagesRoute],
    steps: [...openBotPane, click("button", "Edit queued message: Focus the dialog when it opens.", { prefix: true })],
    wait: 1400,
  },
  // crew-direct-removed: a message already removed elsewhere reads declined with "Removed before it started.".
  "crew-direct-removed": {
    route: "#/threads/t-approval",
    scenario: "crew",
    pre: [sessionRoute, botsRoute, workerThreadRoute, workerEventsRoute, directRemovedMessagesRoute],
    steps: [...openBotPane],
    wait: 1400,
  },
  // crew-direct-failed-start: Not started dispatch failure (no durable-row actions) + admission-uncertain row.
  "crew-direct-failed-start": {
    route: "#/threads/t-approval",
    scenario: "crew-direct-failed-start",
    pre: [sessionRoute, botsRoute, workerThreadRoute, workerEventsRoute],
    steps: [...openBotPane],
    wait: 1600,
  },
  // crew-progress-report: the loaded-records "Since previous checkpoint" card in the Explain Timeline tab.
  "crew-progress-report": {
    route: "#/threads/t-approval",
    scenario: "crew",
    pre: [sessionRoute, botsRoute, workerThreadRoute, workerEventsRoute],
    steps: [...openBotPane, click("button", "Explain execution", { prefix: true }), click("tab", "Timeline")],
    wait: 1400,
  },
  // crew-search-all-chats: Explain Search in the All chats scope with highlighted matches across projects.
  "crew-search-all-chats": {
    route: "#/threads/t-approval",
    scenario: "crew",
    pre: [sessionRoute, botsRoute, workerThreadRoute, workerEventsRoute, allChatsSearchRoute],
    steps: [
      ...openBotPane,
      click("button", "Explain execution", { prefix: true }),
      click("tab", "Search"),
      click("radio", "All chats", { exact: true }),
      { do: "fill", label: "Search all chats", value: "keyboard escape" },
      { do: "press", key: "Enter" },
    ],
    wait: 1600,
  },
};

/** Fixtures and step helpers shared with the sibling Crew frame modules (round 15 frames). */
export const crewSessionFixtures = {
  sessionFixture,
  botsFixture,
  workerThreadFixture,
  workerEvents,
  sessionRoute,
  botsRoute,
  workerThreadRoute,
  workerEventsRoute,
  openBotPane,
  click,
};
