// Shared helpers, constants and fixture builders for the QA mock session view (W5/W10 contract).
import type { WireThreadEvent } from "../../src/api/types.ts";
import type { SessionContext } from "../../src/generated/SessionContext.ts";
import type { SessionDeliverable } from "../../src/generated/SessionDeliverable.ts";
import type { ThreadSessionView } from "../../src/generated/ThreadSessionView.ts";
import type { DelegatedBotSummary } from "../../src/generated/DelegatedBotSummary.ts";
import type { Project } from "../../src/generated/Project.ts";
import type { SessionEnvironment } from "../../src/generated/SessionEnvironment.ts";
import type { SessionJob } from "../../src/generated/SessionJob.ts";
import type { Thread } from "../../src/generated/Thread.ts";

export interface MockResponse {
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

export const REV = "8eac531a023ebb8f03af271a200f311ee80b7405";
export const ALT_REV = "05e2cff46914a5f6f4434b41b4948b809162c3c8";
export const DIGEST_A = "a".repeat(64);
export const DIGEST_B = "b".repeat(64);
export const DIGEST_C = "c".repeat(64);
export const DIGEST_D = "d".repeat(64);
export const DIGEST_E = "e".repeat(64);
export const DIGEST_F = "f".repeat(64);
export const TAIL_BYTES = 64 * 1024;
export const MINUTE = 60_000;
export const big = (value: number): bigint => value as unknown as bigint;
export const deliverableRow = (
  input: Omit<SessionDeliverable, "size" | "selected_at"> & { size: number; selected_at: string },
): SessionDeliverable => ({
  ...input,
  size: big(input.size),
  ...(input.current_size !== undefined && input.current_size !== null ? { current_size: big(Number(input.current_size)) } : {}),
});
export const iso = (now: string, minutesAgo: number): string => new Date(Date.parse(now) - minutesAgo * MINUTE).toISOString();
export const engineName = (engine: string): string => {
  switch (engine) {
    case "claude": return "Claude Code";
    case "codex": return "Codex";
    case "opencode": return "OpenCode";
    case "cursor": return "Cursor Agent";
    case "pi": return "Pi";
    default: return engine || "Unknown engine";
  }
};
export const roleOfBot = (botId: string): "builder" | "reviewer" | "tester" | "custom" => {
  if (botId === "review" || botId.startsWith("review")) return "reviewer";
  if (botId === "qa" || botId === "tester" || botId.startsWith("test")) return "tester";
  if (botId === "web" || botId === "api" || botId === "build" || botId.startsWith("builder")) return "builder";
  return "custom";
};
export const digestFor = (path: string): string => {
  let seed = 0;
  for (const char of path) seed = (seed * 31 + char.charCodeAt(0)) >>> 0;
  return (DIGEST_A + DIGEST_B + DIGEST_C + DIGEST_D + DIGEST_E + DIGEST_F).slice(0, 64).split("").map((char, index) => ((seed >> (index % 24)) & 1) ? char : char === "a" ? "b" : "a").join("");
};
export const safePath = (value: unknown): string | null => {
  if (typeof value !== "string" || !value || value.length > 400) return null;
  if (value.startsWith("/") || value.includes("\\") || /[*?[\]{}]/.test(value)) return null;
  const parts = value.split("/");
  if (parts.some((part) => !part || part === "." || part === "..")) return null;
  return value;
};

export function baseEnvironment(thread: Thread, ctx: CrewSessionMockContext, goalState: string | null): SessionEnvironment {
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

export function threadContext(thread: Thread, now: string, attemptId: string | null): SessionContext {
  return {
    at: iso(now, 12),
    schema: 1,
    attempt_id: attemptId,
    engine: thread.engine,
    context_sent: true,
    after_compaction: false,
    instructions_state: "complete",
    instructions_complete: true,
    history_complete: true,
    attempts_omitted: 0,
    sources: [
      { kind: "instruction", name: "AGENTS.md", origin: "checkout", evidence: "available", included: true },
      { kind: "context", name: "orbyn_context", origin: "orbyn", evidence: "included_by_orbyn", included: true },
    ],
  };
}

export const deliveryJob = (now: string, taskId: string, title: string, state: string, worker: string | null, minutesAgo: number, overrides: Partial<SessionJob> = {}): SessionJob => {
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


const PLAN_RESTORE_REQUESTED_AT = new Date(2026, 11, 16, 10, 38, 0).toISOString();
const PLAN_RESTORE_RESTORED_AT = new Date(2026, 11, 16, 10, 42, 0).toISOString();
const PLAN_RESTORE_UNAVAILABLE_AT = new Date(2026, 11, 16, 10, 36, 0).toISOString();
export const PLAN_RESTORE_DIGEST = "3b7c9d1e2f4a5b6c7d8e9f0a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e";
export const PLAN_RESTORE_NOTE = "Restored from the worker's own last recorded pre-compaction plan, once. Recorded data only: no plan is invented and the Chief's checklist is never substituted.";
export const PLAN_RESTORE_RESTORED = {
  state: "restored" as const, episode: "compaction:40",
  requested_at: PLAN_RESTORE_REQUESTED_AT, restored_at: PLAN_RESTORE_RESTORED_AT,
  item_count: 8, unfinished: 5, plan_digest: PLAN_RESTORE_DIGEST, note: PLAN_RESTORE_NOTE,
};
export const PLAN_RESTORE_AWAITING = {
  state: "awaiting" as const, episode: "compaction:38",
  requested_at: PLAN_RESTORE_REQUESTED_AT, item_count: 8, unfinished: 5,
  plan_digest: PLAN_RESTORE_DIGEST, note: PLAN_RESTORE_NOTE,
};
export const PLAN_RESTORE_UNAVAILABLE = {
  state: "unavailable" as const, episode: "compaction:36",
  requested_at: PLAN_RESTORE_UNAVAILABLE_AT, note: PLAN_RESTORE_NOTE,
};

/**
 * The restored worker's own thread events: a service-attested context.injection carrying the
 * restored plan source and the matching crew.plan_restore applied event. Invented fixture with
 * W5's documented shape; no plan is invented beyond the worker's own 8-item checklist.
 */
export function planRestoreWorkerLog(threadId: string): WireThreadEvent[] {
  const restored = PLAN_RESTORE_RESTORED_AT;
  return [
    { seq: 1, thread_id: threadId, run_id: "run-trace-replay-1", ts: restored, event: { type: "RUN_STARTED", threadId, runId: "run-trace-replay-1" } },
    {
      seq: 2, thread_id: threadId, run_id: "run-trace-replay-1", ts: restored,
      event: {
        type: "CUSTOM", name: "context.injection",
        value: {
          schema: 1, at: restored, attempt: "trace-replay-1", engine: "claude", context_sent: true, after_compaction: true,
          instructions: { complete: true, added: [], changed: [], removed: [], omitted: [] },
          sources: [
            {
              kind: "restored_plan", name: "worker_plan", origin: "orbyn", version: PLAN_RESTORE_DIGEST,
              bytes: 612, count: 8, evidence: "included_by_orbyn", included: true, note: PLAN_RESTORE_NOTE,
            },
            { kind: "brief", name: "attempt_brief", origin: "crew", evidence: "included_by_orbyn", included: true },
            { kind: "context", name: "orbyn_context", origin: "orbyn", evidence: "included_by_orbyn", included: true },
          ],
          restore: {
            plan_restored: true, plan_items: 8, plan_unfinished: 5, plan_digest: PLAN_RESTORE_DIGEST,
            required_restored: ["worker_plan"], tool_calls_replayed: 0, skill_bodies_redelivered: 0,
            note: PLAN_RESTORE_NOTE,
          },
        },
      },
    },
    {
      seq: 3, thread_id: threadId, run_id: "run-trace-replay-1", ts: restored,
      event: {
        type: "CUSTOM", name: "crew.plan_restore",
        value: {
          schema: 1, state: "applied", episode: "compaction:40", at: restored,
          requested_at: PLAN_RESTORE_REQUESTED_AT, plan_digest: PLAN_RESTORE_DIGEST,
          item_count: 8, unfinished: 5, block_digest: PLAN_RESTORE_DIGEST, block_bytes: 612,
        },
      },
    },
  ];
}



// K5-a sample: one metadata-only skill inventory change on the Chief thread.
export const SKILL_INVENTORY_AT = new Date(2026, 11, 16, 10, 41, 0).toISOString();
export const SKILL_INVENTORY_NOTE = "Latest recorded skill inventory change on this thread. Identities only; no skill body, description or path is included. Omitted counts mean more identities changed than are listed.";
export const SKILL_INVENTORY_SAMPLE = {
  at: SKILL_INVENTORY_AT,
  added: ["library:release-checklist"],
  removed: [],
  changed: ["library:invoice-export", "device:csv-audit"],
  added_omitted: 0, removed_omitted: 0, changed_omitted: 1,
  inventory_complete: false,
  note: SKILL_INVENTORY_NOTE + " The inventory scan was incomplete, so an absent skill may be missing rather than removed.",
};
export function appendSkillInventorySample(events: readonly WireThreadEvent[], threadId: string): WireThreadEvent[] {
  if (events.length === 0) return [...events];
  const last = events[events.length - 1]!;
  const seq = events.reduce((max, event) => Math.max(max, event.seq), 0);
  return [...events, {
    seq: seq + 1, thread_id: threadId, run_id: last.run_id || "run", ts: SKILL_INVENTORY_AT,
    event: { type: "CUSTOM", name: "skill.inventory", value: {
      added: SKILL_INVENTORY_SAMPLE.added, removed: SKILL_INVENTORY_SAMPLE.removed, changed: SKILL_INVENTORY_SAMPLE.changed,
      added_omitted: SKILL_INVENTORY_SAMPLE.added_omitted, removed_omitted: SKILL_INVENTORY_SAMPLE.removed_omitted, changed_omitted: SKILL_INVENTORY_SAMPLE.changed_omitted,
      inventory_complete: SKILL_INVENTORY_SAMPLE.inventory_complete,
    } },
  }];
}


// K7-a / K3-a / provider-compaction fixtures for scenario crew-plan-e (never merged into crew/crew-goals).
const PLAN_E_BRIEF_DIGEST = "9a".repeat(32);
const PLAN_E_INVENTORY_DIGEST = "7b".repeat(32);
const PLAN_E_AT = new Date(2026, 11, 16, 10, 42, 0).toISOString();
const PLAN_E_ATTEMPTS = [
  { attempt_id: "attempt-1", at: new Date(2026, 11, 16, 10, 8, 0).toISOString(), engine: "claude", context_sent: true, after_compaction: false, instructions_state: "complete", instructions_complete: true, omitted: [], required_restored: [], source_count: 3, brief_digest: PLAN_E_BRIEF_DIGEST, inventory_digest: PLAN_E_INVENTORY_DIGEST, added_count: 2, changed_count: 0, removed_count: 0 },
  { attempt_id: "attempt-2", at: new Date(2026, 11, 16, 10, 15, 0).toISOString(), engine: "claude", context_sent: true, after_compaction: false, instructions_state: "complete", instructions_complete: true, omitted: [], required_restored: [], source_count: 3, brief_digest: PLAN_E_BRIEF_DIGEST, inventory_digest: PLAN_E_INVENTORY_DIGEST, added_count: 0, changed_count: 1, removed_count: 0 },
  { attempt_id: "trace-replay-0", at: new Date(2026, 11, 16, 10, 22, 0).toISOString(), engine: "claude", context_sent: true, after_compaction: false, instructions_state: "complete", instructions_complete: true, omitted: [], required_restored: [], source_count: 3, brief_digest: PLAN_E_BRIEF_DIGEST, inventory_digest: PLAN_E_INVENTORY_DIGEST, added_count: 1, changed_count: 2, removed_count: 0 },
  { attempt_id: "attempt-4", at: new Date(2026, 11, 16, 10, 31, 0).toISOString(), engine: "claude", context_sent: true, after_compaction: false, instructions_state: "partial", instructions_complete: false, omitted: ["docs/CLAUDE.md"], required_restored: [], source_count: 4, brief_digest: PLAN_E_BRIEF_DIGEST, inventory_digest: PLAN_E_INVENTORY_DIGEST, added_count: 0, changed_count: 0, removed_count: 1 },
  { attempt_id: "trace-replay-1", at: PLAN_E_AT, engine: "claude", context_sent: true, after_compaction: true, instructions_state: "complete", instructions_complete: true, omitted: [], required_restored: ["worker_plan"], source_count: 4, brief_digest: PLAN_E_BRIEF_DIGEST, inventory_digest: PLAN_E_INVENTORY_DIGEST, added_count: 1, changed_count: 2, removed_count: 0 },
];
export const PLAN_E_CONTEXT = {
  at: PLAN_E_AT, schema: 1, attempt_id: "trace-replay-1", engine: "claude", context_sent: true, after_compaction: true,
  instructions_state: "complete", instructions_complete: true, omitted: [], required_restored: ["worker_plan"],
  sources: [
    { kind: "restored_plan", name: "worker_plan", origin: "orbyn", version: PLAN_E_INVENTORY_DIGEST, count: 8, evidence: "included_by_orbyn", included: true },
    { kind: "brief", name: "attempt_brief", origin: "crew", evidence: "included_by_orbyn", included: true },
    { kind: "context", name: "orbyn_context", origin: "orbyn", evidence: "included_by_orbyn", included: true },
    { kind: "skills", name: "selected_skills", origin: "orbyn", version: PLAN_E_INVENTORY_DIGEST, count: 4, evidence: "included_by_orbyn", included: true, inventory_complete: true },
  ],
  attempts: PLAN_E_ATTEMPTS,
  history_complete: false,
  attempts_omitted: 2,
} as unknown as SessionContext;
export const PLAN_E_EMPTY_CONTEXT = {
  at: new Date(2026, 11, 16, 10, 12, 0).toISOString(), schema: 1, attempt_id: "approval-attempt", engine: "claude", context_sent: true, after_compaction: false,
  instructions_state: "complete", instructions_complete: true, omitted: [], required_restored: [],
  sources: [
    { kind: "instruction", name: "AGENTS.md", origin: "checkout", evidence: "available", included: true },
    { kind: "context", name: "orbyn_context", origin: "orbyn", evidence: "included_by_orbyn", included: true },
  ],
  attempts: [], history_complete: true, attempts_omitted: 0,
} as unknown as SessionContext;

/** K3-a receipts + a latest context injection with selected skills + provider compaction rows (crew-plan-e only). */
export function appendPlanEEvents(events: readonly WireThreadEvent[], threadId: string): WireThreadEvent[] {
  if (events.length === 0) return [...events];
  const runId = "run-trace-replay-1";
  let seq = events.reduce((max, event) => Math.max(max, event.seq), 0);
  const receipt = (skill_id: string, source: "library" | "device", selection_basis: string, purpose?: string): WireThreadEvent => ({
    seq: ++seq, thread_id: threadId, run_id: runId, ts: new Date(2026, 11, 16, 10, 43, seq % 60).toISOString(),
    event: { type: "CUSTOM", name: "skill.loaded", value: {
      skill_id, source, digest: (source === "library" ? "7a" : "8b").repeat(32),
      library_revision: source === "library" ? "a41c9e2c0ffee0123456789abcdef0123456789a" : null,
      selection_basis, ...(purpose ? { purpose } : {}),
    } },
  });
  const injection: WireThreadEvent = {
    seq: ++seq, thread_id: threadId, run_id: runId, ts: PLAN_E_AT,
    event: { type: "CUSTOM", name: "context.injection", value: {
      schema: 1, at: PLAN_E_AT, attempt: "trace-replay-1", engine: "claude", context_sent: true, after_compaction: true,
      instructions: { complete: true, added: [], changed: [], removed: [], omitted: [] },
      sources: [
        { kind: "restored_plan", name: "worker_plan", origin: "orbyn", version: PLAN_E_INVENTORY_DIGEST, count: 8, bytes: 612, evidence: "included_by_orbyn", included: true, note: PLAN_RESTORE_NOTE },
        { kind: "brief", name: "attempt_brief", origin: "crew", evidence: "included_by_orbyn", included: true },
        { kind: "context", name: "orbyn_context", origin: "orbyn", evidence: "included_by_orbyn", included: true },
        { kind: "skills", name: "selected_skills", origin: "orbyn", version: PLAN_E_INVENTORY_DIGEST, count: 4, evidence: "included_by_orbyn", included: true, required: ["invoice-export"], inventory_complete: true,
          selected: [
            { name: "invoice-export", origin: "library", selection_basis: "explicit_profile" },
            { name: "release-checklist", origin: "library", selection_basis: "default_allowed" },
            { name: "legacy-export", origin: "device", selection_basis: "device_approved" },
          ], selected_count: 3, selected_omitted: 1 },
      ],
      restore: { plan_restored: true, plan_items: 8, plan_unfinished: 5, plan_digest: PLAN_RESTORE_DIGEST, required_restored: ["worker_plan"], tool_calls_replayed: 0, skill_bodies_redelivered: 0, note: PLAN_RESTORE_NOTE },
    } },
  };
  const compaction = (at: Date, value: Record<string, unknown>): WireThreadEvent => ({
    seq: ++seq, thread_id: threadId, run_id: runId, ts: at.toISOString(),
    event: { type: "CUSTOM", name: "context.compacted", value: { trigger: "auto", ...value } },
  });
  return [
    ...events,
    receipt("invoice-export", "library", "explicit_profile", "Verify the invoice export against the recorded dates."),
    receipt("release-checklist", "library", "default_allowed"),
    receipt("legacy-export", "device", "device_approved"),
    receipt("csv-audit", "library", "optional_discovery", "Check the CSV round trip for [redacted] tokens."),
    injection,
    compaction(new Date(2026, 11, 16, 10, 8, 0), { summary: "OpenCode compaction summary", summarizationModel: "opencode/big-pickle", summarizationTokens: { input: 900, output: 120 }, summarizationCostUsd: 0.0042 }),
    compaction(new Date(2026, 11, 16, 10, 26, 0), { trigger: "manual", beforeTokens: 1901, afterTokens: 1890, coveredItems: 8, coveredItemsSource: "derived", summary: "Pi retained-branch note" }),
    compaction(new Date(2026, 11, 16, 10, 48, 0), { coveredItems: 9, coveredItemsSource: "deepseek-session-log", coveredTokens: 4210, coveredTokensEstimated: true, coveredTokensSource: "dsh-shadow-price", compactionId: "cmp-ds-1" }),
    compaction(new Date(2026, 11, 16, 10, 50, 0), { coveredItems: 1, coveredItemsSource: "deepseek-session-log", coveredTokens: 210, coveredTokensEstimated: true, coveredTokensSource: "dsh-shadow-price", prune: true }),
  ];
}

// K9-a restore-context fixtures (scenario crew-restore-context*). Candidates are metadata + redacted
// previews only; bodies are never carried in the mock responses.
export const RESTORE_NOTE = "Selected recorded context is restored once into the next sent worker run. It is recorded data, not instructions or permissions; provider history is untouched and no tool calls are replayed; the provider may or may not have retained or used it.";
export const RESTORE_EPISODE = "compaction:42";
export const RESTORE_SELECTION_IDS = ["message:m-restore-assistant-1", "decision:decision:d-restore-1", "approval:approval:appr-restore-1", "verification:evidence:ev-restore-1"] as const;
const RESTORE_AT = (hour: number, minute: number): string => new Date(2026, 11, 16, hour, minute, 0).toISOString();
const restoreDigest = (prefix: string): string => prefix.repeat(Math.ceil(64 / prefix.length)).slice(0, 64);

export const RESTORE_CANDIDATES = [
  { id: "message:m-restore-user", kind: "user_text", source: "thread_message", ref: "message:m-restore-user", label: "Invoice export review", preview: "Check the export totals against the recorded dates and flag any row that lacks a receipt.", bytes: 512, source_digest: restoreDigest("a1"), at: RESTORE_AT(10, 2), role: "user", selectable: true, reason: null },
  { id: "message:m-restore-assistant-1", kind: "assistant_text", source: "thread_message", ref: "message:m-restore-assistant-1", label: "Assistant findings", preview: "Three exports use the recorded invoice date; the legacy export has no recorded date and stays unverified.", bytes: 2304, source_digest: restoreDigest("b2"), at: RESTORE_AT(10, 5), role: "assistant", selectable: true, reason: null },
  { id: "message:m-restore-assistant-2", kind: "assistant_text", source: "thread_message", ref: "message:m-restore-assistant-2", label: "Follow-up note", preview: "The CSV round trip was checked separately; no totals were changed by the export.", bytes: 420, source_digest: restoreDigest("c3"), at: RESTORE_AT(10, 8), role: "assistant", selectable: true, reason: null },
  { id: "decision:decision:d-restore-1", kind: "decision", source: "decision", ref: "decision:d-restore-1", label: "Use recorded dates for invoice checks", preview: "Flag rows without a recorded date; never infer a date from a filename or a sibling row.", bytes: 780, source_digest: restoreDigest("d4"), at: RESTORE_AT(10, 1), role: null, selectable: true, reason: null },
  { id: "approval:approval:appr-restore-1", kind: "approval", source: "approval", ref: "approval:appr-restore-1", label: "Allowed · Command", preview: "Approval allowed by person at 10:06 · Run keyboard fixture", bytes: 420, source_digest: restoreDigest("e1"), at: RESTORE_AT(10, 6), role: null, selectable: true, reason: null },
  { id: "verification:evidence:ev-restore-1", kind: "verification", source: "verification", ref: "evidence:ev-restore-1", label: "keyboard · Pass", preview: "npm test -- keyboard · Pass · e421c7", bytes: 860, source_digest: restoreDigest("f2"), at: RESTORE_AT(10, 9), role: null, selectable: true, reason: null },
  { id: "compaction_summary:compaction:42", kind: "compaction_summary", source: "event", ref: "compaction:42", label: "Compaction summary", preview: "The recorded summary covers the invoice checks, the export findings and the outstanding CSV round trip.", bytes: 1920, source_digest: restoreDigest("e5"), at: RESTORE_AT(10, 40), role: null, selectable: true, reason: null },
  { id: "tool_result:tool:call-1", kind: "tool_result", source: "event", ref: "tool:call-1", label: "read_invoice", preview: "Excerpt of the recorded result: [redacted] token=[redacted]; totals rows 1-4 are present.", bytes: 3840, source_digest: restoreDigest("f6"), at: RESTORE_AT(10, 6), role: "tool", selectable: true, reason: null },
  { id: "tool_result:tool:call-2", kind: "tool_result", source: "event", ref: "tool:call-2", label: "list_exports", preview: "Excerpt of the recorded result: four export paths and their recorded dates; no file bodies.", bytes: 3900, source_digest: restoreDigest("a7"), at: RESTORE_AT(10, 7), role: "tool", selectable: true, reason: null },
  { id: "tool_result:tool:call-3", kind: "tool_result", source: "event", ref: "tool:call-3", label: "full_invoice_dump", preview: "Excerpt of the recorded result: [redacted] full dump exceeds the per-item restoration cap.", bytes: 5120, source_digest: restoreDigest("b8"), at: RESTORE_AT(10, 6), role: "tool", selectable: false, reason: "too_large" },
  { id: "plan_snapshot:compaction:42", kind: "plan_snapshot", source: "plan", ref: "compaction:42", label: "Worker plan snapshot", preview: "8 items, 5 unfinished", bytes: 700, source_digest: restoreDigest("c9"), at: RESTORE_AT(10, 39), role: null, selectable: true, reason: null },
  { id: "instruction:AGENTS.md", kind: "instruction", source: "instruction", ref: "AGENTS.md", label: "AGENTS.md", preview: "Repository instructions from the current trusted checkout; re-read and digest-checked at apply time.", bytes: 420, source_digest: restoreDigest("d0"), at: RESTORE_AT(10, 41), role: null, selectable: true, reason: null },
] as const;

export function restoreCandidateOf(id: string) {
  return RESTORE_CANDIDATES.find((candidate) => candidate.id === id) ?? null;
}

export function restoreItemsFor(ids: readonly string[]) {
  return ids.map((id) => {
    const candidate = restoreCandidateOf(id);
    if (!candidate) return null;
    return { id: candidate.id, kind: candidate.kind, ref: candidate.ref, label: candidate.label, source: candidate.source, source_digest: candidate.source_digest, bytes: candidate.bytes };
  }).filter((item): item is NonNullable<typeof item> => item !== null);
}

function restoreState(state: string, ids: readonly string[], requestedAt: string, appliedAt: string | null, reason: string | null) {
  const items = restoreItemsFor(ids);
  return {
    state, episode: RESTORE_EPISODE, selection_id: "sel-restore-" + state, actor: "person", requested_at: requestedAt, applied_at: appliedAt,
    item_count: items.length, bytes: items.reduce((sum, item) => sum + item.bytes, 0), items, reason, note: RESTORE_NOTE,
  };
}

export const RESTORE_INITIAL_STATES = {
  pending: restoreState("requested", RESTORE_SELECTION_IDS, RESTORE_AT(10, 52), null, null),
  applied: restoreState("applied", RESTORE_SELECTION_IDS, RESTORE_AT(10, 52), RESTORE_AT(10, 53), null),
  cancelled: restoreState("cancelled", RESTORE_SELECTION_IDS, RESTORE_AT(10, 52), null, "cancelled"),
  unavailable: restoreState("unavailable", RESTORE_SELECTION_IDS, RESTORE_AT(10, 52), null, "source_changed"),
  superseded: restoreState("superseded", RESTORE_SELECTION_IDS, RESTORE_AT(10, 52), null, "episode_superseded"),
};

export type RestoreScenarioKind = "none" | "pending" | "applied" | "cancelled" | "unavailable" | "superseded" | "untrusted";

export function restoreScenarioKind(scenario: string): RestoreScenarioKind {
  if (!scenario.startsWith("crew-restore-context")) return "none";
  const suffix = scenario.slice("crew-restore-context".length);
  if (suffix === "-pending") return "pending";
  if (suffix === "-applied") return "applied";
  if (suffix === "-cancelled") return "cancelled";
  if (suffix === "-unavailable") return "unavailable";
  if (suffix === "-superseded") return "superseded";
  if (suffix === "-untrusted") return "untrusted";
  return "none";
}

export function restoreInitialState(scenario: string) {
  const kind = restoreScenarioKind(scenario);
  if (kind === "none" || kind === "untrusted") return null;
  return RESTORE_INITIAL_STATES[kind];
}

export function restoreStateItem(id: string, state: string) {
  const base = restoreInitialState("crew-restore-context-" + state);
  return base ? { ...base, selection_id: id } : null;
}

const restoredItemSource = (item: { kind: string; label: string | null; source_digest: string; bytes: number }) => ({
  kind: "restored_item", name: item.label ?? item.kind, origin: "orbyn", version: item.source_digest, bytes: item.bytes,
  evidence: "included_by_orbyn", included: true, note: "selected recorded context; included by Orbyn, provider confirmation unknown",
});

const RESTORE_APPLIED_ITEMS = restoreItemsFor(RESTORE_SELECTION_IDS);

/** Applied worker context: F5 plan restored once + selected recorded context rows (metadata only). */
export const RESTORE_APPLIED_CONTEXT = (() => {
  const base = structuredClone(PLAN_E_CONTEXT) as unknown as Record<string, unknown> & { sources?: unknown[]; required_restored?: string[] };
  base.required_restored = ["worker_plan", "recorded_context"];
  base.sources = [...(base.sources ?? []), ...RESTORE_APPLIED_ITEMS.map(restoredItemSource)];
  return base as unknown as SessionContext;
})();

export function appendRestoreEvents(events: readonly WireThreadEvent[], threadId: string, scenario: string): WireThreadEvent[] {
  const kind = restoreScenarioKind(scenario);
  if (kind === "none" || kind === "untrusted") return [...events];
  const initial = restoreInitialState(scenario);
  if (!initial) return [...events];
  let seq = events.reduce((max, event) => Math.max(max, event.seq), 0);
  const runId = "run-trace-replay-1";
  const at = initial.applied_at ?? initial.requested_at;
  const refOf = (item: { id: string; kind: string }) => {
    if (item.kind === "decision") return "decision:" + item.id.split(":").slice(-1)[0];
    if (item.kind === "assistant_text" || item.kind === "user_text") return "message:" + item.id.split("message:").slice(-1)[0];
    return item.id;
  };
  const eventItems = initial.items.map((item) => ({ id: item.id, kind: item.kind, source: item.source, ref: refOf(item), source_digest: item.source_digest, bytes: item.bytes }));
  const event: WireThreadEvent = {
    seq: ++seq, thread_id: threadId, run_id: runId, ts: at,
    event: { type: "CUSTOM", name: "crew.context_restore", value: {
      schema: 1, state: initial.state, selection_id: initial.selection_id, episode: RESTORE_EPISODE, actor: "person", at,
      items: eventItems, item_count: initial.item_count, bytes: initial.bytes, reason: initial.reason,
      ...(initial.state === "applied" ? { block_digest: restoreDigest("9f") } : {}),
    } },
  };
  const next = [...events, event];
  if (initial.state !== "applied") return next;
  const injection: WireThreadEvent = {
    seq: seq + 1, thread_id: threadId, run_id: runId, ts: at,
    event: { type: "CUSTOM", name: "context.injection", value: {
      schema: 1, at: PLAN_E_AT, attempt: "trace-replay-1", engine: "claude", context_sent: true, after_compaction: true,
      instructions: { complete: true, added: [], changed: [], removed: [], omitted: [] },
      sources: [
        { kind: "restored_plan", name: "worker_plan", origin: "orbyn", version: PLAN_E_INVENTORY_DIGEST, count: 8, bytes: 612, evidence: "included_by_orbyn", included: true, note: PLAN_RESTORE_NOTE },
        { kind: "brief", name: "attempt_brief", origin: "crew", evidence: "included_by_orbyn", included: true },
        { kind: "context", name: "orbyn_context", origin: "orbyn", evidence: "included_by_orbyn", included: true },
        ...RESTORE_APPLIED_ITEMS.map(restoredItemSource),
      ],
      restore: {
        plan_restored: true, plan_items: 8, plan_unfinished: 5, plan_digest: PLAN_RESTORE_DIGEST, required_restored: ["worker_plan", "recorded_context"],
        tool_calls_replayed: 0, skill_bodies_redelivered: 0,
        selected_restored: RESTORE_APPLIED_ITEMS.map((item) => ({ kind: item.kind, ref: item.id, source_digest: item.source_digest, bytes: item.bytes })),
        note: "Selected recorded context: 2 items restored once; included by Orbyn, provider confirmation unknown.",
      },
    } },
  };
  return [...next, injection];
}


// Round-24 G11: delegated-work/completion fixtures derived from the same session view the UI reads.
// open = work remaining counts are consistent with the workers/tasks/jobs in this view; complete and
// none rewrite those rows so S1 and the G11 status cannot contradict each other.
export function g11ViewOf(scenario: string, view: ThreadSessionView, now: string): ThreadSessionView {
  if (!scenario.startsWith("crew-g11") || view.thread_id !== "t-done") return view;
  const kind = scenario.slice("crew-g11".length);
  const base = structuredClone(view);
  const countsOf = (v: ThreadSessionView, queued: number) => ({
    // W5 buckets are disjoint: open_tasks excludes blocked/ready/awaiting; total incomplete is their sum.
    running_workers: v.workers.filter((worker) => worker.group === "running").length,
    waiting_workers: v.workers.filter((worker) => worker.group === "waiting" || worker.group === "attention").length,
    open_tasks: v.shared_tasks.filter((task) => task.state === "in_progress" || task.state === "needs_person").length,
    awaiting_verification: v.shared_tasks.filter((task) => task.state === "completed" && task.verification !== "verified" && task.verification !== "not_required").length,
    blocked_tasks: v.shared_tasks.filter((task) => task.state === "blocked").length,
    ready_tasks: v.shared_tasks.filter((task) => task.state === "pending").length,
    running_jobs: v.background_jobs.filter((job) => job.state === "running").length,
    queued_direct_messages: queued,
  });
  if (kind === "-none") {
    base.workers = [];
    base.shared_tasks = [];
    base.background_jobs = [];
    base.delegated_work = { state: "none", running_workers: 0, waiting_workers: 0, open_tasks: 0, awaiting_verification: 0, blocked_tasks: 0, ready_tasks: 0, running_jobs: 0, queued_direct_messages: 0, at: now };
    return base;
  }
  if (kind === "-complete") {
    base.workers = base.workers.filter((worker) => worker.group === "settled").map((worker) => ({ ...worker, group: "settled", status_label: "Done", verified_result: true }));
    base.shared_tasks = base.shared_tasks.map((task) => ({ ...task, state: "completed", verification: "verified", blocked_by: [] }));
    base.background_jobs = base.background_jobs.map((job) => ({ ...job, state: "finished", ended_at: job.ended_at ?? now, stoppable: false }));
    base.delegated_work = { state: "complete", running_workers: 0, waiting_workers: 0, open_tasks: 0, awaiting_verification: 0, blocked_tasks: 0, ready_tasks: 0, running_jobs: 0, queued_direct_messages: 0, at: now };
    return base;
  }
  if (kind === "-waiting") {
    base.workers = base.workers.filter((worker) => worker.group === "waiting" || worker.group === "attention");
    base.shared_tasks = [];
    base.background_jobs = [];
    base.delegated_work = { state: "work_remaining", running_workers: 0, waiting_workers: base.workers.length, open_tasks: 0, awaiting_verification: 0, blocked_tasks: 0, ready_tasks: 0, running_jobs: 0, queued_direct_messages: 0, at: now };
    return base;
  }
  if (kind === "-unknown") {
    base.delegated_work = { state: "unknown", reason: "data_incomplete", at: now, running_workers: 0, waiting_workers: 0, open_tasks: 0, awaiting_verification: 0, blocked_tasks: 0, ready_tasks: 0, running_jobs: 0, queued_direct_messages: 0 };
    return base;
  }
  if (kind === "" || kind === "-queued-jobs" || kind === "-work-remaining") {
    if (kind !== "-queued-jobs") base.background_jobs = base.background_jobs.map((job) => job.state === "running" ? { ...job, state: "finished", ended_at: job.ended_at ?? now, stoppable: false } : job);
    const counts = countsOf(base, kind === "-queued-jobs" ? 1 : 0);
    base.delegated_work = { state: "work_remaining", ...counts, at: now };
    return base;
  }
  return view;
}

/** Round-26 G11 dedicated Explain row: the Worker's recorded context source (W5 shape). */
export const DELEGATED_WORK_EXPLAIN_AT = "2026-12-17T10:53:00+11:00";
export const DELEGATED_WORK_EXPLAIN_NOTE = "Recorded " + DELEGATED_WORK_EXPLAIN_AT + ": state work_remaining; running workers 1, waiting workers 1, open tasks 1, awaiting verification 1, blocked tasks 4, ready tasks 1, running jobs 0, queued messages 0. Counts may change while work runs; does not prove the model used it. Data only; starts no work.";

export function delegatedWorkExplainLog(threadId: string): WireThreadEvent[] {
  return [
    { seq: 1, thread_id: threadId, run_id: "run-delegated-work", ts: DELEGATED_WORK_EXPLAIN_AT, event: { type: "RUN_STARTED", threadId, runId: "run-delegated-work" } },
    { seq: 2, thread_id: threadId, run_id: "run-delegated-work", ts: DELEGATED_WORK_EXPLAIN_AT, event: { type: "CUSTOM", name: "context.injection", value: {
      schema: 1, at: DELEGATED_WORK_EXPLAIN_AT, worker: threadId, attempt: "run-delegated-work", task: "task-delegated-work", engine: "claude", context_sent: true, after_compaction: false,
      instructions: { complete: true, added: [], changed: [], removed: [], omitted: [] },
      sources: [
        { kind: "delegated_work", name: "Delegated work status", origin: "Crew board", version: "7c4e000000000000a91b", bytes: 192, evidence: "included_by_orbyn", included: true, at: DELEGATED_WORK_EXPLAIN_AT, state: "work_remaining", running_workers: 1, waiting_workers: 1, open_tasks: 1, awaiting_verification: 1, blocked_tasks: 4, ready_tasks: 1, running_jobs: 0, queued_direct_messages: 0, note: DELEGATED_WORK_EXPLAIN_NOTE },
        { kind: "context", name: "orbyn_context", origin: "orbyn", version: "c14d0000000000005a78", bytes: 1600, evidence: "included_by_orbyn", included: true },
        { kind: "provider", origin: "claude", evidence: "unknown" },
      ],
    } } },
  ] as WireThreadEvent[];
}

/** Gives the t-approval Builder a recorded worker thread for the dedicated Explain fixture. */
export function delegatedWorkExplainView(view: ThreadSessionView): ThreadSessionView {
  if (view.workers.some((worker) => worker.worker_thread_id === "w-build")) return view;
  const base = view.workers.find((worker) => worker.bot_id === "build");
  if (!base) return view;
  // One Builder row only, so the Builder click always reaches the worker with the recorded source.
  return { ...view, workers: [{ ...base, worker_thread_id: "w-build", task_id: "task-delegated-work", attempt_id: "run-delegated-work", bot_id: "build", bot_name: "Builder", role: "builder", group: "running", status_label: "Working", last_activity_at: DELEGATED_WORK_EXPLAIN_AT }, ...view.workers.filter((worker) => worker.bot_id !== "build")] };
}
