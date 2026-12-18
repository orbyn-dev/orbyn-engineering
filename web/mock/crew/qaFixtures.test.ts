import { beforeEach, describe, expect, it } from "vitest";
import { createMockApi, type MockApi } from "../api.ts";
import type { AutopilotDigestClaim } from "../../src/generated/AutopilotDigestClaim.ts";
import type { DirectBotMessageResponse } from "../../src/generated/DirectBotMessageResponse.ts";
import type { DirectBotMessagesResponse } from "../../src/generated/DirectBotMessagesResponse.ts";
import type { NeedsYouNotified } from "../../src/generated/NeedsYouNotified.ts";
import type { SessionPlanState } from "../../src/generated/SessionPlanState.ts";
import type { ThreadSessionView } from "../../src/generated/ThreadSessionView.ts";
import type { QueuedMessage } from "../../src/generated/QueuedMessage.ts";

let api: MockApi;

beforeEach(() => {
  api = createMockApi({ stepMs: 0 });
  api.reset("crew");
});

const session = (threadId: string): ThreadSessionView => api.handle("GET", "/api/crew/threads/" + threadId + "/session").body as ThreadSessionView;
const plan = (threadId: string): SessionPlanState => api.handle("GET", "/api/threads/" + threadId + "/session-plan").body as SessionPlanState;

describe("QA Round-16 fixture: seeded direct workers", () => {
  it("queues direct messages to the crew-invoice seeded dates and fixture workers instead of 400", () => {
    api.reset("crew-invoice");
    const profile = api.handle("GET", "/api/crew/projects/p-app/profile").body as { state: string; roster: Array<{ id: string; enabled: boolean }> };
    expect(profile.state).toBe("ready");
    expect(profile.roster.map((bot) => bot.id)).toEqual(expect.arrayContaining(["dates", "fixture"]));
    const body = (clientId: string, text: string) => ({ project_id: "p-app", client_message_id: clientId, text, action: "queue" });
    for (const [bot, client] of [["dates", "qa-dates-1"], ["fixture", "qa-fixture-1"]] as const) {
      const sent = api.handle("POST", "/api/crew/threads/t-done/bots/" + bot + "/messages", body(client, "Please re-check the invoice sample."));
      expect(sent.status, bot).toBe(200);
      const message = (sent.body as DirectBotMessageResponse).message;
      expect(message.status, bot).toBe("queued");
      expect(message.bot_id, bot).toBe(bot);
      expect(message.queued_text, bot).toBe("Please re-check the invoice sample.");
      const listed = api.handle("GET", "/api/crew/threads/t-done/bots/" + bot + "/messages").body as DirectBotMessagesResponse;
      expect(listed.messages, bot).toHaveLength(1);
      expect(listed.messages[0]?.status, bot).toBe("queued");
    }
    const ghost = api.handle("POST", "/api/crew/threads/t-done/bots/ghost/messages", body("qa-ghost", "Hello"));
    expect(ghost.status).toBe(400);
  });
});

describe("QA Round-16 fixture: digest claim and needs-you notify", () => {
  it("answers digest claim honestly (no local-day model) and claims current needs-you items once", () => {
    api.reset("crew");
    const digest = api.handle("POST", "/api/crew/autopilot/digest/claim");
    expect(digest.status).toBe(200);
    expect(digest.body as AutopilotDigestClaim).toEqual({ claimed: false });

    const listed = api.handle("GET", "/api/crew/needs-you").body as { items: Array<{ kind: string; id: string }>; count: number };
    expect(listed.items.length).toBeGreaterThan(0);
    const ref = { kind: listed.items[0]!.kind, id: listed.items[0]!.id };
    const first = api.handle("POST", "/api/crew/needs-you/notify", { items: [ref] });
    expect(first.status).toBe(200);
    expect((first.body as NeedsYouNotified).claimed).toEqual([ref]);
    const second = api.handle("POST", "/api/crew/needs-you/notify", { items: [ref] });
    expect((second.body as NeedsYouNotified).claimed).toEqual([]);

    // A ref that is not a current item is never claimed; malformed payloads are refused.
    const unknown = api.handle("POST", "/api/crew/needs-you/notify", { items: [{ kind: "task_needs_person", id: "nope" }] });
    expect(unknown.status).toBe(200);
    expect((unknown.body as NeedsYouNotified).claimed).toEqual([]);
    expect(api.handle("POST", "/api/crew/needs-you/notify", { items: "no" }).status).toBe(400);

    api.reset("crew-invoice");
    expect((api.handle("POST", "/api/crew/autopilot/digest/claim").body as AutopilotDigestClaim)).toEqual({ claimed: false });
    const invoiceRef = { kind: "background_review", id: "bg-ci" };
    const claimed = api.handle("POST", "/api/crew/needs-you/notify", { items: [invoiceRef] });
    expect(claimed.status).toBe(200);
    expect((claimed.body as NeedsYouNotified).claimed).toEqual([]);
  });
});

