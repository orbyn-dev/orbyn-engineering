import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { projects, threads } from "../../../../mock/fixtures";
import type { SessionPlanAssignment } from "../../../generated/SessionPlanAssignment";
import type { SessionPlanState } from "../../../generated/SessionPlanState";
import type { SessionPlanStep } from "../../../generated/SessionPlanStep";
import { useConnection } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { wireWrites } from "../../../wire.test-support";
import * as assignments from "../../../api/planAssignments";
import { SessionPlanDialog } from "./SessionPlanDialog";

const path = "/api/threads/t-done/session-plan";
const first = { id: "dates", title: "Check dates", completed: false };
const steps = [
  first,
  { id: "export", title: "Download CSV", completed: false, depends_on: ["dates"] },
  { id: "docs", title: "Read docs", completed: false },
];
let api: ReturnType<typeof installMockFetch>;

beforeEach(() => {
  api = installMockFetch();
  useConnection.setState({ crewPreview: true });
  const thread = threads().find((item) => item.id === "t-done")!;
  useWorkspace.setState({ projects: { data: projects, loading: false, error: null }, threads: { [thread.id]: thread } });
});
afterEach(() => {
  vi.restoreAllMocks();
  useConnection.setState({ crewPreview: false });
});

function seed(checklist: SessionPlanStep[] = steps) {
  const saved = api.handle("POST", path, {
    expected_revision: 0, plan: { id: "", title: "Invoices", markdown: "", constraints: "", steps: checklist },
  });
  expect(saved.status).toBe(200);
  return (saved.body as SessionPlanState).plan!;
}

function show() {
  render(<SessionPlanDialog threadId="t-done" onClose={vi.fn()} />);
  return userEvent.setup();
}

async function expand(user: ReturnType<typeof userEvent.setup>, title = first.title) {
  const summary = await screen.findByLabelText("Step details for " + title);
  const disclosure = summary.closest("details")!;
  expect(disclosure).not.toHaveAttribute("open");
  await user.click(summary);
  expect(disclosure).toHaveAttribute("open");
  return within(disclosure);
}

it("shows direct relationships, checks and private evidence read-only without claiming verification", async () => {
  seed([
    { id: "read", title: "Read CSV", completed: true },
    { ...first, completed: true, depends_on: ["read"], acceptance: "Both boundaries match", evidence: "Local observation 441" },
    { id: "headers", title: "Inspect headers", completed: true, depends_on: ["dates"] },
    { id: "verify", title: "Verify download", completed: false, depends_on: ["dates"] },
    { id: "docs", title: "Read docs", completed: false },
  ]);
  const user = show();
  const panel = await expand(user);
  expect(panel.getByRole("list", { name: "Prerequisites" })).toHaveTextContent("Read CSV · Complete");
  const dependents = within(panel.getByRole("list", { name: "Dependent steps" }));
  expect(dependents.getAllByRole("listitem").map((item) => item.textContent))
    .toEqual(["Inspect headers · Complete", "Verify download · Open"]);
  expect(panel.getByText("Acceptance check")).toBeVisible();
  expect(panel.getByText("Both boundaries match")).toBeVisible();
  expect(panel.getByText("Evidence note")).toBeVisible();
  expect(panel.getByText("Local observation 441")).toBeVisible();
  expect(panel.getByText("Private to this session and its draft files. A note doesn’t prove verification.")).toBeVisible();
  for (const role of ["button", "checkbox", "textbox"]) expect(panel.queryByRole(role)).toBeNull();
  const independent = await expand(user, "Read docs");
  expect(independent.getAllByText("None")).toHaveLength(2);
  expect(independent.queryByText(/Acceptance check|Evidence note/)).toBeNull();
  expect(wireWrites()).toEqual([]);
});

