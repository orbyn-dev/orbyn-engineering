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
    expect(tDonePlan.plan?.steps.map((step) => [step.title, step.completed])).toEqual([
      ["Read the event-log resume path", true],
      ["Trace replay from the last recorded event", false],
      ["Report the resume behaviour", false],
    ]);

    const view = session("t-done");
    const tasks = new Map(view.shared_tasks.map((task) => [task.id, task]));
    expect(tasks.get("resume-trace")).toMatchObject({ state: "completed", verification: "unknown" });
    expect(tasks.get("resume-report")).toMatchObject({ state: "pending", blocked_by: [] });
    expect(tasks.get("resume-check")).toMatchObject({ state: "blocked", blocked_by: ["resume-report"] });
    const unknownNotice = view.notices.find((notice) => notice.code === "verification_unknown")!;
    expect(unknownNotice).toMatchObject({ tone: "warning", task_id: "resume-trace", attempt_id: "resume-trace-1" });
    expect(unknownNotice.reason).toContain("No check result was recorded");
    const worker = view.workers.find((candidate) => candidate.bot_id === "build")!;
    expect((worker.plan ?? []).map((step) => step.text)).toEqual(["Read the event-log resume path", "Trace replay from the last recorded event", "Report the resume behaviour"]);
    expect(worker.verified_result).toBe(false);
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