describe("QA Round-16 replay fixtures: To-dos, Ready/claim, Verification unknown, interrupted Resume", () => {
  it("seeds a Chief plan and worker plan steps on t-done, with a Ready task and Completed · Verification unknown", () => {
    api.reset("crew-goals");
    const tDonePlan = plan("t-done");
    expect(tDonePlan.plan?.title).toBe("Explain how the event log resumes");
    expect(tDonePlan.plan?.steps.map((step) => [step.title, step.status])).toEqual([
      ["Read the event-log resume path", "completed"],
      ["Check the replay fixtures", "completed"],
      ["Confirm the event-log schema", "completed"],
      ["Trace replay from the last recorded event", "in_progress"],
      ["Report the resume behaviour", "pending"],
      ["Add the replay boundary check", "pending"],
      ["Verify replay from the last recorded event", "pending"],
      ["Review the replay boundary", "pending"],
      ["Document the resume limits", "pending"],
      ["Run the event-log check", "pending"],
    ]);
    // Z4: the Chief plan moved 11 -> 11 -> 8 -> 10; the latest 10 are 3 complete, 1 in progress, 6 pending.
    const history = api.handle("GET", "/api/threads/t-done/session-plan/history").body as SessionPlanState[];
    expect(history.map((state) => state.plan?.steps.length)).toEqual([10, 8, 11, 11]);
    expect(tDonePlan.plan?.steps.filter((step) => step.completed)).toHaveLength(3);
    expect(tDonePlan.plan?.steps.filter((step) => step.status === "in_progress")).toHaveLength(1);

    const view = session("t-done");
    const tasks = new Map(view.shared_tasks.map((task) => [task.id, task]));
    // Z4: 8 shared tasks: 2 complete, 1 in progress, 1 Ready, 4 blocked; ids kept from round 16.
    expect(view.shared_tasks).toHaveLength(8);
    expect(tasks.get("resume-trace")).toMatchObject({ state: "completed", verification: "unknown" });
    expect(tasks.get("event-log-fixtures")).toMatchObject({ state: "completed", verification: "verified" });
    expect(tasks.get("trace-replay")).toMatchObject({ state: "in_progress" });
    expect(tasks.get("resume-report")).toMatchObject({ state: "pending", blocked_by: [] });
    expect(tasks.get("resume-check")).toMatchObject({ state: "blocked", blocked_by: ["resume-report"] });
    expect(tasks.get("event-log-boundary")).toMatchObject({ state: "blocked", blocked_by: ["trace-replay"] });
    expect(tasks.get("event-log-review")).toMatchObject({ state: "blocked", blocked_by: ["event-log-boundary"] });
    expect(tasks.get("event-log-limits")).toMatchObject({ state: "blocked", blocked_by: ["trace-replay"] });
    expect(view.shared_tasks.filter((task) => task.state === "completed")).toHaveLength(2);
    expect(view.shared_tasks.filter((task) => task.state === "in_progress")).toHaveLength(1);
    expect(view.shared_tasks.filter((task) => task.state === "pending")).toHaveLength(1);
    expect(view.shared_tasks.filter((task) => task.state === "blocked")).toHaveLength(4);

    // Claim / attempt-ID linkage: one current attempt plus superseded history; a Ready row has no claim.
    const traceAttempts = tasks.get("trace-replay")!.attempts;
    expect(traceAttempts.map((attempt) => [attempt.task_id, attempt.state, attempt.superseded])).toEqual([
      ["trace-replay-0", "failed", true],
      ["trace-replay-1", "running", false],
    ]);
    expect(tasks.get("resume-report")!.attempts).toEqual([]);
    expect(tasks.get("resume-report")).toMatchObject({ task_revision: "rev-4", planned_role: "builder", acceptance_checks: ["npm test -- event-log"] });
    expect(tasks.get("resume-report")!.brief).toContain("Write down where replay resumes");
    expect(tasks.get("resume-report")!.write_scope).toEqual(["docs/event-log-resume.md", "src/features/eventLog/resume.ts"]);

    const unknownNotice = view.notices.find((notice) => notice.code === "verification_unknown")!;
    expect(unknownNotice).toMatchObject({ tone: "warning", task_id: "resume-trace", attempt_id: "resume-trace-1" });
    expect(unknownNotice.reason).toContain("No check result was recorded");
    // Worker-local plan: 8 items (2 complete, 1 in progress, 5 pending), separate from the board.
    const runningWorker = view.workers.find((candidate) => candidate.group === "running")!;
    expect(runningWorker.bot_id).toBe("build");
    expect((runningWorker.plan ?? []).map((step) => [step.text, step.status])).toEqual([
      ["Read the event-log resume path", "completed"],
      ["Check the replay fixtures", "completed"],
      ["Trace replay from the last recorded event", "in_progress"],
      ["Add the replay boundary check", "pending"],
      ["Verify replay from the last event", "pending"],
      ["Review the replay boundary", "pending"],
      ["Document the resume limits", "pending"],
      ["Run the event-log check", "pending"],
    ]);
    const completedWorker = view.workers.find((candidate) => candidate.group === "settled")!;
    expect(completedWorker.plan).toHaveLength(8);
    expect(runningWorker.verified_result).toBeNull();
    expect(completedWorker.verified_result).toBe(false);
    expect(view.deliverables?.map((row) => row.state)).toEqual(["presented", "changed"]);
  });

  it("seeds a held queued message and plan on the interrupted thread, releases the hold on queue/resume, and shows verification unknown", () => {
    api.reset("crew");
    const tInterruptedPlan = plan("t-interrupted");
    expect(tInterruptedPlan.plan?.title).toBe("Backfill audit rows after the crash");
    expect(tInterruptedPlan.plan?.steps.map((step) => step.title)).toEqual([
      "Inspect the crash and the last recorded audit row",
      "Backfill the missing audit rows",
      "Verify the audit rows",
    ]);
    const queued = api.handle("GET", "/api/threads/t-interrupted/queue").body as QueuedMessage[];
    expect(queued).toHaveLength(1);
    expect(queued[0]).toMatchObject({ id: "q-held-interrupted", held: true, thread_id: "t-interrupted" });
    expect(queued[0]?.prompt).toContain("Backfill the missing audit rows");
    expect(api.handle("POST", "/api/threads/t-interrupted/queue/resume").status).toBe(204);
    const after = api.handle("GET", "/api/threads/t-interrupted/queue").body as QueuedMessage[];
    expect(after[0]?.held).toBe(false);

    const view = session("t-interrupted");
    const tasks = new Map(view.shared_tasks.map((task) => [task.id, task]));
    expect(tasks.get("inspect-crash")).toMatchObject({ state: "completed", verification: "unknown" });
    expect(tasks.get("backfill-audit")).toMatchObject({ state: "pending", blocked_by: [] });
    expect(tasks.get("verify-audit")).toMatchObject({ state: "blocked", blocked_by: ["backfill-audit"] });
    const notice = view.notices.find((candidate) => candidate.code === "verification_unknown")!;
    expect(notice.task_id).toBe("inspect-crash");
    const worker = view.workers.find((candidate) => candidate.bot_id === "build")!;
    expect((worker.plan ?? []).map((step) => step.text)[1]).toBe("Backfill the missing audit rows");
  });

  it("seeds the invoice plan on crew-invoice and keeps its Ready row, verification pending and checkpoint notice", () => {
    api.reset("crew-invoice");
    const invoicePlan = plan("t-done");
    expect(invoicePlan.plan?.title).toBe("Improve invoice exports");
    expect(invoicePlan.plan?.steps.map((step) => step.title)).toEqual([
      "Check column order", "Resolve two failed date edits", "Verify the download",
    ]);
    const view = session("t-done");
    const tasks = new Map(view.shared_tasks.map((task) => [task.id, task]));
    expect(tasks.get("dates")).toMatchObject({ state: "completed", verification: "pending" });
    expect(tasks.get("docs")).toMatchObject({ state: "pending", blocked_by: [] });
    expect(view.notices.map((notice) => notice.code)).toEqual(expect.arrayContaining(["checkpoint_requested", "verification_pending"]));
    expect(view.deliverables?.map((row) => row.state)).toEqual(["verified", "changed", "missing", "moved", "presented"]);
  });
});

