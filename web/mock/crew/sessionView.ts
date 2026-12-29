// QA mock for the thread-scoped session view (W5/W10 contract): GET /api/crew/threads/{id}/session,
// POST /session/deliverables (+ /remove), and the Local job-log read. Fixtures are invented for
// the app's mock scenarios; nothing here is recorded service data.
import type { CrewJobLog } from "../../src/generated/CrewJobLog.ts";
import type { CrewPolicyRead } from "../../src/generated/CrewPolicyRead.ts";
import type { SessionDeliverable } from "../../src/generated/SessionDeliverable.ts";
import type { SessionJob } from "../../src/generated/SessionJob.ts";
import type { SessionWorker } from "../../src/generated/SessionWorker.ts";
import type { Thread } from "../../src/generated/Thread.ts";
import type { ThreadSessionView } from "../../src/generated/ThreadSessionView.ts";
import { genericView } from "./sessionViewGeneric.ts";
import { invoiceView } from "./sessionViewInvoice.ts";
import { delegatedWorkExplainView, g11ViewOf } from "./sessionViewShared.ts";
import {
  REV, RESTORE_CANDIDATES, RESTORE_EPISODE, RESTORE_NOTE, TAIL_BYTES, big, digestFor, restoreCandidateOf, restoreInitialState, restoreItemsFor, restoreScenarioKind, safePath,
  type CrewSessionMockContext, type MockResponse,
} from "./sessionViewShared.ts";

const isInvoiceThread = (thread: Thread, scenario: string): boolean =>
  thread.id === "t-done" && (
    scenario === "crew-invoice" || scenario === "crew-decisions" || scenario.startsWith("invoice-") ||
    scenario.startsWith("crew-step-watch-") || thread.title === "Check invoice dates"
  );

/** Synthetic-exact 12-job source fixture (3 running, 6 finished, 2 failed, 1 stopped), not a live capture. */
function exactSourceJobs(): SessionJob[] {
  const job = (over: Partial<SessionJob> & Pick<SessionJob, "task_id" | "title">): SessionJob => ({
    kind: "shell", state: "finished", started_at: "2026-12-17T10:00:00.000Z", ended_at: "2026-12-17T10:00:38.000Z",
    elapsed_secs: big(38), stoppable: false, ...over,
  });
  return [
    job({ task_id: "job-k2", title: "npm test -- keyboard", state: "running", ended_at: null, elapsed_secs: big(120), stoppable: true, worker_thread_id: "w-trace-replay-1" }),
    job({ task_id: "job-k5", title: "vitest run settings", state: "running", ended_at: null, elapsed_secs: big(240), stoppable: true }),
    job({ task_id: "job-k6", title: "docs link check", state: "running", ended_at: null, elapsed_secs: big(360) }),
    ...Array.from({ length: 6 }, (_, index) => job({ task_id: "job-c" + index, title: "job " + (index + 1), elapsed_secs: big(38 + index) })),
    ...Array.from({ length: 2 }, (_, index) => job({ task_id: "job-f" + index, title: "lint workspace " + (index + 1), state: "failed", elapsed_secs: big(12), exit_code: big(index === 0 ? 1 : 2), failure_reason: index === 0 ? "vitest: settings.spec.ts expected Escape to return focus" : "eslint: 2 errors in settings.ts", output_available: index === 0, output_tail: index === 0 ? "FAIL src/settings.spec.ts\n  Escape returns focus to the trigger\n  expected: trigger, received: dialog" : null })),
    job({ task_id: "job-s0", title: "fixture upload", state: "stopped", elapsed_secs: big(180) }),
  ];
}

function viewOf(thread: Thread, ctx: CrewSessionMockContext): ThreadSessionView {
  if (ctx.scenario === "crew-continuity") {
    const continuity = continuityView(thread, ctx);
    if (continuity) return continuity;
  }
  const base = isInvoiceThread(thread, ctx.scenario) ? invoiceView(thread, ctx) : genericView(thread, ctx);
  const withG11 = g11ViewOf(ctx.scenario, base, ctx.now);
  const withExplain = ctx.scenario === "crew-explain-delegated-work" ? delegatedWorkExplainView(withG11) : withG11;
  // Synthetic-exact source fixture: t-done carries 10 plan steps + 8 shared tasks + these 12 jobs.
  return ctx.scenario === "crew-exact-source" && thread.id === "t-done" ? { ...withExplain, background_jobs: exactSourceJobs() } : withExplain;
}

