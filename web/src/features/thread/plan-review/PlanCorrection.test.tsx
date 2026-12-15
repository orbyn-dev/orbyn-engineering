import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import type { ReactNode } from "react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { projects, threads } from "../../../../mock/fixtures";
import type { SessionPlanState } from "../../../generated/SessionPlanState";
import { useConnection } from "../../../product/state/connection";
import { navigate } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { wire, wireWrites } from "../../../wire.test-support";
import { MessageActions, ThreadScope } from "../messages/MessageActions";
import { PlanCorrectionProvider } from "./PlanCorrectionAction";
import { TimelineThread } from "../timeline/timelineThread";

const source = threads().find((thread) => thread.id === "t-done")!;
const path = "/api/threads/t-done/session-plan";
const action = "Revise plan from message";
const text = "Check the invoice date in local time.\nKeep the sample CSV private.";
const proposal = "Check midnight in the invoice timezone.";
const draft = "Unsent follow-up";
const ready = <T,>(data: T) => ({ data, error: null, loading: false });
const button = (name: string) => screen.getByRole("button", { name });
const current = () => api.handle("GET", path).body as SessionPlanState;
let api: ReturnType<typeof installMockFetch>;

beforeEach(() => {
  api = installMockFetch();
  api.reset("invoice-plan");
  navigate({ name: "thread", id: source.id });
  useConnection.setState({ remote: false, offline: false, serviceDown: false });
  useUi.setState({ drafts: { [source.id]: draft } });
  useWorkspace.setState({
    projects: ready(projects), threadIds: { [source.project_id]: ready([source.id, "other"]) },
    threads: { [source.id]: source, other: { ...source, id: "other" } },
  });
});

afterEach(() => {
  vi.unstubAllGlobals();
  useConnection.setState({ remote: false });
});

function message() {
  return <MessageActions text={text} runId="r-done" role="user" done />;
}

function timeline(row: ReactNode, id: string | null = source.id) {
  return <TimelineThread value={id}><PlanCorrectionProvider>{row}</PlanCorrectionProvider></TimelineThread>;
}

async function choose() {
  render(timeline(message()));
  return propose();
}

async function propose() {
  const user = userEvent.setup();
  await user.click(button(action));
  const step = await screen.findByLabelText("Plan step");
  expect(step).toHaveTextContent("Choose a step");
  expect(button("Review revision")).toBeDisabled();
  await user.click(step);
  await user.click(screen.getByRole("option", { name: "2. Resolve two failed date edits" }));
  const check = screen.getByRole("textbox", { name: "Proposed acceptance check" });
  expect(check).toHaveValue(text);
  fireEvent.change(check, { target: { value: proposal } });
  return user;
}

it("excludes assistant, streaming, blank, foreign, untrusted, remote and non-desktop messages without reading plans", () => {
  const hidden = () => expect(screen.queryByRole("button", { name: action })).toBeNull();
  const view = render(timeline(<MessageActions text={text} runId="r" role="assistant" done />));
  hidden();
  view.rerender(timeline(<MessageActions text={text} runId="r" role="user" done={false} />));
  hidden();
  view.rerender(timeline(<MessageActions text="  " runId="r" role="user" done />));
  hidden();
  view.rerender(timeline(<ThreadScope value="other">{message()}</ThreadScope>));
  hidden();
  view.rerender(timeline(message()));
  expect(button(action)).toBeEnabled();
  act(() => useWorkspace.setState({ threadIds: {} }));
  hidden();
  act(() => useWorkspace.setState({
    threadIds: { [source.project_id]: ready([source.id]) },
    projects: ready(projects.map((project) => ({ ...project, trusted: false }))),
  }));
  hidden();
  act(() => useConnection.setState({ remote: true }));
  act(() => useWorkspace.setState({ projects: ready(projects) }));
  hidden();
  vi.stubGlobal("__ORBYN_PREVIEWS__", false);
  act(() => useConnection.setState({ remote: false }));
  hidden();
  expect(wire().filter((call) => call.path.includes("session-plan"))).toEqual([]);
});

