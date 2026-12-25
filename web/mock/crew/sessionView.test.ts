import { beforeEach, describe, expect, it } from "vitest";
import { createMockApi, type MockApi } from "../api.ts";
import type { Scenario } from "../api/types.ts";
import type { CrewJobLog } from "../../src/generated/CrewJobLog.ts";
import type { SessionDeliverable } from "../../src/generated/SessionDeliverable.ts";
import type { SessionWorker } from "../../src/generated/SessionWorker.ts";
import type { ThreadSessionView } from "../../src/generated/ThreadSessionView.ts";

let api: MockApi;

beforeEach(() => {
  api = createMockApi({ stepMs: 0 });
  api.reset("crew");
});

const checkpointOf = (worker: SessionWorker): unknown => (worker as SessionWorker & { checkpoint?: unknown }).checkpoint;

const session = (threadId: string, scenario?: Scenario): { status: number; body: ThreadSessionView } => {
  if (scenario) api.reset(scenario);
  const result = api.handle("GET", "/api/crew/threads/" + threadId + "/session");
  return { status: result.status, body: result.body as ThreadSessionView };
};

describe("session view mock", () => {
  it("serves every known crew thread with a full view, so Crew home fan-out has no 404s", () => {
    for (const id of ["t-approval", "t-done", "t-tools", "t-tools-live", "t-summary-work", "t-failed"]) {
      const { status, body } = session(id);
      expect(status, id).toBe(200);
      expect(body.thread_id, id).toBe(id);
      expect(body.project_id, id).toBe("p-app");
      expect(body.environment.project_name, id).toBe("orbyn-engineering-app");
      expect(body.workers.length, id).toBeGreaterThan(0);
      expect(body.shared_tasks.length, id).toBeGreaterThan(0);
      expect(body.background_jobs.length, id).toBeGreaterThan(0);
      expect(Array.isArray(body.deliverables), id).toBe(true);
    }
    expect(api.handle("GET", "/api/crew/threads/no-such-thread/session").status).toBe(404);
  });

  it("shows checkpoint request on t-tools-live and checkpoint acknowledgement on t-approval, with matching ids", () => {
    const live = session("t-tools-live").body;
    const running = live.workers.find((worker) => worker.group === "running")!;
    expect(running.task_id).toBe(running.attempt_id);
    expect(checkpointOf(running)).toMatchObject({ state: "requested", episode: "possible_stall" });
    const requested = live.notices.find((notice) => notice.code === "checkpoint_requested")!;
    expect(requested.tone).toBe("warning");
    expect(requested.reason).toBe("Checkpoint requested; no answer yet. Work continues and was not cancelled.");
    expect(requested.task_id).toBe("tool-live");
    expect(requested.attempt_id).toBe(running.task_id);
    expect((requested as { checkpoint?: unknown }).checkpoint).toMatchObject({ state: "requested", episode: "possible_stall" });

    const acked = session("t-approval").body;
    const worker = acked.workers.find((candidate) => candidate.group === "running")!;
    expect(checkpointOf(worker)).toMatchObject({ state: "acknowledged", acknowledged_by: "progress" });
    const notice = acked.notices.find((candidate) => candidate.code === "checkpoint_acknowledged")!;
    expect(notice.tone).toBe("neutral");
    expect(notice.task_id).toBe("approval-timeout");
    expect(notice.attempt_id).toBe(worker.task_id);
    expect((notice as { checkpoint?: unknown }).checkpoint).toMatchObject({ state: "acknowledged", acknowledged_by: "progress" });
  });

  it("builds the crew-invoice t-done view with invoice goal tasks, workers, jobs, notices and all five deliverable states", () => {
    const { status, body } = session("t-done", "crew-invoice");
    expect(status).toBe(200);
    expect(body.goal_acceptance).toContain("Export only rows");
    expect(body.shared_tasks.map((task) => task.id)).toEqual(["csv", "review", "boundary", "docs", "examples", "dates", "deliver"]);
    expect(body.shared_tasks.find((task) => task.id === "boundary")?.state).toBe("in_progress");
    expect(body.shared_tasks.find((task) => task.id === "review")?.blocked_by).toEqual(["csv", "examples"]);
    const running = body.workers.find((worker) => worker.group === "running")!;
    expect(running.bot_name).toBe("Kai");
    expect(checkpointOf(running)).toMatchObject({ state: "requested", episode: "possible_stall" });
    expect(checkpointOf(body.workers.find((worker) => worker.attempt_id === "dates-1")!)).toMatchObject({ state: "acknowledged", episode: "stuck_quiet" });
    expect(body.notices.map((notice) => notice.code)).toContain("checkpoint_requested");
    const requested = body.notices.find((notice) => notice.code === "checkpoint_requested")!;
    expect(requested.task_id).toBe("boundary");
    expect(requested.attempt_id).toBe("boundary-2");
    expect(body.background_jobs.map((job) => job.task_id)).toEqual(["job-invoice-test", "job-invoice-lint", "job-invoice-typecheck", "job-invoice-archive"]);
    expect(body.deliverables?.map((row) => row.state)).toEqual(["verified", "changed", "missing", "moved", "presented"]);
    expect(body.deliverables?.find((row) => row.state === "verified")?.evidence).toBe("Unit checks passed on a UTC account.");
    expect(body.deliverables?.find((row) => row.state === "changed")?.current_digest).toHaveLength(64);
    expect(body.deliverables?.find((row) => row.state === "moved")?.moved_to).toBe("docs/invoice-date-ranges.md");
  });
});