/** Capture fixture: a non-goal Team thread with stopped siblings and a long-running Continuous run. */
function continuityView(thread: Thread, ctx: CrewSessionMockContext): ThreadSessionView | null {
  const base = genericView(thread, ctx);
  const template = base.workers.find((worker) => worker.bot_id === "build") ?? base.workers[0];
  if (!template) return null;
  const continuous: CrewPolicyRead = {
    saved_policy: { version: 1, mode: "continuous" }, effective_policy: { version: 1, mode: "continuous" },
    chief_wake_ceiling: 20,
  };
  const worker = (over: Partial<SessionWorker>): SessionWorker => ({
    ...template, worker_thread_id: "w-build", task_id: "task-build", bot_id: "build", bot_name: "Builder", role: "builder",
    group: "settled", status_label: "Stopped", last_activity_at: ctx.now, queue_depth: 0, source: "channel",
    attempt_id: "task-build", plan: [], ...over,
  });
  if (thread.id === "t-tools-live") {
    return { ...base, policy: continuous, workers: [
      worker({ group: "settled", status_label: "Stopped", stop_code: "stopped" }),
      worker({ worker_thread_id: "w-qa", task_id: "task-qa", bot_id: "qa", bot_name: "QA", role: "tester", group: "waiting", status_label: "Stopped · stalled", stop_code: "stalled", turns_used: 20, policy: continuous }),
      worker({ worker_thread_id: "w-review", task_id: "task-review", bot_id: "review", bot_name: "Reviewer", role: "reviewer", stop_code: "stopped" }),
    ] };
  }
  if (thread.id === "t-approval") {
    return { ...base, policy: continuous, workers: [
      worker({ worker_thread_id: "w-build", task_id: "task-build", group: "running", status_label: "Working", turns_used: 24, policy: continuous }),
    ] };
  }
  return null;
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
  const cancelledSelections = new Map<string, Record<string, unknown>>();
  let restoreOverrides = new Map<string, Record<string, unknown>>();

  const reset = () => {
    extraDeliverables = new Map();
    removedPaths = new Map();
    restoreOverrides = new Map();
    cancelledSelections.clear();
  };

  const restoreStateFor = (threadId: string, scenario: string, workerId: string): Record<string, unknown> | null => {
    const key = threadId + ":" + workerId;
    const override = restoreOverrides.get(key);
    if (override) return override;
    return restoreInitialState(scenario) as Record<string, unknown> | null;
  };

  const mergedView = (thread: Thread, ctx: CrewSessionMockContext): ThreadSessionView => {
    const base = viewOf(thread, ctx);
    const removed = removedPaths.get(thread.id) ?? new Set<string>();
    const extras = extraDeliverables.get(thread.id) ?? [];
    const byPath = new Map<string, SessionDeliverable>();
    for (const row of [...(base.deliverables ?? []), ...extras]) if (!removed.has(row.path)) byPath.set(row.path, row);
    const view: ThreadSessionView = { ...base, deliverables: [...byPath.values()] };
    if (restoreScenarioKind(ctx.scenario) === "untrusted") {
      view.environment = { ...view.environment, trusted: false };
    }
    if (ctx.scenario.startsWith("crew-restore-context") && thread.id === "t-done") {
      const state = restoreStateFor(thread.id, ctx.scenario, "w-trace-replay-1");
      if (state) {
        view.workers = view.workers.map((worker) => worker.worker_thread_id === "w-trace-replay-1"
          ? ({ ...worker, context_restore: state } as unknown as typeof worker)
          : worker);
      }
    }
    return view;
  };

  const restoreError = (status: number, code: string, message: string): MockResponse => ({ status, body: { code, message } });
  const episodeOf = (value: unknown): string | null => {
    const text = typeof value === "string" ? value.trim() : "";
    if (!text) return null;
    return text === "42" ? RESTORE_EPISODE : text;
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

      const restoreMatch = /^\/api\/crew\/threads\/([^/]+)\/session\/restore\/(candidates|select|cancel)$/.exec(path);
      if (restoreMatch) {
        const threadId = decodeURIComponent(restoreMatch[1] ?? "");
        const action = restoreMatch[2] ?? "";
        const thread = findThread(threadId, ctx);
        if (!thread) return restoreError(404, "not_found", "Thread not found.");
        if (restoreScenarioKind(ctx.scenario) === "untrusted") return restoreError(403, "untrusted_project", "Restoring recorded context is unavailable for an untrusted project.");
        const input = (typeof body === "object" && body !== null ? body : {}) as Record<string, unknown>;
        const workerId = action === "candidates"
          ? (searchParams.get("worker") ?? "")
          : (typeof input.worker_thread_id === "string" ? input.worker_thread_id : "");
        if (!workerId) return restoreError(422, "restore_invalid_request", "A worker is required to restore recorded context.");
        const view = mergedView(thread, ctx);
        const knownWorker = view.workers.some((worker) => worker.worker_thread_id === workerId);
        if (!knownWorker) return restoreError(404, "not_found", "That worker is not part of this conversation.");
        const supported = ctx.scenario.startsWith("crew-restore-context") && thread.id === "t-done" && workerId === "w-trace-replay-1";
        if (!supported) return restoreError(409, "restore_no_compaction", "No completed compaction episode is available to restore from.");
        if (action === "candidates") {
          if (method !== "GET") return restoreError(405, "method_not_allowed", "Method not allowed.");
          const requested = searchParams.get("episode");
          if (requested !== null && requested !== "" && episodeOf(requested) !== RESTORE_EPISODE) {
            return restoreError(409, "restore_episode_superseded", "That compaction episode is no longer the latest one for this worker. Nothing was restored.");
          }
          return { status: 200, body: {
            worker_thread_id: workerId, episode: RESTORE_EPISODE, candidates: RESTORE_CANDIDATES,
            total: RESTORE_CANDIDATES.length, truncated: false, secret_omitted: 1,
          } };
        }
        if (method !== "POST") return restoreError(405, "method_not_allowed", "Method not allowed.");
        const current = restoreStateFor(thread.id, ctx.scenario, workerId);
        const episode = episodeOf(input.episode);
        if (!episode) return restoreError(422, "restore_invalid_request", "A compaction episode is required.");
        if (episode !== RESTORE_EPISODE) return restoreError(409, "restore_episode_superseded", "A newer compaction episode replaced this selection. Nothing was restored.");
        const selectionId = typeof input.selection_id === "string" ? input.selection_id.trim() : "";
        if (!selectionId) return restoreError(422, "restore_invalid_request", "A selection id is required.");
        const key = JSON.stringify([thread.id, workerId, episode, selectionId]);
        const seed = restoreInitialState(ctx.scenario);
        const previous = cancelledSelections.get(key) ??
          (seed?.state === "cancelled" && seed.selection_id === selectionId ? seed : null);
        if (action === "cancel") {
          if (previous) return { status: 200, body: structuredClone(previous) };
          if (!current) return restoreError(404, "restore_not_found", "That selection was not found.");
          if (current.selection_id !== selectionId) return restoreError(404, "restore_not_found", "That selection was not found.");
          if (current.state === "applied") return restoreError(409, "restore_already_applied", "This selection was already applied; it cannot be cancelled.");
          if (current.state === "superseded") return restoreError(409, "restore_episode_superseded", "A newer compaction episode replaced this selection. Nothing was restored.");
          if (current.state !== "requested") return restoreError(409, "restore_item_unavailable", "This selection is no longer pending; it cannot be cancelled.");
          const cancelled = { ...current, state: "cancelled", reason: "cancelled", applied_at: null, note: RESTORE_NOTE };
          cancelledSelections.set(key, cancelled);
          restoreOverrides.set(thread.id + ":" + workerId, cancelled);
          return { status: 200, body: structuredClone(cancelled) };
        }
        const rawItems = Array.isArray(input.items) ? input.items : [];
        if (rawItems.length === 0) return restoreError(422, "restore_invalid_request", "Select at least one recorded item.");
        if (rawItems.length > 8) return restoreError(422, "restore_invalid_request", "Selection has " + rawItems.length + " items; the limit is 8 items. Nothing was trimmed.");
        const digests = new Map<string, unknown>();
        for (const raw of rawItems) {
          const entry = (typeof raw === "object" && raw !== null ? raw : {}) as { id?: unknown; source_digest?: unknown };
          const id = typeof entry.id === "string" ? entry.id : "";
          if (!id.trim() || digests.has(id)) return restoreError(422, "restore_invalid_request", "That selection is not valid: items must be distinct recorded candidates.");
          digests.set(id, entry.source_digest);
        }
        // A retry must not reactivate a cancelled selection or return its replacement.
        if (previous) return { status: 200, body: structuredClone(previous) };
        if (current?.state === "requested") {
          if (current.selection_id === selectionId) return { status: 200, body: structuredClone(current) };
          return restoreError(409, "restore_pending", "Another selection is already pending for this episode. Cancel it before choosing a different one.");
        }
        if (current?.state === "applied") return restoreError(409, "restore_already_applied", "This selection was already applied. A new compaction episode is needed before restoring again.");
        if (current?.state === "superseded") return restoreError(409, "restore_episode_superseded", "A newer compaction episode replaced this selection. Nothing was restored.");
        if (current?.state === "unavailable") return restoreError(409, "restore_item_unavailable", "A selected item is no longer available unchanged (digest mismatch). Nothing was restored.");
        let totalBytes = 0;
        for (const [id, digest] of digests) {
          const candidate = restoreCandidateOf(id);
          if (!candidate || !candidate.selectable) return restoreError(422, "restore_item_unavailable", "A selected item is no longer available unchanged. Nothing was restored.");
          if (digest !== candidate.source_digest) return restoreError(422, "restore_item_unavailable", "A selected item is no longer available unchanged (digest mismatch). Nothing was restored.");
          if (candidate.bytes > 4096) return restoreError(422, "restore_item_unavailable", "A selected item is too large; the limit is 4,096 bytes per item. Nothing was trimmed.");
          totalBytes += candidate.bytes;
        }
        if (totalBytes > 12288) return restoreError(422, "restore_over_cap", "Selection is " + totalBytes.toLocaleString("en-US") + " bytes; the limit is 12,288 bytes. Nothing was trimmed.");
        const items = restoreItemsFor([...digests.keys()]);
        const requested = {
          state: "requested", episode: RESTORE_EPISODE, selection_id: selectionId, actor: "person",
          requested_at: ctx.now, applied_at: null, item_count: items.length, bytes: totalBytes, items, reason: null, note: RESTORE_NOTE,
        };
        restoreOverrides.set(thread.id + ":" + workerId, requested);
        return { status: 200, body: structuredClone(requested) };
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