describe("Round-17 fixture: F5 plan restore sequence and W3 crash-loop held state", () => {
  it("seeds lost -> requested -> restored on t-done and restored-plan worker events for Explain", () => {
    api.reset("crew-goals");
    const view = session("t-done");
    const codes = view.notices.map((notice) => notice.code);
    expect(codes).toEqual(expect.arrayContaining(["worker_plan_lost", "worker_plan_restore_requested", "worker_plan_restored", "verification_unknown"]));
    const running = view.workers.find((worker) => worker.group === "running")!;
    const completed = view.workers.find((worker) => worker.group === "settled")!;
    expect((running as unknown as { plan_recovery?: { state: string; item_count?: number; unfinished?: number } }).plan_recovery).toMatchObject({ state: "restored", item_count: 8, unfinished: 5 });
    expect((completed as unknown as { plan_recovery?: { state: string } }).plan_recovery).toMatchObject({ state: "awaiting" });
    // Explain reads the restored-plan context source + crew.plan_restore event on the worker's own thread.
    const events = api.events("w-trace-replay-1", 0);
    const names = events.map((event) => event.event.type === "CUSTOM" ? event.event.name : event.event.type);
    expect(names).toEqual(expect.arrayContaining(["context.injection", "crew.plan_restore"]));
    const injection = events.find((event) => event.event.type === "CUSTOM" && event.event.name === "context.injection")!;
    const value = injection.event.type === "CUSTOM" ? injection.event.value as { restore?: { required_restored?: string[] }; sources?: Array<{ kind: string }> } : {};
    expect(value.restore?.required_restored).toContain("worker_plan");
    expect(value.sources?.some((source) => source.kind === "restored_plan")).toBe(true);
  });

  it("keeps the F5 unavailable state on t-interrupted and a separate crew-crash-loop held state", () => {
    api.reset("crew");
    const interrupted = session("t-interrupted");
    const unavailable = interrupted.workers.find((worker) => worker.group === "settled")!;
    expect((unavailable as unknown as { plan_recovery?: { state: string } }).plan_recovery).toMatchObject({ state: "unavailable" });
    expect(interrupted.notices.map((notice) => notice.code)).toEqual(expect.arrayContaining(["worker_plan_lost", "worker_plan_unavailable", "verification_unknown"]));

    api.reset("crew-crash-loop");
    const crash = session("t-interrupted");
    const held = crash.shared_tasks.find((task) => task.id === "inspect-crash")!;
    expect(held.state).toBe("needs_person");
    expect(crash.workers).toHaveLength(1);
    expect(crash.workers[0]).toMatchObject({ group: "attention", status_label: "Needs person · automatic resume paused", task_id: "inspect-crash-1" });
    // The normal crew scenario still keeps the completed + Ready + blocked replay ids on t-interrupted.
    api.reset("crew");
    const normal = session("t-interrupted");
    expect(normal.shared_tasks.map((task) => task.id)).toEqual(["inspect-crash", "backfill-audit", "verify-audit"]);
    expect(normal.shared_tasks[0]?.state).toBe("completed");
  });
});