it("closes details on revision and removes the previous links and private note for the same step ID", async () => {
  seed([{ ...first, evidence: "Old observation" }, { id: "child", title: "Download CSV", completed: false, depends_on: ["dates"] }]);
  const user = show();
  const panel = await expand(user);
  expect(panel.getByText("Old observation")).toBeVisible();
  expect(panel.getByText("Download CSV · Open")).toBeVisible();
  const click = (name: string) => user.click(screen.getByRole("button", { name }));
  await click("Revise plan");
  await user.type(screen.getByLabelText("Step 2"), " again");
  await click("Check and evidence for step 1");
  const note = screen.getByLabelText("Evidence note");
  await user.clear(note);
  await user.type(note, "Updated observation");
  await click("Save revision");
  await screen.findByText("Revision 2 saved");
  const revised = await expand(user);
  expect(revised.getByText("Updated observation")).toBeVisible();
  expect(revised.getByText("Download CSV again · Open")).toBeVisible();
  expect(screen.queryByText("Old observation")).toBeNull();
  expect(screen.queryByText("Download CSV · Open")).toBeNull();
});

function active(planId: string): SessionPlanAssignment {
  return {
    task_id: "task-123", plan_id: planId, step_id: "dates", revision: 1, active: true,
    stale: false, task_state: "running", claimed_at: null, started_at: null, accepted_at: null,
  };
}

it.each([1, 2])("skips active Crew work and its blocked dependent on plan revision %i", async (revision) => {
  const plan = seed();
  if (revision === 2) expect(api.handle("POST", path, { expected_revision: 1, plan: { ...plan, title: "Updated" } }).status).toBe(200);
  vi.spyOn(assignments, "readAssignments").mockResolvedValue([{ ...active(plan.id), stale: revision === 2 }]);
  const panel = await expand(show());
  const name = revision === 2 ? "Assigned to Crew · Revision 1 (earlier revision)" : "Assigned to Crew · Revision 1";
  expect(await panel.findByRole("link", { name }))
    .toHaveAttribute("href", "#/crew/activity?task=task-123&project=p-app");
  expect(Boolean(panel.queryByText("This handoff used the earlier step details."))).toBe(revision === 2);
  expect(screen.getByText("Next step · Read docs")).toBeVisible();
  expect(wireWrites()).toEqual([]);
});

it.each([1, 2])("shows acceptance only for the worker’s assigned revision when viewing revision %i", async (revision) => {
  const plan = seed();
  if (revision === 2) expect(api.handle("POST", path, { expected_revision: 1, plan: { ...plan, title: "Updated" } }).status).toBe(200);
  const accepted = "2026-12-13T03:04:05Z";
  vi.spyOn(assignments, "readAssignments").mockResolvedValue([{
    ...active(plan.id), stale: revision === 2, claimed_at: "2026-12-13T03:04:00Z", started_at: "2026-12-13T03:04:02Z", accepted_at: accepted,
  }]);
  const panel = await expand(show());
  const list = within(await screen.findByRole("region", { name: "Crew handoffs" }));
  for (const area of [panel, list]) {
    const receipt = area.getByText(/Worker accepted revision 1/);
    expect(receipt).toBeVisible();
    expect(receipt.querySelector("time")).toHaveAttribute("datetime", accepted);
    expect(area.queryByText(/Worker accepted revision 2/)).toBeNull();
    expect(area.queryByText("Worker acceptance unconfirmed")).toBeNull();
  }
  expect(list.getByText(/Acceptance doesn’t verify or complete the step/)).toBeVisible();
  expect(screen.getByText("0 of 3 complete")).toBeVisible();
  expect(screen.getByText("Next step · Read docs")).toBeVisible();
  expect(wireWrites()).toEqual([]);
});

it.each(["legacy", "invalid"])("keeps %s worker acceptance unconfirmed after engine start", async (kind) => {
  const plan = seed();
  const row = { ...active(plan.id), claimed_at: "2026-12-13T03:04:00Z", started_at: "2026-12-13T03:04:02Z", accepted_at: "invalid" };
  if (kind === "legacy") Reflect.deleteProperty(row, "accepted_at");
  vi.spyOn(assignments, "readAssignments").mockResolvedValue([row]);
  const panel = await expand(show());
  const list = within(await screen.findByRole("region", { name: "Crew handoffs" }));
  expect(list.getByText(/Engine start reported/)).toBeVisible();
  expect(list.getByText("Worker acceptance unconfirmed")).toBeVisible();
  expect(panel.getByText("Worker acceptance unconfirmed")).toBeVisible();
  expect(screen.queryByText(/Worker accepted revision/)).toBeNull();
});

