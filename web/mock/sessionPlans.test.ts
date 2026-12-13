import { expect, it } from "vitest";
import type { SessionPlanState } from "../src/generated/SessionPlanState";
import { createMockApi } from "./api";

const path = "/api/threads/t-done/session-plan";
const plan = { id: "", title: "Invoice exports", markdown: "# Exports", constraints: "", steps: [{ id: "first", title: "Check CSV", completed: false }] };

it("keeps immutable session revisions scoped to a thread, including detach and reattach", () => {
  const api = createMockApi();
  const save = (expected_revision: number, next: typeof plan | null) => api.handle("POST", path, { expected_revision, plan: next });
  expect(api.handle("GET", path).body).toEqual({ revision: 0, plan: null });
  const first = save(0, plan).body as SessionPlanState;
  const id = first.plan!.id;
  expect(id).toBeTruthy();
  expect(api.handle("GET", "/api/threads/t-approval/session-plan").body).toEqual({ revision: 0, plan: null });
  expect(save(0, null).status).toBe(409);
  expect(save(1, plan).status).toBe(409);
  expect(api.handle("POST", path, { expected_revision: 1 }).status).toBe(400);
  expect(save(1, { ...plan, id, title: "Reviewed" }).status).toBe(200);
  expect(save(2, null).body).toEqual({ revision: 3, plan: null });
  const next = save(3, plan).body as SessionPlanState;
  expect(next.plan!.id).not.toBe(id);
  expect(api.handle("GET", path + "/history").body).toEqual([
    next, { revision: 3, plan: null }, { revision: 2, plan: { ...plan, id, title: "Reviewed" } }, first,
  ]);
});

it("rejects duplicate step IDs and does not change the revision", () => {
  const api = createMockApi();
  expect(api.handle("POST", path, { expected_revision: 0, plan: { ...plan, steps: [...plan.steps, ...plan.steps] } }).status).toBe(400);
  expect(api.handle("GET", path).body).toEqual({ revision: 0, plan: null });
});

it("lists only attached project plans and never exposes the plan body or constraints", () => {
  const api = createMockApi();
  const summaries = "/api/projects/p-app/session-plans";
  const saved = api.handle("POST", path, { expected_revision: 0, plan }).body as SessionPlanState;
  expect(api.handle("GET", summaries).body).toEqual([{
    thread_id: "t-done", plan_id: saved.plan!.id, title: plan.title, revision: 1,
    completed_steps: 0, total_steps: 1, updated_at: expect.any(String),
  }]);
  expect(api.handle("GET", "/api/projects/p-site/session-plans").body).toEqual([]);
  api.handle("POST", path, { expected_revision: 1, plan: null });
  expect(api.handle("GET", summaries).body).toEqual([]);
});

it("checks evidence on completion, preserves omitted fields and honors explicit clearing", () => {
  const api = createMockApi();
  const step = { ...plan.steps[0]!, completed: true };
  const checked = { ...step, acceptance: "Dates match", evidence: "Observed on device" };
  const save = (revision: number, id: string, row: typeof step & { acceptance?: string; evidence?: string }) =>
    api.handle("POST", path, { expected_revision: revision, plan: { ...plan, id, steps: [row] } });
  expect(save(0, "", { ...checked, evidence: " " }).status).toBe(400);
  expect(save(0, "", { ...checked, acceptance: "é".repeat(1025) }).status).toBe(400);
  const first = save(0, "", checked).body as SessionPlanState;
  const id = first.plan!.id;
  expect(save(1, id, step).body).toMatchObject({ revision: 2, plan: { steps: [checked] } });
  expect(save(2, id, { ...step, acceptance: "New check" }).status).toBe(400);
  expect(save(2, id, { ...step, acceptance: "", evidence: "", completed: false }).body)
    .toMatchObject({ revision: 3, plan: { steps: [{ acceptance: "", evidence: "", completed: false }] } });
});

it("reopens transitive dependents when continuing without private evidence, leaving the source intact", () => {
  const api = createMockApi();
  const steps = [
    { id: "end", title: "Export", completed: true, depends_on: ["middle"] },
    { id: "middle", title: "Verify", completed: true, depends_on: ["first"] },
    { id: "first", title: "Dates", completed: true, acceptance: "Dates match", evidence: "Private receipt" },
    { id: "other", title: "Read", completed: true },
  ];
  const first = api.handle("POST", path, { expected_revision: 0, plan: { ...plan, steps } }).body as SessionPlanState;
  const link = api.handle("POST", path + "/continue", { expected_revision: 1, plan_id: first.plan!.id });
  expect(link.status).toBe(200);
  const id = (link.body as { target_thread_id: string }).target_thread_id;
  const copy = api.handle("GET", `/api/threads/${id}/session-plan`).body as SessionPlanState;
  expect(copy.plan!.steps.map((step) => step.completed)).toEqual([false, false, false, true]);
  expect(copy.plan!.steps[2]?.acceptance).toBe("Dates match");
  expect(JSON.stringify(copy)).not.toContain("Private receipt");
  expect(api.handle("GET", path).body).toEqual(first);
});