describe("Round-18 QA gap: worker tool-groups", () => {
  it("answers the worker thread's tool-groups read with an honest empty trusted-group list, not a 404", () => {
    api.reset("crew-goals");
    const answer = api.handle("GET", "/api/crew/threads/w-trace-replay-1/tool-groups");
    expect(answer.status).toBe(200);
    expect(answer.body).toEqual({ thread_id: "w-trace-replay-1", groups: [] });
    api.reset("crew");
    expect(api.handle("GET", "/api/crew/threads/w-resume-trace-1/tool-groups").status).toBe(200);
    api.reset("default");
    expect(api.handle("GET", "/api/crew/threads/w-trace-replay-1/tool-groups").status).toBe(404);
  });
});

describe("Round-20 Plan E fixtures (crew-plan-e)", () => {
  it("serves K5 inventory, K7 attempt history, K3 selected/receipts and provider compaction rows only on crew-plan-e", () => {
    api.reset("crew-plan-e");
    const view = api.handle("GET", "/api/crew/threads/t-done/session").body as unknown as {
      skill_inventory?: { added: string[]; changed: string[]; removed: string[]; added_omitted: number; changed_omitted: number; inventory_complete: boolean; at: string; note: string };
      workers: Array<{ bot_id: string; context?: { attempts?: Array<{ attempt_id: string; added_count: number; changed_count: number }>; history_complete?: boolean; attempts_omitted?: number } }>;
    };
    expect(view.skill_inventory).toMatchObject({ added: ["library:release-checklist"], changed: ["library:invoice-export", "device:csv-audit"], removed: [], changed_omitted: 1, inventory_complete: false });
    const running = view.workers.find((worker) => worker.bot_id === "build")!;
    expect(running.context?.attempts?.map((attempt) => attempt.attempt_id)).toEqual(["attempt-1", "attempt-2", "trace-replay-0", "attempt-4", "trace-replay-1"]);
    expect(running.context).toMatchObject({ history_complete: false, attempts_omitted: 2 });
    expect(running.context?.attempts?.[4]).toMatchObject({ added_count: 1, changed_count: 2 });

    const events = api.events("w-trace-replay-1", 0);
    const names = events.map((event) => event.event.type === "CUSTOM" ? event.event.name : event.event.type);
    expect(names.filter((name) => name === "skill.loaded")).toHaveLength(4);
    expect(names.filter((name) => name === "context.compacted")).toHaveLength(4);
    const loaded = events.find((event) => event.event.type === "CUSTOM" && event.event.name === "skill.loaded")!;
    expect(loaded.event.type === "CUSTOM" ? loaded.event.value : null).toMatchObject({ skill_id: "invoice-export", selection_basis: "explicit_profile", purpose: "Verify the invoice export against the recorded dates." });
    expect(api.events("t-done", 0).some((event) => event.event.type === "CUSTOM" && event.event.name === "skill.inventory")).toBe(true);

    api.reset("crew-plan-e");
    const approval = api.handle("GET", "/api/crew/threads/t-approval/session").body as unknown as { workers: Array<{ bot_id: string; context?: { attempts?: unknown[]; history_complete?: boolean } }> };
    expect(approval.workers.find((worker) => worker.bot_id === "build")?.context).toMatchObject({ attempts: [], history_complete: true });

    // Existing scenarios stay untouched: no Plan E inventory/attempts/events.
    api.reset("crew-goals");
    const plain = api.handle("GET", "/api/crew/threads/t-done/session").body as unknown as { skill_inventory?: unknown; workers: Array<{ bot_id: string; context?: unknown }> };
    expect(plain.skill_inventory).toBeUndefined();
    expect(plain.workers.find((worker) => worker.bot_id === "build")?.context).toBeUndefined();
    expect(api.events("w-trace-replay-1", 0).some((event) => event.event.type === "CUSTOM" && event.event.name === "skill.loaded")).toBe(false);
  });
});