it("ignores ended work and another plan’s active task with the same step ID", async () => {
  const plan = seed();
  vi.spyOn(assignments, "readAssignments").mockResolvedValue([
    { ...active(plan.id), active: false, task_state: "passed" },
    { ...active("earlier"), stale: true, task_id: "task-456" },
  ]);
  const panel = await expand(show());
  expect(await panel.findByText("No active Crew handoff")).toBeVisible();
  expect(screen.getByText("Next step · Check dates")).toBeVisible();
  expect(panel.queryByRole("link")).toBeNull();
});

it("removes Crew links immediately on trust loss without closing or blurring step details", async () => {
  const plan = seed();
  vi.spyOn(assignments, "readAssignments").mockResolvedValue([active(plan.id)]);
  const panel = await expand(show());
  await panel.findByRole("link", { name: "Assigned to Crew · Revision 1" });
  const summary = screen.getByLabelText("Step details for Check dates");
  summary.focus();
  expect(summary).toHaveFocus();

  act(() => {
    const data = projects.map((project) => project.id === "p-app" ? { ...project, trusted: false } : project);
    useWorkspace.setState({ projects: { data, loading: false, error: null } });
  });

  expect(summary).toHaveFocus();
  expect(summary.closest("details")).toHaveAttribute("open");
  expect(panel.queryByRole("link")).toBeNull();
  expect(panel.getByText("Crew ownership unavailable")).toBeVisible();
  expect(screen.queryByRole("region", { name: "Crew handoffs" })).toBeNull();
  expect(screen.getByText("First open step · Check dates")).toBeVisible();
  expect(wireWrites()).toEqual([]);
});

it("avoids a Crew read and recommendation when the project is inaccessible", async () => {
  seed();
  useWorkspace.setState({ projects: { data: [], loading: false, error: null } });
  const read = vi.spyOn(assignments, "readAssignments");
  const panel = await expand(show());
  expect(panel.getByText("Crew ownership unavailable")).toBeVisible();
  expect(screen.getByText("First open step · Check dates")).toBeVisible();
  expect(screen.queryByText(/Next step ·/)).toBeNull();
  expect(read).not.toHaveBeenCalled();
});

it("withdraws stale ownership during refresh and on failure until a successful retry", async () => {
  const plan = seed();
  let resolveRead!: (rows: SessionPlanAssignment[]) => void;
  const pending = new Promise<SessionPlanAssignment[]>((resolve) => { resolveRead = resolve; });
  vi.spyOn(assignments, "readAssignments").mockResolvedValueOnce([active(plan.id)])
    .mockReturnValueOnce(pending).mockRejectedValueOnce(new Error("Offline")).mockResolvedValue([]);
  const user = show();
  const panel = await expand(user);
  await panel.findByText("Assigned to Crew · Revision 1");
  const refresh = () => user.click(screen.getByRole("button", { name: "Refresh handoffs" }));
  await refresh();
  expect(panel.getByText("Checking Crew ownership…")).toBeVisible();
  expect(panel.queryByRole("link")).toBeNull();
  expect(screen.queryByText(/Next step ·/)).toBeNull();
  resolveRead([active(plan.id)]);
  await panel.findByText("Assigned to Crew · Revision 1");
  await refresh();
  expect(await panel.findByText("Crew ownership unavailable")).toBeVisible();
  expect(screen.getByText("First open step · Check dates")).toBeVisible();
  expect(screen.queryByText(/Next step ·/)).toBeNull();
  await user.click(screen.getByRole("button", { name: "Retry handoffs" }));
  expect(await panel.findByText("No active Crew handoff")).toBeVisible();
  expect(screen.getByText("Next step · Check dates")).toBeVisible();
  expect(wireWrites()).toEqual([]);
});