describe("session deliverable present/remove mock", () => {
  it("presents a recorded-attempt file as presented, lists it, and removes it idempotently", () => {
    const before = session("t-done").body.deliverables ?? [];
    const present = api.handle("POST", "/api/crew/threads/t-done/session/deliverables", { task_id: "resume-trace", path: "src/features/eventLog/extra.ts" });
    expect(present.status).toBe(200);
    const row = present.body as SessionDeliverable;
    expect(row).toMatchObject({ path: "src/features/eventLog/extra.ts", state: "presented", task_id: "resume-trace-1", attempt_id: "resume-trace-1", producing_bot_id: "build", selected_by: "person" });
    expect(session("t-done").body.deliverables?.map((entry) => entry.path)).toEqual([...before.map((entry) => entry.path), "src/features/eventLog/extra.ts"]);
    expect(api.handle("POST", "/api/crew/threads/t-done/session/deliverables/remove", { path: "src/features/eventLog/extra.ts" }).status).toBe(200);
    expect(session("t-done").body.deliverables?.map((entry) => entry.path)).toEqual(before.map((entry) => entry.path));
    // Removing again is idempotent; a removed base row stays hidden.
    expect(api.handle("POST", "/api/crew/threads/t-done/session/deliverables/remove", { path: "docs/event-log-resume.md" }).status).toBe(200);
    expect(session("t-done").body.deliverables?.map((entry) => entry.path)).not.toContain("docs/event-log-resume.md");
    expect(api.handle("POST", "/api/crew/threads/t-done/session/deliverables/remove", { path: "docs/event-log-resume.md" }).status).toBe(200);
  });

  it("refuses unsafe paths, unknown tasks and tasks without a recorded attempt with a readable message", () => {
    for (const path of ["/abs/file.ts", "../up.ts", "a/../b.ts", "src/*.ts", ""]) {
      const refused = api.handle("POST", "/api/crew/threads/t-done/session/deliverables", { task_id: "resume-trace", path });
      expect(refused.status, path).toBe(400);
      expect((refused.body as { message: string }).message).toContain("workspace-relative");
    }
    const unknownTask = api.handle("POST", "/api/crew/threads/t-done/session/deliverables", { task_id: "nope", path: "docs/new.md" });
    expect(unknownTask.status).toBe(400);
    expect((unknownTask.body as { message: string }).message).toContain("not part of this session");
    const noAttempt = api.handle("POST", "/api/crew/threads/t-done/session/deliverables", { task_id: "resume-check", path: "docs/check.md" });
    expect(noAttempt.status).toBe(400);
    expect((noAttempt.body as { message: string }).message).toContain("no recorded attempt");
    expect(api.handle("POST", "/api/crew/threads/nope/session/deliverables", { task_id: "x", path: "a.md" }).status).toBe(404);
  });
});