describe("Round-21 K9-a restore-context fixtures", () => {
  it("serves restore states, candidates and applied context evidence only on restore scenarios", () => {
    const session = (thread = "t-done") => api.handle("GET", `/api/crew/threads/${thread}/session`).body as unknown as {
      environment: { trusted: boolean };
      workers: Array<{ worker_thread_id: string; context_restore?: { state: string; reason?: string | null; items?: Array<{ id: string; kind: string }> }; context?: { required_restored?: string[]; sources?: Array<{ kind: string; name?: string; version?: string; bytes?: number }> } }>;
    };
    api.reset("crew-restore-context");
    const target = session().workers.find((worker) => worker.worker_thread_id === "w-trace-replay-1")!;
    expect(target.context_restore).toBeUndefined();
    expect(target.context?.required_restored).toEqual(["worker_plan"]);
    const candidates = api.handle("GET", "/api/crew/threads/t-done/session/restore/candidates?worker=w-trace-replay-1").body as { candidates: Array<{ id: string }>; total: number; secret_omitted: number };
    expect(candidates.candidates).toHaveLength(12);
    expect(candidates.secret_omitted).toBe(1);
    expect(JSON.stringify(candidates)).not.toContain("secret text");

    api.reset("crew-restore-context-pending");
    expect(session().workers.find((worker) => worker.worker_thread_id === "w-trace-replay-1")?.context_restore).toMatchObject({ state: "requested", items: [{ id: "message:m-restore-assistant-1" }, { id: "decision:decision:d-restore-1" }, { id: "approval:approval:appr-restore-1" }, { id: "verification:evidence:ev-restore-1" }] });
    api.reset("crew-restore-context-unavailable");
    expect(session().workers.find((worker) => worker.worker_thread_id === "w-trace-replay-1")?.context_restore).toMatchObject({ state: "unavailable", reason: "source_changed" });
    api.reset("crew-restore-context-superseded");
    expect(session().workers.find((worker) => worker.worker_thread_id === "w-trace-replay-1")?.context_restore).toMatchObject({ state: "superseded", reason: "episode_superseded" });

    api.reset("crew-restore-context-applied");
    const appliedView = session();
    const applied = appliedView.workers.find((worker) => worker.worker_thread_id === "w-trace-replay-1")!;
    expect(applied.context_restore).toMatchObject({ state: "applied" });
    expect(applied.context?.required_restored).toEqual(["worker_plan", "recorded_context"]);
    expect(applied.context?.sources?.filter((source) => source.kind === "restored_item")).toHaveLength(4);
    const events = api.events("w-trace-replay-1", 0);
    expect(events.some((event) => event.event.type === "CUSTOM" && event.event.name === "crew.context_restore")).toBe(true);
    expect(events.some((event) => event.event.type === "CUSTOM" && event.event.name === "context.injection" && JSON.stringify(event.event.value).includes("restored_item"))).toBe(true);

    api.reset("crew-restore-context-untrusted");
    expect(session().environment.trusted).toBe(false);
    expect(api.handle("GET", "/api/crew/threads/t-done/session/restore/candidates?worker=w-trace-replay-1").status).toBe(403);

    // Existing scenarios carry no restore state and no restore candidates.
    api.reset("crew-plan-e");
    const plain = session();
    expect(plain.workers.find((worker) => worker.worker_thread_id === "w-trace-replay-1")?.context_restore).toBeUndefined();
    expect(api.handle("GET", "/api/crew/threads/t-done/session/restore/candidates?worker=w-trace-replay-1").body).toMatchObject({ code: "restore_no_compaction" });
  });
});