it("lets a person cancel from either review without changing the composer, plan or run", async () => {
  const before = current();
  const user = await choose();
  await user.click(button("Cancel"));
  expect(screen.queryByRole("dialog")).toBeNull();
  await user.click(button(action));
  await user.click(await screen.findByLabelText("Plan step"));
  await user.click(screen.getByRole("option", { name: "2. Resolve two failed date edits" }));
  await user.click(button("Review revision"));
  expect(await screen.findByRole("dialog", { name: "Revise plan" })).toBeVisible();
  await user.click(button("Cancel"));
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(useUi.getState().drafts[source.id]).toBe(draft);
  expect(current()).toEqual(before);
  expect(wireWrites()).toEqual([]);
});

it("reviews only the selected step and writes its edited check once after explicit save", async () => {
  const before = current();
  const user = await choose();
  await user.click(button("Review revision"));
  const editor = within(await screen.findByRole("dialog", { name: "Revise plan" }));
  const impact = editor.getByRole("region", { name: "Affected steps" });
  expect(impact).toHaveTextContent("Affected steps · 1");
  expect(impact).toHaveTextContent("Step 2 · Resolve two failed date edits");
  expect(impact).toHaveTextContent(proposal);
  expect(wireWrites()).toEqual([]);
  await user.click(editor.getByRole("button", { name: "Save revision" }));
  await screen.findByText("Revision 3 saved");
  expect(wireWrites()).toMatchObject([{ method: "POST", path, body: { expected_revision: 2 } }]);
  expect(JSON.stringify(wireWrites())).not.toContain("Keep the sample CSV private.");
  expect(current().plan).toEqual({ ...before.plan, steps: before.plan!.steps.map((step) =>
    step.id === "dates" ? { ...step, acceptance: proposal } : step) });
  expect(useUi.getState().drafts[source.id]).toBe(draft);
});

it("keeps a conflicting correction in the draft without silently retrying over a newer check", async () => {
  const user = await choose();
  await user.click(button("Review revision"));
  await screen.findByRole("dialog", { name: "Revise plan" });
  const plan = current().plan!;
  const changed = { ...plan, steps: plan.steps.map((step) =>
    step.id === "dates" ? { ...step, acceptance: "Check UTC only" } : step) };
  expect(api.handle("POST", path, { expected_revision: 2, plan: changed }).status).toBe(200);
  await user.click(button("Save revision"));
  const conflict = within(await screen.findByRole("dialog", { name: "Plan changed" }));
  await user.click(await conflict.findByRole("button", { name: "Compare revisions" }));
  expect(conflict.getByText(proposal)).toBeVisible();
  expect(conflict.getByText("Check UTC only")).toBeVisible();
  await user.click(conflict.getByRole("button", { name: "Cancel" }));
  expect(screen.getByRole("region", { name: "Affected steps" })).toHaveTextContent(proposal);
  expect(current().plan).toEqual(changed);
  expect(wireWrites()).toHaveLength(1);
  expect(useUi.getState().drafts[source.id]).toBe(draft);
});

it.each([false, true])("offers no save or attach shortcut for an unavailable checklist (empty plan %s)", async (empty) => {
  const user = userEvent.setup();
  const plan = empty ? { ...current().plan!, steps: [] } : null;
  expect(api.handle("POST", path, { expected_revision: 2, plan }).status).toBe(200);
  render(timeline(message()));
  await user.click(button(action));
  expect(await screen.findByText(empty ? "This plan has no steps to revise." : "No plan attached")).toBeVisible();
  expect(screen.queryByRole("button", { name: /Review revision|Save revision|Attach plan/ })).toBeNull();
  expect(wireWrites()).toEqual([]);
});

it("rejects blank, unchanged or oversized checks without truncation or writing", async () => {
  const prior = current().plan!;
  const steps = prior.steps.map((step) => step.id === "dates" ? { ...step, acceptance: "Current check" } : step);
  expect(api.handle("POST", path, { expected_revision: 2, plan: { ...prior, steps } }).status).toBe(200);
  await choose();
  const check = screen.getByRole("textbox", { name: "Proposed acceptance check" });
  for (const value of ["   ", " Current check ", "界".repeat(683)]) {
    fireEvent.change(check, { target: { value } });
    expect(check).toHaveValue(value);
    expect(button("Review revision")).toBeDisabled();
  }
  expect(wireWrites()).toEqual([]);
});

