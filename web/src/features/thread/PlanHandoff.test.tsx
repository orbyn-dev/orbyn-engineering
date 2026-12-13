import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { projects, threads } from "../../../mock/fixtures";
import type { SessionPlanState } from "../../generated/SessionPlanState";
import { useConnection } from "../../product/state/connection";
import { useUi } from "../../product/state/ui";
import { useWorkspace } from "../../product/state/workspace";
import { installMockFetch } from "../../test-support";
import { wireWrites } from "../../wire.test-support";
import { SessionPlanDialog } from "./SessionPlanDialog";

const path = "/api/threads/t-done/session-plan";
const plan = {
  id: "", title: "Private plan", markdown: "Do not share this body", constraints: "Stay read only",
  steps: [
    { id: "one", title: "Completed step", completed: true },
    { id: "two", title: "Check API", completed: false },
    { id: "three", title: "Read CSV", completed: false },
  ],
};
let api: ReturnType<typeof installMockFetch>;
let saved: SessionPlanState;
beforeEach(() => {
  api = installMockFetch();
  useUi.setState({ toasts: [] });
  useConnection.setState({ crewPreview: true });
  const thread = threads().find((item) => item.id === "t-done")!;
  useWorkspace.setState({
    projects: { data: projects, loading: false, error: null },
    threads: { [thread.id]: thread },
  });
  saved = api.handle("POST", path, { expected_revision: 0, plan }).body as SessionPlanState;
});
afterEach(() => { useConnection.setState({ crewPreview: false }); });

async function preview() {
  const user = userEvent.setup();
  const close = vi.fn();
  render(<SessionPlanDialog threadId="t-done" onClose={close} />);
  const choice = await screen.findByLabelText("Open step for Crew");
  expect(within(choice).queryByText("Completed step")).toBeNull();
  await user.selectOptions(choice, "three");
  await user.click(screen.getByRole("button", { name: "Hand off to Crew" }));
  const dialog = within(screen.getByRole("dialog", { name: "Start a crew" }));
  return { user, dialog, close, start: dialog.getByRole("button", { name: "Start crew" }) };
}

it("eng2-crew-handoff: previews just one open step and sends only the reference with the confirmed brief", async () => {
  const { user, dialog, start, close } = await preview();
  expect(dialog.getByText("Read CSV")).toBeVisible();
  expect(dialog.getByText("Stay read only")).toBeVisible();
  expect(dialog.queryByText("Check API")).toBeNull();
  expect(dialog.queryByText(plan.markdown)).toBeNull();
  expect(wireWrites()).toEqual([]);
  await user.click(start);
  const link = await screen.findByRole("link", { name: "Open on the board" });
  expect(link.closest('[role="status"]')).toHaveTextContent("Task assigned to Crew. Read CSV");
  expect(link).toHaveAttribute("href", "#/crew/activity?task=task-mock-1&project=p-app");
  expect(useUi.getState().toasts).toEqual([]);
  await user.click(link);
  expect(close).toHaveBeenCalledTimes(1);
  expect(wireWrites()).toEqual([{ method: "POST", path: "/api/crew/tasks", body: {
    project: "p-app", goal: "Complete the selected session plan step",
    brief: "Work on the selected step within the plan constraints. Report what you verified.",
    plan_step: { source_thread_id: "t-done", plan_id: saved.plan!.id, revision: 1, step_id: "three" },
  } }]);
});

it("keeps a stale brief available for comparison and never retries a changed revision", async () => {
  const { user, dialog, start } = await preview();
  const field = dialog.getByLabelText("Brief");
  await user.clear(field);
  await user.type(field, "Check quoting.");
  api.handle("POST", path, { expected_revision: 1, plan: { ...saved.plan, constraints: "New constraints" } });
  api.fail("/api/crew/tasks", 1, 409, "session_plan_conflict", "Changed", "POST");
  await user.click(start);
  await user.click(await dialog.findByRole("button", { name: "Compare revisions" }));
  expect(dialog.getByText("Revision 2")).toBeVisible();
  expect(field).toHaveValue("Check quoting.");
  expect(start).toBeDisabled();
  await user.click(dialog.getByRole("button", { name: "Use latest revision" }));
  expect(screen.getByText("Current revision 2")).toBeVisible();
  expect(wireWrites()).toHaveLength(1);
});