describe("Round-24 G11 delegated-work fixtures", () => {
  type G11View = { workers: Array<{ group: string }>; shared_tasks: Array<{ state: string; verification: string }>; background_jobs: Array<{ state: string }>; delegated_work?: { state: string; reason?: string; running_workers: number; waiting_workers: number; open_tasks: number; awaiting_verification: number; blocked_tasks: number; ready_tasks: number; running_jobs: number; queued_direct_messages: number; at: string } };
  const viewOf = (scenario: Parameters<typeof api.reset>[0]) => { api.reset(scenario); return api.handle("GET", "/api/crew/threads/t-done/session").body as unknown as G11View; };
  it("derives work_remaining, queued/jobs, waiting-only, complete, none and unknown consistently with the view", () => {
    const open = viewOf("crew-g11");
    expect(open.delegated_work).toMatchObject({ state: "work_remaining", running_workers: 1, waiting_workers: 1, open_tasks: 1, awaiting_verification: 1, blocked_tasks: 4, ready_tasks: 1, running_jobs: 0, queued_direct_messages: 0 });
    expect(open.workers.filter((w) => w.group === "running")).toHaveLength(1);
    expect(open.workers.filter((w) => w.group === "waiting" || w.group === "attention")).toHaveLength(1);
    expect(open.shared_tasks.filter((t) => t.state === "blocked")).toHaveLength(4);
    expect(open.shared_tasks.filter((t) => t.state === "pending")).toHaveLength(1);
    expect(open.background_jobs.filter((j) => j.state === "running")).toHaveLength(0);

    const queued = viewOf("crew-g11-queued-jobs");
    expect(queued.delegated_work).toMatchObject({ state: "work_remaining", running_jobs: 1, queued_direct_messages: 1 });
    expect(queued.background_jobs.filter((j) => j.state === "running")).toHaveLength(1);

    const waiting = viewOf("crew-g11-waiting");
    expect(waiting.delegated_work).toMatchObject({ state: "work_remaining", running_workers: 0, waiting_workers: 1, open_tasks: 0, awaiting_verification: 0, blocked_tasks: 0, ready_tasks: 0, running_jobs: 0, queued_direct_messages: 0 });
    expect(waiting.workers.every((w) => w.group === "waiting" || w.group === "attention")).toBe(true);
    expect(waiting.shared_tasks).toHaveLength(0);

    const complete = viewOf("crew-g11-complete");
    expect(complete.delegated_work).toMatchObject({ state: "complete", running_workers: 0, waiting_workers: 0, open_tasks: 0, awaiting_verification: 0, blocked_tasks: 0, ready_tasks: 0, running_jobs: 0, queued_direct_messages: 0 });
    expect(complete.shared_tasks.every((t) => t.state === "completed" && t.verification === "verified")).toBe(true);
    expect(complete.workers.every((w) => w.group === "settled")).toBe(true);
    expect(complete.background_jobs.some((j) => j.state === "running")).toBe(false);

    const none = viewOf("crew-g11-none");
    expect(none.delegated_work).toMatchObject({ state: "none", running_workers: 0, waiting_workers: 0, open_tasks: 0, awaiting_verification: 0, blocked_tasks: 0, ready_tasks: 0, running_jobs: 0, queued_direct_messages: 0 });
    expect(none.workers).toHaveLength(0);
    expect(none.shared_tasks).toHaveLength(0);
    expect(none.background_jobs).toHaveLength(0);

    const unknown = viewOf("crew-g11-unknown");
    expect(unknown.delegated_work).toMatchObject({ state: "unknown", reason: "data_incomplete" });

    // Existing scenarios keep no delegated_work field (older payloads remain valid).
    const plain = viewOf("crew-plan-e");
    expect(plain.delegated_work).toBeUndefined();
  });
});

