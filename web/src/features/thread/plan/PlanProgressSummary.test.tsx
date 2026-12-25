import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { projects, threads } from "../../../../mock/fixtures";
import type { SessionPlanAssignment } from "../../../generated/SessionPlanAssignment";
import type { SessionPlanState } from "../../../generated/SessionPlanState";
import { useConnection } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { wireWrites } from "../../../wire.test-support";
import * as assignments from "../../../api/endpoints/threads";
import { SessionPlanDialog } from "../session-plan/SessionPlanDialog";

const steps = [
  { id: "read", title: "Read docs", completed: true, evidence: "Private observation" },
  { id: "dates", title: "Check dates", completed: false },
  { id: "csv", title: "Create CSV", completed: false, depends_on: ["dates"] },
  { id: "columns", title: "Check columns", completed: true },
  { id: "download", title: "Download CSV", completed: false, depends_on: ["csv"] },
  { id: "review", title: "Review totals", completed: false },
];
let planId: string;

beforeEach(() => {
  const api = installMockFetch();
  useConnection.setState({ crewPreview: true });
  const source = threads().find((thread) => thread.id === "t-done")!;
  useWorkspace.setState({ projects: { data: projects, loading: false, error: null }, threads: { [source.id]: source } });
  const saved = api.handle("POST", "/api/threads/t-done/session-plan", {
    expected_revision: 0, plan: { id: "", title: "Invoices", markdown: "", constraints: "", steps },
  });
  expect(saved.status).toBe(200);
  planId = (saved.body as SessionPlanState).plan!.id;
});

afterEach(() => {
  vi.restoreAllMocks();
  useConnection.setState({ crewPreview: false });
});

const held = (id: string): SessionPlanAssignment => ({
  task_id: "task-" + id, plan_id: planId, revision: 1, step_id: id, task_state: "running",
  active: true, stale: false, claimed_at: null, started_at: null, accepted_at: null,
});

async function openSummary() {
  const user = userEvent.setup();
  render(<SessionPlanDialog threadId="t-done" onClose={vi.fn()} />);
  const summary = await screen.findByText("Plan summary");
  const panel = within(summary.closest("details")!);
  expect(panel.queryByRole("region")).toBeNull();
  await user.click(summary);
  await panel.findByRole("region", { name: "Ready to start" });
  return panel;
}

it("counts each stable step once and keeps its checklist state visible when Crew holds it", async () => {
  vi.spyOn(assignments, "readAssignments").mockResolvedValue([
    held("read"), held("dates"), { ...held("csv"), stale: true },
    { ...held("columns"), task_state: "passed", active: false },
    { ...held("review"), plan_id: "different-plan" },
  ]);
  const panel = await openSummary();
  const crew = within(await panel.findByRole("region", { name: "Held by Crew" }));
  expect(crew.getByText("Held by Crew · 3")).toBeVisible();
  expect(crew.getAllByRole("listitem").map((item) => item.textContent)).toEqual([
    "Step 1 · Read docs · Marked complete", "Step 2 · Check dates · Open", "Step 3 · Create CSV · Blocked by prerequisites",
  ]);
  for (const [name, row] of [
    ["Marked complete", "Step 4 · Check columns"], ["Blocked by prerequisites", "Step 5 · Download CSV"],
    ["Ready to start", "Step 6 · Review totals"],
  ] as const) {
    const group = within(panel.getByRole("region", { name }));
    expect(group.getByText(name + " · 1")).toBeVisible();
    expect(group.getByRole("listitem")).toHaveTextContent(row);
  }
  expect(panel.getAllByRole("listitem")).toHaveLength(steps.length);
  expect(panel.queryByText(/Private observation|verified|skipped/i)).toBeNull();
  expect(wireWrites()).toEqual([]);
});

it("distinguishes pending, confirmed zero and revoked ownership without closing the summary", async () => {
  let resolve!: (rows: SessionPlanAssignment[]) => void;
  vi.spyOn(assignments, "readAssignments").mockReturnValue(new Promise((done) => { resolve = done; }));
  const panel = await openSummary();
  expect(panel.getByText("Checking Crew ownership…")).toBeVisible();
  expect(panel.queryByRole("region", { name: "Held by Crew" })).toBeNull();
  resolve([]);
  expect(await panel.findByText("Held by Crew · 0")).toBeVisible();
  act(() => {
    const data = projects.map((project) => project.id === "p-app" ? { ...project, trusted: false } : project);
    useWorkspace.setState({ projects: { data, loading: false, error: null } });
  });
  expect(panel.getByText("Crew ownership unavailable")).toBeVisible();
  expect(panel.getByText("Counts reflect the saved checklist only; Crew may already hold open steps.")).toBeVisible();
  expect(panel.queryByRole("region", { name: "Held by Crew" })).toBeNull();
  for (const label of ["Ready to start", "Blocked by prerequisites", "Marked complete"]) {
    expect(panel.getByText(label + " · 2")).toBeVisible();
  }
  expect(wireWrites()).toEqual([]);
});

it("shows checklist counts alone when assignment lookup fails", async () => {
  vi.spyOn(assignments, "readAssignments").mockRejectedValue(new Error("Offline"));
  const panel = await openSummary();
  expect(await panel.findByText("Crew ownership unavailable")).toBeVisible();
  expect(panel.queryByRole("region", { name: "Held by Crew" })).toBeNull();
  expect(panel.getAllByRole("listitem")).toHaveLength(steps.length);
  expect(wireWrites()).toEqual([]);
});
