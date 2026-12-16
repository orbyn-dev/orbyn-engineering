// Shared helpers, constants and fixture builders for the QA mock session view (W5/W10 contract).
import type { WireThreadEvent } from "../../src/api/types.ts";
import type { DelegatedBotSummary } from "../../src/generated/DelegatedBotSummary.ts";
import type { Project } from "../../src/generated/Project.ts";
import type { SessionContext } from "../../src/generated/SessionContext.ts";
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

