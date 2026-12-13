import { expect, it } from "vitest";
import { activityRows, filterActivity } from "../src/features/panels/activity/activityView";
import type { ThreadBotsResponse } from "../src/generated/ThreadBotsResponse";
import { applyEvents, emptyLog } from "../src/product/timeline/projection";
import { createMockApi } from "./api";

it("keeps both failed attempts and two real revisions in one project, then clears the plan for Attach", () => {
  const api = createMockApi();
  api.reset("invoice-plan");
  const rows = activityRows(applyEvents("t-done", emptyLog, api.events("t-done", 0)));
  const failures = filterActivity(rows, "failures");
  expect(failures.map((row) => row.label)).toEqual(["Edit failed · invoices.csv", "Edit failed · invoices.csv"]);
  expect(new Set(failures.map((row) => row.entry.seq)).size).toBe(2);
  const history = "/api/threads/t-done/session-plan/history";
  expect(api.handle("GET", history).body).toMatchObject([
    { revision: 2, plan: { steps: [{ completed: true }, { id: "dates" }, { id: "verify" }] } },
    { revision: 1, plan: { steps: [{ completed: false }, { id: "dates" }] } },
  ]);
  expect(api.handle("GET", "/api/projects/p-app/session-plans").body).toMatchObject([
    { thread_id: "t-done", revision: 2, completed_steps: 1, total_steps: 3 },
  ]);
  expect(api.handle("GET", "/api/projects/p-site/session-plans").body).toEqual([]);
  api.reset("invoice-session");
  expect(api.handle("GET", history).body).toEqual([]);
});

it("keeps separate reviewer evidence on the same assignment while another channel recovers", () => {
  const api = createMockApi();
  api.reset("crew-invoice");
  const read = (id: string) => api.handle("GET", `/api/crew/threads/${id}/bots`);
  expect(read("t-approval").status).toBe(503);
  expect(read("t-approval").status).toBe(200);
  const { bots } = read("t-done").body as ThreadBotsResponse;
  expect(bots.map((bot) => bot.status_label)).toEqual(["Done", "Failed"]);
  expect(new Set(bots.map((bot) => bot.worker_thread_id)).size).toBe(2);
  for (const bot of bots) {
    expect(bot.active_task_id).toBe("task-invoice");
    const worker = api.threads.find((thread) => thread.id === bot.worker_thread_id);
    expect(worker?.lifecycle?.parent_thread_id).toBe("t-done");
    expect(api.events(worker!.id, 0).length).toBeGreaterThan(0);
  }
  expect(api.handle("GET", "/api/crew/flow/tasks/task-invoice").body).toMatchObject({ row: { id: "task-invoice" } });
});

it("eng2-plan-receipt shows an unconfirmed first attempt and one confirmed retry only in the receipt fixture", () => {
  const api = createMockApi();
  const receipts = () => activityRows(applyEvents("t-done", emptyLog, api.events("t-done", 0)), "t-done")
    .filter((row) => row.receipt).map((row) => [row.label, row.entry.detail]);
  api.reset("invoice-receipt");
  expect(receipts()).toEqual([
    ["Plan revision 2 · Prepared", "Attempt 1 · Inclusion unconfirmed"],
    ["Plan revision 2 · Included", "Attempt 2 · Constraints masked"],
  ]);
  api.reset("invoice-session");
  expect(receipts()).toEqual([]);
});

it("eng2-run-decisions opens a workspace sequence without assignment-only launchers", () => {
  const api = createMockApi();
  api.reset("crew-invoice");
  api.reset("crew-decisions");
  for (const thread of api.threads.filter((row) => row.project_id === "p-app")) {
    expect(api.handle("GET", "/api/crew/threads/" + thread.id + "/bots").body).toMatchObject({ bots: [] });
  }
  expect(api.handle("GET", "/api/crew/flow/tasks/task-invoice/gates").body).toMatchObject({
    task: "task-invoice", gates: [{ lane: "Docs" }, { at: "" }, { stage: "checks" }, { lane: "Correctness" }],
  });
});
