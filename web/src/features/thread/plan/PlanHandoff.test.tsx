import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { projects, threads } from "../../../../mock/fixtures";
import type { SessionPlanState } from "../../../generated/SessionPlanState";
import { dataChanged } from "../../../api/shell";
import { startDataRefresh } from "../../../lib/dataRefresh";
import { useConnection } from "../../../product/state/connection";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { wire, wireWrites } from "../../../wire.test-support";
import { SessionPlanDialog } from "../session-plan/SessionPlanDialog";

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
  await user.click(choice);
  expect(screen.queryByRole("option", { name: "Completed step" })).toBeNull();
  await user.click(screen.getByRole("option", { name: "Read CSV" }));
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
  const user = userEvent.setup();
  const choice = await screen.findByLabelText("Open step for Crew");
  expect(choice).toHaveTextContent("Read CSV");
  expect(screen.getByText("Next step · Read CSV")).toBeVisible();
  expect(screen.getByText("Waiting for Read CSV")).toBeVisible();
  await user.click(choice);
  expect(screen.getByRole("option", { name: "Check API" })).toBeInTheDocument();
  await user.click(screen.getByRole("option", { name: "Check API" }));
  expect(choice).toHaveTextContent("Check API");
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
  expect(await screen.findByLabelText("Open step for Crew")).toHaveTextContent("Read CSV");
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

it("keeps the Crew draft through a live plan refresh and applies the new summary on cancel", async () => {
  const stop = startDataRefresh();
  try {
    const { user, dialog } = await preview();
    const goal = dialog.getByLabelText("Goal");
    await user.clear(goal);
    await user.type(goal, "Keep my draft");
    const next = { ...saved.plan!, title: "Revised checklist" };
    expect(api.handle("POST", path, { expected_revision: 1, plan: next }).status).toBe(200);
    const reads = () => wire().filter((call) => call.method === "GET" && call.path === path).length;
    const before = reads();
    act(() => dataChanged("session_plan:t-done"));
    await waitFor(() => expect(reads()).toBeGreaterThan(before));

    const active = within(screen.getByRole("dialog", { name: "Start a crew" }));
    expect(active.getByLabelText("Goal")).toHaveValue("Keep my draft");
    expect(active.getByText(/Revision 1$/)).toBeVisible();
    await user.click(active.getByRole("button", { name: "Cancel" }));
    expect(await screen.findByText("Revised checklist")).toBeVisible();
    expect(wireWrites()).toEqual([]);
  } finally {
    stop();
  }
});

it("reviews successive revisions with the original Crew draft and dispatches only on explicit confirmation", async () => {
  const { user, dialog } = await preview();
  const goal = "  Verify date columns  ";
  const brief = "Read the sample CSV.\n  Report both dates and preserve quoting.  ";
  for (const [label, text] of [["Goal", goal], ["Brief", brief]] as const) {
    const field = dialog.getByLabelText(label);
    await user.clear(field);
    await user.click(field);
    await user.paste(text);
  }
  const start = () => screen.getByRole("button", { name: "Start crew" });
  const sent = (revision: number) => ({
    method: "POST", path: "/api/crew/tasks",
    body: {
      project: "p-app", goal: goal.trim(), brief: brief.trim(),
      plan_step: { source_thread_id: "t-done", plan_id: saved.plan!.id, revision, step_id: "three" },
    },
  });
  for (const revision of [2, 3]) {
    const title = `Review CSV revision ${revision}`;
    const acceptance = `Both dates appear in sample ${revision}`;
    const constraints = `Read only sample ${revision}`;
    const evidence = `Private workstation note ${revision}`;
    const steps = saved.plan!.steps.map((step) => step.id === "three" ? { ...step, title, acceptance, evidence } : step);
    if (revision === 2) steps.reverse();
    const updated = api.handle("POST", path, {
      expected_revision: revision - 1, plan: { ...saved.plan!, constraints, steps },
    });
    expect(updated.status).toBe(200);
    await user.click(start());
    const popup = screen.getByRole("dialog", { name: "Start a crew" });
    const conflict = within(popup);
    await conflict.findByRole("button", { name: "Review with my draft" });
    expect(start()).toBeDisabled();
    await user.click(conflict.getByRole("button", { name: "Compare revisions" }));
    expect(popup).toHaveTextContent(acceptance);
    expect(popup).not.toHaveTextContent(/Private workstation note|Do not share this body|Check API/);
    await user.click(conflict.getByRole("button", { name: "Review with my draft" }));
    const latest = screen.getByRole("dialog", { name: "Start a crew" });
    expect(latest).toHaveTextContent(`Revision ${revision}`);
    expect(latest).toHaveTextContent(title);
    expect(latest).toHaveTextContent(acceptance);
    expect(latest).toHaveTextContent(constraints);
    expect(latest).not.toHaveTextContent(/Private workstation note|Do not share this body|Check API/);
    expect(within(latest).getByLabelText("Goal")).toHaveValue(goal);
    expect(within(latest).getByLabelText("Brief")).toHaveValue(brief);
    expect(start()).toBeEnabled();
    expect(wireWrites()).toEqual(Array.from({ length: revision - 1 }, (_, i) => sent(i + 1)));
    expect(api.handle("GET", path + "/assignments").body).toEqual([]);
  }
  await user.click(start());
  await screen.findByRole("link", { name: "Open on the board" });
  expect(wireWrites()).toEqual([sent(1), sent(2), sent(3)]);
  expect(api.handle("GET", path + "/assignments").body).toMatchObject([
    { plan_id: saved.plan!.id, revision: 3, step_id: "three", active: true },
  ]);
});