describe("Round-25 R16 failed-start and plugins overview error fixtures", () => {
  it("seeds a dispatch-failure declined row and a run-admission uncertain row, and they exist only in the scenario", () => {
    api.reset("crew-direct-failed-start");
    const listed = api.handle("GET", "/api/crew/threads/t-approval/bots/build/messages");
    expect(listed.status).toBe(200);
    const rows = (listed.body as { messages: Array<{ id: string; status: string; reason?: string | null; action: string; queued_text?: string | null; attachments: Array<{ name: string }> }> }).messages;
    expect(rows.map((row) => row.id)).toEqual(["msg-start-uncertain-1", "msg-failed-start-1"]);
    expect(rows[1]).toMatchObject({ status: "declined", action: "send", reason: "The message was not dispatched: The bot session could not be reached." });
    expect(rows[1]).not.toHaveProperty("queued_text");
    expect(rows[1]!.attachments.map((attachment) => attachment.name)).toEqual(["keyboard-focus.png", "focus-trace.log"]);
    expect(rows[0]).toMatchObject({ status: "uncertain", action: "send", reason: "The bot session did not confirm the run." });
    expect(rows[0]).not.toHaveProperty("queued_text");
    expect(rows[0]!.attachments.map((attachment) => attachment.name)).toEqual(["keyboard-spec.png"]);

    api.reset("crew");
    const after = api.handle("GET", "/api/crew/threads/t-approval/bots/build/messages");
    expect((after.body as { messages: unknown[] }).messages).toHaveLength(0);
  });

  it("fails GET /api/plugins with a service message in plugins-overview-error and recovers after reset", () => {
    api.reset("plugins-overview-error");
    const failed = api.handle("GET", "/api/plugins");
    expect(failed.status).toBe(500);
    expect(failed.body).toEqual({ code: "plugins_unavailable", message: "Couldn't load plugins. The plugin service did not answer." });

    api.reset("default");
    const ok = api.handle("GET", "/api/plugins");
    expect(ok.status).toBe(200);
    expect((ok.body as { plugins: unknown[] }).plugins.length).toBeGreaterThan(0);
  });
});