it("offers no handoff while Crew Preview is off", async () => {
  useConnection.setState({ crewPreview: false });
  render(<SessionPlanDialog threadId="t-done" onClose={vi.fn()} />);
  expect(await screen.findByText(plan.title)).toBeVisible();
  expect(screen.queryByText("Hand off to Crew")).toBeNull();
  expect(wireWrites()).toEqual([]);
});

it.each([
  { state: "running", failed: false, message: "Crew started." },
  { state: "needs_person", failed: true, message: "Crew task could not start." },
])("reports a $state task inline without claiming completion", async ({ state, failed, message }) => {
  const { user, start } = await preview();
  api.crewBrief.setAnswer({ task_id: "task-card", card: {
    id: "task-card", name: "Read CSV", kind: "implement", owner: "Lead", state,
    updated_at: "2026-11-22T00:00:00Z", could_not_start: failed, can_cancel: !failed, can_rerun: false, can_reassign: true,
  } });
  await user.click(start);
  const link = await screen.findByRole("link", { name: "Open on the board" });
  expect(link.closest('[role="status"]')).toHaveTextContent(message);
  expect(link).toHaveAttribute("href", "#/crew/activity?task=task-card&project=p-app");
  expect(useUi.getState().toasts).toEqual([]);
});

it("defaults to a ready step and explains why a blocked selection cannot be handed off", async () => {
  const steps = saved.plan!.steps.map((step) => step.id === "two" ? { ...step, depends_on: ["three"] } : step);
  api.handle("POST", path, { expected_revision: saved.revision, plan: { ...saved.plan!, steps } });
  render(<SessionPlanDialog threadId="t-done" onClose={vi.fn()} />);
  const choice = await screen.findByLabelText("Open step for Crew");
  expect(within(choice).getByText("Check API")).toBeInTheDocument();
  expect(choice).toHaveValue("three");
  expect(screen.getByText("Next step · Read CSV")).toBeVisible();
  expect(screen.getByText("Waiting for Read CSV")).toBeVisible();
  await userEvent.setup().selectOptions(choice, "two");
  expect(choice).toHaveValue("two");
  expect(screen.getByRole("button", { name: "Hand off to Crew" })).toBeDisabled();
  expect(screen.getByText(/Waiting for Read CSV\. Complete the prerequisites/)).toBeVisible();
  expect(wireWrites()).toEqual([]);
});

it("keeps a selected step when a newer revision blocks it instead of targeting a different ready step", async () => {
  const { user, dialog, start } = await preview();
  const steps = saved.plan!.steps.map((step) => step.id === "three" ? { ...step, depends_on: ["two"] } : step);
  api.handle("POST", path, { expected_revision: 1, plan: { ...saved.plan!, steps } });
  api.fail("/api/crew/tasks", 1, 409, "session_plan_conflict", "Changed", "POST");
  await user.click(start);
  await user.click(await dialog.findByRole("button", { name: "Use latest revision" }));
  expect(await screen.findByLabelText("Open step for Crew")).toHaveValue("three");
  expect(screen.getByRole("button", { name: "Hand off to Crew" })).toBeDisabled();
  expect(wireWrites()).toHaveLength(1);
});

it("previews the assigned check and excludes private evidence from the Crew dialog and request", async () => {
  const steps = saved.plan!.steps.map((step) => step.id === "three"
    ? { ...step, acceptance: "CSV opens", evidence: "Private workstation" } : step);
  api.handle("POST", path, { expected_revision: 1, plan: { ...saved.plan!, steps } });
  const { user, dialog, start } = await preview();
  expect(dialog.getByText("CSV opens")).toBeVisible();
  expect(dialog.queryByText(/Private workstation/)).toBeNull();
  await user.click(start);
  await screen.findByRole("link", { name: "Open on the board" });
  expect(JSON.stringify(wireWrites())).not.toContain("Private workstation");
  expect(wireWrites()[0]?.body).toMatchObject({ plan_step: { revision: 2, step_id: "three" } });
});
