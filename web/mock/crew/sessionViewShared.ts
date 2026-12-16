// Shared helpers, constants and fixture builders for the QA mock session view (W5/W10 contract).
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