describe("Round-26 R16 reason_code fixtures", () => {
  it("seeds coded rows plus legacy-prefix, free-form and removed rows", () => {
    api.reset("crew-direct-failed-start-code");
    const listed = api.handle("GET", "/api/crew/threads/t-approval/bots/build/messages");
    expect(listed.status).toBe(200);
    const rows = (listed.body as { messages: Array<{ id: string; status: string; reason_code?: string | null; reason?: string | null }> }).messages;
    expect(rows.map((row) => row.id)).toEqual(["msg-removed-code", "msg-freeform", "msg-legacy-prefix", "msg-code-not-dispatched"]);
    expect(rows[3]).toMatchObject({ status: "declined", reason_code: "not_dispatched", reason: "The message was not dispatched: The bot session could not be reached." });
    expect(rows[2]).toMatchObject({ status: "declined", reason: "The message was not dispatched: The bot session could not be reached." });
    expect(rows[2]).not.toHaveProperty("reason_code");
    expect(rows[1]).toMatchObject({ status: "declined", reason: "Could not resolve the saved model for 'Builder': no unique match." });
    expect(rows[1]).not.toHaveProperty("reason_code");
    expect(rows[0]).toMatchObject({ status: "declined", reason_code: "removed_before_start", reason: "Removed before it started." });
  });
});

describe("Round-26 G11 dedicated Explain row fixture", () => {
  it("seeds the Builder worker log with the authenticated delegated_work source and a matching session worker", () => {
    api.reset("crew-explain-delegated-work");
    const list = api.events("w-build", 0);
    const injection = list.find((wire) => wire.event.type === "CUSTOM" && wire.event.name === "context.injection")! as unknown as { event: { value: { sources: Array<{ kind: string; name: string; origin: string; state?: string; note?: string; running_workers?: number; blocked_tasks?: number }> } } };
    const injectionValue = injection.event.value;
    const row = injectionValue.sources.find((entry) => entry.kind === "delegated_work")!;
    expect(row).toMatchObject({ name: "Delegated work status", origin: "Crew board", state: "work_remaining", running_workers: 1, blocked_tasks: 4 });
    expect(row.note).toContain("Counts may change while work runs; does not prove the model used it. Data only; starts no work.");
    const session = api.handle("GET", "/api/crew/threads/t-approval/session").body as unknown as { workers: Array<{ worker_thread_id: string; bot_id: string }> };
    expect(session.workers.some((worker) => worker.worker_thread_id === "w-build" && worker.bot_id === "build")).toBe(true);
  });
});