describe("job log mock", () => {
  it("returns a bounded tail with truncated for a long running log, then a cursor delta, then ended for a finished job", () => {
    api.reset("crew-invoice");
    const first = api.handle("GET", "/api/crew/threads/t-done/jobs/job-invoice-test/log");
    expect(first.status).toBe(200);
    const tail = first.body as CrewJobLog;
    expect(tail.available).toBe(true);
    expect(tail.ended).toBe(false);
    expect(tail.truncated).toBe(true);
    expect(tail.text.length).toBe(64 * 1024);
    expect(tail.next_cursor).toBeGreaterThan(tail.text.length);
    expect(tail.text).toContain("token=[redacted]");
    expect(tail.text).not.toMatch(/token=(?!\[redacted\])/);
    const next = api.handle("GET", "/api/crew/threads/t-done/jobs/job-invoice-test/log?cursor=" + tail.next_cursor).body as CrewJobLog;
    expect(next).toMatchObject({ text: "", next_cursor: tail.next_cursor, truncated: false, ended: false, available: true });

    const ended = api.handle("GET", "/api/crew/threads/t-done/jobs/job-invoice-typecheck/log").body as CrewJobLog;
    expect(ended).toMatchObject({ truncated: false, ended: true, available: true });
    expect(ended.text).toContain("done in");
    const failed = api.handle("GET", "/api/crew/threads/t-done/jobs/job-invoice-lint/log").body as CrewJobLog;
    expect(failed.ended).toBe(true);
    expect(failed.text).toContain("exit code 1");
    expect(failed.text).toContain("ORBYN_TOKEN=[redacted]");
  });

  it("marks a job with no recorded log unavailable and returns 404 for unknown jobs and threads", () => {
    api.reset("crew-invoice");
    const unavailable = api.handle("GET", "/api/crew/threads/t-done/jobs/job-invoice-archive/log").body as CrewJobLog;
    expect(unavailable).toEqual({ text: "", next_cursor: 0, truncated: false, ended: true, available: false });
    expect(api.handle("GET", "/api/crew/threads/t-done/jobs/no-such-job/log").status).toBe(404);
    expect(api.handle("GET", "/api/crew/threads/no-such-thread/jobs/job-invoice-test/log").status).toBe(404);
    // The generic t-approval view has a running job too.
    api.reset("crew");
    const running = api.handle("GET", "/api/crew/threads/t-approval/jobs/job-approval-test/log").body as CrewJobLog;
    expect(running).toMatchObject({ available: true, ended: false, truncated: true });
  });

  it("crew-continuity seeds a continuous profile, stopped/stalled siblings and a past-window Continuous run", () => {
    api.reset("crew-continuity");
    const live = session("t-tools-live").body;
    expect(live.policy?.effective_policy.mode).toBe("continuous");
    expect(live.workers.map((worker) => worker.stop_code)).toEqual(["stopped", "stalled", "stopped"]);
    const approval = session("t-approval").body;
    expect(approval.policy?.effective_policy.mode).toBe("continuous");
    expect(approval.workers[0]).toMatchObject({ group: "running", turns_used: 24 });
    const profile = api.handle("GET", "/api/crew/projects/p-app/profile").body as { execution_policy?: unknown };
    expect(profile.execution_policy).toEqual({ version: 1, mode: "continuous" });
    const bots = api.handle("GET", "/api/crew/threads/t-tools-live/bots").body as { bots: { bot_id: string; last_summary?: string }[] };
    expect(bots.bots.find((bot) => bot.bot_id === "build")?.last_summary).toBe("Stopped");
  });
});

describe("crew nextgen mock", () => {
  it("serves briefing, reality, maintenance and the repair proposal Inbox item", () => {
    api.reset("crew-nextgen");
    const briefing = api.handle("GET", "/api/crew/projects/p-app/briefing");
    expect(briefing.status).toBe(200);
    expect(briefing.body).toMatchObject({ projectId: "p-app", pausedRoutineReceipts: [{ routineId: "rt-review" }] });
    const reality = api.handle("GET", "/api/crew/projects/p-app/reality");
    expect(reality.body).toMatchObject({ runs: [{ id: "run-compared", status: "no_winner" }] });
    const maintenance = api.handle("GET", "/api/crew/projects/p-app/maintenance");
    expect(maintenance.body).toMatchObject({ features: expect.arrayContaining([expect.objectContaining({ id: "feat-format", healthState: "at_risk" })]) });
    expect(api.handle("GET", "/api/crew/projects/p-app/continuity").body).toMatchObject({ checkpoints: [expect.objectContaining({ id: "ckpt-restart", status: "paused_for_owner" })] });
    expect(api.handle("GET", "/api/crew/projects/p-app/workspaces").body).toMatchObject({ workspaces: [expect.objectContaining({ id: "ws-1" })], grants: [expect.objectContaining({ id: "gr-1", scope: "read" })] });
    expect(api.handle("GET", "/api/crew/projects/p-app/always-on").body).toMatchObject({ observations: [expect.objectContaining({ id: "obs-1", kind: "design_drift", status: "open" })] });
    const inbox = api.handle("GET", "/api/crew/needs-you");
    expect(inbox.body).toMatchObject({ items: [expect.objectContaining({ kind: "repair_proposal", id: "prop-format" })] });
  });
  it("serves proposed runs and mutating actions", () => {
    api.reset("crew-nextgen-proposed");
    expect(api.handle("GET", "/api/crew/projects/p-app/reality").body).toMatchObject({ runs: [{ id: "run-proposed", status: "proposed" }] });
    expect(api.handle("POST", "/api/crew/projects/p-app/maintenance/watcher", { enabled: false }).body).toMatchObject({ features: expect.arrayContaining([expect.objectContaining({ watcherEnabled: false })]) });
    expect(api.handle("POST", "/api/crew/projects/p-app/routines/rt-review/approve", { sourceRevision: "a41c9e2" }).body).toMatchObject({ status: "completed" });
  });
});
