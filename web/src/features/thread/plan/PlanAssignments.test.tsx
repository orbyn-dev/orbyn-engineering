import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { projects, threads } from "../../../../mock/fixtures";
import type { SessionPlanState } from "../../../generated/SessionPlanState";
import { useConnection } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { wireWrites } from "../../../wire.test-support";
import { SessionPlanDialog } from "../session-plan/SessionPlanDialog";

const path = "/api/threads/t-done/session-plan";
const plan = {
  id: "", title: "Invoice export", markdown: "Plan body", constraints: "",
  steps: [{ id: "a", title: "Verify exports", completed: false }, { id: "b", title: "Check dates", completed: false }],
};
let api: ReturnType<typeof installMockFetch>;
let saved: SessionPlanState;
beforeEach(() => {
  api = installMockFetch();
  useConnection.setState({ crewPreview: true });
  const thread = threads().find((item) => item.id === "t-done")!;
  useWorkspace.setState({ projects: { data: projects, loading: false, error: null }, threads: { [thread.id]: thread } });
  saved = api.handle("POST", path, { expected_revision: 0, plan }).body as SessionPlanState;
});
afterEach(() => { useConnection.setState({ crewPreview: false }); });

function assign(state: string) {
  api.crewBrief.setAnswer({ task_id: "task-123", card: {
    id: "task-123", name: "Review invoices", kind: "implement", owner: "Lead", state,
    updated_at: "2026-11-22T00:00:00Z", could_not_start: false, can_cancel: true, can_rerun: false, can_reassign: true,
  } });
  return api.handle("POST", "/api/crew/tasks", {
    project: "p-app", goal: "Review", brief: "Check the CSV",
    plan_step: { source_thread_id: "t-done", plan_id: saved.plan!.id, revision: 1, step_id: "a" },
  });
}

it.each([
  ["briefed", "No dispatch claim reported"], ["routed", "Dispatch claimed · engine start unconfirmed"],
  ["running", "Engine start reported"], ["passed", "Ended task"],
])("reads a %s task on reopen without marking a step complete", async (state, message) => {
  expect(assign(state).status).toBe(200);
  const close = vi.fn();
  render(<SessionPlanDialog threadId="t-done" onClose={close} />);
  const rows = within(await screen.findByRole("region", { name: "Crew handoffs" }));
  expect(rows.getByText(message, { exact: false })).toBeVisible();
  expect(rows.getByText(/Dispatch and acceptance don’t mark a step verified/)).toBeVisible();
  expect(rows.getByText("Worker acceptance unconfirmed")).toBeVisible();
  expect(screen.getByText("0 of 2 complete")).toBeVisible();
  const user = userEvent.setup();
  await user.click(screen.getByLabelText("Open step for Crew"));
  expect(Boolean(screen.queryByRole("option", { name: "Verify exports" }))).toBe(state === "passed");
  expect(screen.getByRole("option", { name: "Check dates" })).toBeInTheDocument();
  await user.keyboard("{Escape}");
  const link = rows.getByRole("link", { name: "View Crew task task-123" });
  expect(link).toHaveAttribute("href", "#/crew/activity?task=task-123&project=p-app");
  await user.click(link);
  expect(close).toHaveBeenCalledOnce();
  expect(wireWrites()).toEqual([]);
});

it("keeps earlier active assignments through edits and detach without relabelling their step", async () => {
  assign("briefed");
  api.handle("POST", path, { expected_revision: 1, plan: {
    ...saved.plan!, steps: [{ id: "a", title: "Changed title", completed: false }],
  } });
  const user = userEvent.setup();
  render(<SessionPlanDialog threadId="t-done" onClose={vi.fn()} />);
  const rows = await screen.findByRole("region", { name: "Crew handoffs" });
  expect(rows).toHaveTextContent("Earlier handoff · Revision 1");
  expect(rows).toHaveTextContent("Outdated revision; new dispatch is blocked.");
  expect(rows).not.toHaveTextContent("Changed title");
  expect(screen.queryByRole("button", { name: "Hand off to Crew" })).toBeNull();
  await user.click(screen.getByRole("button", { name: "Detach plan" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("1 active Crew task linked");
  await user.click(screen.getByRole("button", { name: "Detach plan" }));
  expect(await screen.findByText("No plan attached")).toBeVisible();
  expect(await screen.findByRole("region", { name: "Crew handoffs" })).toHaveTextContent("Earlier handoff · Revision 1");
  expect(wireWrites()).toEqual([{ method: "POST", path, body: { expected_revision: 2, plan: null } }]);
});

it("blocks repeat dispatch when status is unavailable and retries only the assignment read", async () => {
  assign("running");
  api.fail(path + "/assignments", 1, 503, "unavailable", "Offline", "GET");
  render(<SessionPlanDialog threadId="t-done" onClose={vi.fn()} />);
  await screen.findByText(/Couldn’t check Crew handoffs/);
  expect(screen.queryByRole("button", { name: "Hand off to Crew" })).toBeNull();
  await userEvent.setup().click(screen.getByRole("button", { name: "Retry handoffs" }));
  expect(await screen.findByRole("region", { name: "Crew handoffs" })).toHaveTextContent("Engine start reported");
  expect(wireWrites()).toEqual([]);
});