it.each(["replaced", "removed", "completed", "blocked"])(
  "cannot reuse a stale Crew draft when its selected step is %s",
  async (scenario) => {
    const { user, dialog, start } = await preview();
    const draft = "Preserve my original selection.";
    const brief = dialog.getByLabelText("Brief");
    await user.clear(brief);
    await user.type(brief, draft);
    if (scenario === "replaced") {
      expect(api.handle("POST", path, { expected_revision: 1, plan: null }).status).toBe(200);
      // A new attachment may reuse the same step ID, but it has a different plan identity.
      expect(api.handle("POST", path, { expected_revision: 2, plan }).status).toBe(200);
    } else {
      const steps = saved.plan!.steps.filter((step) => scenario !== "removed" || step.id !== "three")
        .map((step) => step.id !== "three" ? step : scenario === "completed"
          ? { ...step, completed: true } : { ...step, depends_on: ["two"] });
      expect(api.handle("POST", path, { expected_revision: 1, plan: { ...saved.plan!, steps } }).status).toBe(200);
    }
    await user.click(start);
    await dialog.findByRole("button", { name: "Use latest revision" });
    const reuse = dialog.queryByRole("button", { name: "Review with my draft" });
    if (reuse) expect(reuse).toBeDisabled();
    expect(brief).toHaveValue(draft);
    expect(start).toBeDisabled();
    expect(wireWrites()).toHaveLength(1);
    expect(api.handle("GET", path + "/assignments").body).toEqual([]);
  },
);

it("keeps reissue unavailable while handoffs are unknown and rechecks ownership before offering it", async () => {
  const { user, dialog, start } = await preview();
  const revised = { ...saved.plan!, constraints: "Read only the latest export" };
  expect(api.handle("POST", path, { expected_revision: 1, plan: revised }).status).toBe(200);
  api.fail(path + "/assignments", 1, 503, "unavailable", "Offline", "GET");
  await user.click(start);
  const retry = await dialog.findByRole("button", { name: "Retry handoffs" });
  expect(dialog.queryByRole("button", { name: "Review with my draft" })).toBeNull();
  expect(start).toBeDisabled();
  // A separate window assigns the same step while the first is offline.
  expect(api.handle("POST", "/api/crew/tasks", {
    project: "p-app", goal: "Check the sample", brief: "Inspect the CSV.",
    plan_step: { source_thread_id: "t-done", plan_id: revised.id, revision: 2, step_id: "three" },
  }).status).toBe(200);
  await user.click(retry);
  expect(await dialog.findByText("This step already has an active Crew task.")).toBeVisible();
  expect(dialog.queryByRole("button", { name: "Retry handoffs" })).toBeNull();
  expect(dialog.queryByRole("button", { name: "Review with my draft" })).toBeNull();
  expect(start).toBeDisabled();
  expect(wireWrites()).toHaveLength(1);
  expect(api.handle("GET", path + "/assignments").body).toMatchObject([
    { revision: 2, step_id: "three", active: true },
  ]);
});

it("reports a real same-revision busy step and keeps retry blocked while another handoff is active", async () => {
  const { user, dialog, start } = await preview();
  const request = {
    project: "p-app", goal: "Another window", brief: "Inspect the CSV.",
    plan_step: { source_thread_id: "t-done", plan_id: saved.plan!.id, revision: 1, step_id: "three" },
  };
  expect(api.handle("POST", "/api/crew/tasks", request).status).toBe(200);
  expect(api.handle("POST", "/api/crew/tasks", request)).toMatchObject({ status: 409, body: { code: "task_busy" } });
  await user.click(start);
  expect(await dialog.findByRole("alert")).toHaveTextContent("This step was busy.");
  expect(dialog.queryByText(/The plan changed/)).toBeNull();
  await user.click(await dialog.findByRole("button", { name: "Refresh handoffs" }));
  expect(await dialog.findByText("This step already has an active Crew task.")).toBeVisible();
  expect(dialog.queryByRole("button", { name: "Review with my draft" })).toBeNull();
  expect(start).toBeDisabled();
  expect(wireWrites()).toHaveLength(1);
});

it("rechecks an expired busy refusal before allowing explicit review and confirmation", async () => {
  const { user, dialog, start } = await preview();
  api.fail("/api/crew/tasks", 1, 409, "task_busy", "Already assigned", "POST");
  api.fail(path + "/assignments", 1, 503, "unavailable", "Offline", "GET");
  await user.click(start);
  const retry = await dialog.findByRole("button", { name: "Retry handoffs" });
  expect(start).toBeDisabled();
  expect(dialog.queryByRole("button", { name: "Review with my draft" })).toBeNull();
  await user.click(retry);
  const review = await dialog.findByRole("button", { name: "Review with my draft" });
  expect(start).toBeDisabled();
  await user.click(review);
  expect(start).toBeEnabled();
  expect(wireWrites()).toHaveLength(1);
  await user.click(start);
  expect(await screen.findByRole("link", { name: "Open on the board" })).toBeVisible();
  expect(wireWrites()).toHaveLength(2);
});

it("retains an unrelated conflict message without suggesting a changed plan or busy step", async () => {
  const { user, dialog, start } = await preview();
  const brief = dialog.getByLabelText("Brief");
  await user.clear(brief);
  await user.type(brief, "Keep the draft");
  api.fail("/api/crew/tasks", 1, 409, "conflict", "The project is unavailable.", "POST");
  await user.click(start);
  expect(await dialog.findByRole("alert")).toHaveTextContent("The project is unavailable.");
  expect(dialog.queryByText(/The plan changed|This step was busy|No Crew task was created/)).toBeNull();
  await user.type(brief, " editable");
  expect(brief).toHaveValue("Keep the draft editable");
  expect(start).toBeEnabled();
  expect(dialog.queryByRole("button", { name: "Review with my draft" })).toBeNull();
  expect(wireWrites()).toHaveLength(1);
});