it("withdraws an open review on trust loss and never retargets a reused message after navigation", async () => {
  const user = await choose();
  await user.click(button("Review revision"));
  await screen.findByRole("dialog", { name: "Revise plan" });
  act(() => useWorkspace.setState({ projects: ready(projects.map((project) => ({ ...project, trusted: false }))) }));
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(screen.queryByRole("button", { name: action })).toBeNull();
  act(() => useWorkspace.setState({ projects: ready(projects) }));
  expect(button(action)).toBeEnabled();
  act(() => navigate({ name: "thread", id: "other" }));
  await waitFor(() => expect(screen.queryByRole("button", { name: action })).toBeNull());
  expect(wireWrites()).toEqual([]);
});

it.each([null, "other"])("requires a matching timeline on first mount (timeline %s)", (threadId) => {
  render(timeline(message(), threadId));
  expect(button("Copy message")).toBeEnabled();
  expect(screen.queryByRole("button", { name: action })).toBeNull();
  expect(wire().filter((request) => request.path.includes("session-plan"))).toEqual([]);
});

it("keeps the proposed check and editor draft when a transcript row is evicted", async () => {
  const view = render(timeline(message()));
  const user = await propose();
  view.rerender(timeline(null));
  expect(screen.queryByRole("button", { name: "Copy message" })).toBeNull();
  expect(screen.getByLabelText("Plan step")).toHaveTextContent("2. Resolve two failed date edits");
  expect(screen.getByRole("textbox", { name: "Proposed acceptance check" })).toHaveValue(proposal);
  await user.click(button("Review revision"));
  await screen.findByRole("dialog", { name: "Revise plan" });
  view.rerender(timeline(message()));
  const title = screen.getByLabelText("Title");
  fireEvent.change(title, { target: { value: "Unsaved revision after eviction" } });
  view.rerender(timeline(null));
  expect(screen.getByLabelText("Title")).toHaveValue("Unsaved revision after eviction");
  expect(screen.getByRole("region", { name: "Affected steps" })).toHaveTextContent(proposal);
  expect(wireWrites()).toEqual([]);
  await user.click(button("Save revision"));
  await screen.findByText("Revision 3 saved");
  expect(current().plan?.title).toBe("Unsaved revision after eviction");
  expect(current().plan?.steps[1]?.acceptance).toBe(proposal);
  expect(wireWrites()).toMatchObject([{ method: "POST", path, body: { expected_revision: 2 } }]);
  expect(useUi.getState().drafts[source.id]).toBe(draft);
});

it.each(["route", "timeline", "project"])("removes a private correction when the %s changes, even after row eviction", async (change) => {
  const view = render(timeline(message()));
  const user = await propose();
  await user.click(button("Review revision"));
  await screen.findByRole("dialog", { name: "Revise plan" });
  view.rerender(timeline(null));
  expect(screen.getByRole("region", { name: "Affected steps" })).toHaveTextContent(proposal);
  if (change === "route") {
    act(() => navigate({ name: "thread", id: "other" }));
  } else if (change === "timeline") {
    view.rerender(timeline(null, "other"));
  } else {
    const moved = { ...source, project_id: "new-project" };
    const original = projects.find((project) => project.id === source.project_id)!;
    act(() => useWorkspace.setState({
      projects: ready([...projects, { ...original, id: moved.project_id, path: "/new-project" }]),
      threadIds: { [moved.project_id]: ready([moved.id]) }, threads: { [moved.id]: moved },
    }));
  }
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(document.body).not.toHaveTextContent(proposal);
  expect(screen.queryByRole("button", { name: "Save revision" })).toBeNull();
  expect(current().revision).toBe(2);
  expect(wireWrites()).toEqual([]);
});

it("hides actions for a nested foreign timeline or a row without a correction provider", () => {
  const view = render(timeline(<TimelineThread value="other">{message()}</TimelineThread>));
  expect(button("Copy message")).toBeEnabled();
  expect(screen.queryByRole("button", { name: action })).toBeNull();
  view.rerender(<TimelineThread value={source.id}>{message()}</TimelineThread>);
  expect(button("Copy message")).toBeEnabled();
  expect(screen.queryByRole("button", { name: action })).toBeNull();
  expect(wire().filter((request) => request.path.includes("session-plan"))).toEqual([]);
});
