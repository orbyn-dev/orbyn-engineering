// QA mock for the thread-scoped session view (W5/W10 contract): GET /api/crew/threads/{id}/session,
// POST /session/deliverables (+ /remove), and the Local job-log read. Fixtures are invented for
// the app's mock scenarios; nothing here is recorded service data.
import type { CrewJobLog } from "../../src/generated/CrewJobLog.ts";
import type { SessionDeliverable } from "../../src/generated/SessionDeliverable.ts";
import type { SessionJob } from "../../src/generated/SessionJob.ts";
import type { Thread } from "../../src/generated/Thread.ts";
import type { ThreadSessionView } from "../../src/generated/ThreadSessionView.ts";
import { genericView } from "./sessionViewGeneric.ts";
import { invoiceView } from "./sessionViewInvoice.ts";
import {
  REV, TAIL_BYTES, big, digestFor, safePath,
  type CrewSessionMockContext, type MockResponse,
} from "./sessionViewShared.ts";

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

function jobLogOf(job: SessionJob, cursor: number | null): CrewJobLog {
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
