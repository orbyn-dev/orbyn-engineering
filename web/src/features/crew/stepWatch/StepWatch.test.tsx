import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { projects } from "../../../../mock/fixtures";
import type { StepWatch } from "../../../generated/StepWatch";
import { useConnection } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { wire, wireWrites } from "../../../wire.test-support";
import { NeedsYouInbox } from "../needsyou/NeedsYouInbox";
import { NeedsYouShared } from "../needsyou/NeedsYouShared";
import { stepWatchApi } from "./api";
import { StepWatchCard } from "./StepWatchCard";
import { PullStepWatch, StepWatchHistory } from "./StepWatches";

const target = { thread_id: "t-done", project_id: "p-app", repo_id: "p-app", number: 184 };
const path = "/api/threads/t-done/pulls/184/step-watch";
let mock: ReturnType<typeof installMockFetch>;
function fixture() {
  return (mock.handle("GET", "/api/step-watches/needs-you").body as StepWatch[])[0]!;
}
beforeEach(() => {
  mock = installMockFetch();
  mock.reset("crew-step-watch-failed");
  useConnection.setState({ crewPreview: true, remote: false });
  useWorkspace.setState({ projects: { data: projects, loading: false, error: null } });
});
afterEach(() => {
  vi.restoreAllMocks();
  useConnection.setState({ crewPreview: false });
});

it("keeps checks-only opt-in separate from a legacy prompt watch", async () => {
  const user = userEvent.setup();
  const { rerender } = render(<PullStepWatch target={target} legacy offline={false} />);
  expect(screen.getByRole("button", { name: "Watch this step" })).toBeDisabled();
  expect(screen.getByText(/Turn off Watch/)).toBeVisible();
  rerender(<PullStepWatch target={target} legacy={false} offline={false} />);
  await user.click(screen.getByRole("button", { name: "Watch this step" }));
  expect(await screen.findByLabelText("Plan step")).toHaveTextContent("Checks only");
  expect(wireWrites()).toEqual([]);
  await user.click(screen.getByRole("button", { name: "Watch checks" }));
  await waitFor(() => expect(wireWrites()).toEqual([{ method: "POST", path, body: { step: null } }]));
});

it("rebinds explicitly to an open step from the current revision and does not start a run", async () => {
  const user = userEvent.setup();
  mock.reset("crew-step-watch-stale");
  const card = fixture();
  expect(card.step?.revision).toBe(3);
  render(<StepWatchCard watch={card} />);
  expect(screen.queryByText("Review fix with Crew")).toBeNull();
  await user.click(screen.getByRole("button", { name: "Rebind step for PR #184" }));
  await user.click(await screen.findByLabelText("Plan step"));
  await user.click(screen.getByRole("option", { name: "Verify CSV" }));
  expect(screen.getByText("Export invoices · Revision 4")).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Watch this step" }));
  await waitFor(() => expect(wireWrites()).toEqual([{ method: "POST", path, body: { step: { ...card.step, revision: 4 } } }]));
});

it.each([
  ["blocked", "Waiting for Export a sample."],
  ["assigned", "This step already has an active Crew task."],
])("keeps observing a %s step without opening a handoff", async (state, reason) => {
  const user = userEvent.setup();
  mock.reset(`crew-step-watch-${state}`);
  render(<StepWatchCard watch={fixture()} />);
  await user.click(screen.getByRole("button", { name: "Review fix with Crew for PR #184" }));
  expect(await screen.findByRole("alert")).toHaveTextContent(reason);
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(screen.getByRole("button", { name: "Stop watching PR #184" })).toBeEnabled();
  expect(wireWrites().map((write) => write.path)).toEqual([path + "/review"]);
});

it("keeps the preview open without dispatch if handoff status becomes unavailable", async () => {
  const user = userEvent.setup();
  render(<StepWatchCard watch={fixture()} />);
  await user.click(screen.getByRole("button", { name: "Review fix with Crew for PR #184" }));
  const dialog = within(await screen.findByRole("dialog", { name: "Start a crew" }));
  mock.fail("/api/threads/t-done/session-plan/assignments", 1, 503, "unavailable", "Handoffs unavailable.", "GET");
  await user.click(dialog.getByRole("button", { name: "Start crew" }));
  expect(await dialog.findByRole("alert")).toHaveTextContent("Handoffs unavailable.");
  expect(wireWrites().map((write) => write.path)).toEqual([path + "/review", path + "/review"]);
});

it("validates twice, preserves the draft and refuses a changed head before starting a worker", async () => {
  const user = userEvent.setup();
  const card = fixture();
  render(<StepWatchCard watch={card} />);
  await user.click(screen.getByRole("button", { name: "Review fix with Crew for PR #184" }));
  const dialog = within(await screen.findByRole("dialog", { name: "Start a crew" }));
  expect(dialog.getByText("Keep column order.")).toBeVisible();
  expect(dialog.getByText("The exported CSV preserves every invoice total.")).toBeVisible();
  expect(dialog.queryByText(/Private note about the sample data/)).toBeNull();
  expect(dialog.getByLabelText<HTMLTextAreaElement>("Brief").value).toContain(card.head);
  expect(wireWrites()).toEqual([{ method: "POST", path: path + "/review", body: { id: card.id, head: card.head } }]);
  mock.fail(path + "/review", 1, 409, "watch_changed", "Head changed.", "POST");
  await user.click(dialog.getByRole("button", { name: "Start crew" }));
  expect(await dialog.findByRole("alert")).toHaveTextContent("Head changed.");
  expect(wireWrites().map((write) => write.path)).toEqual([path + "/review", path + "/review"]);
});

it.each(["changed", "assigned"])("keeps the draft and refuses dispatch when the watched step is %s", async (state) => {
  const user = userEvent.setup();
  const card = fixture();
  render(<StepWatchCard watch={card} />);
  await user.click(screen.getByRole("button", { name: "Review fix with Crew for PR #184" }));
  const dialog = within(await screen.findByRole("dialog", { name: "Start a crew" }));
  const goal = dialog.getByLabelText("Goal");
  await user.clear(goal);
  await user.type(goal, "Verify totals");
  if (state === "changed") {
    vi.spyOn(stepWatchApi, "plan").mockResolvedValueOnce({ revision: 4, plan: null });
  } else {
    mock.reset("crew-step-watch-assigned");
  }
  const start = dialog.getByRole("button", { name: "Start crew" });
  await user.click(start);
  expect(await dialog.findByRole("alert")).toHaveTextContent(state === "changed" ? "rebind the step" : "active Crew task");
  expect(goal).toHaveValue("Verify totals");
  expect(start).toBeDisabled();
  expect(wireWrites().map((write) => write.path)).toEqual([path + "/review", path + "/review"]);
});

it("closes the preview if a refresh replaces the binding on the same commit", async () => {
  const user = userEvent.setup();
  const card = fixture();
  const { rerender } = render(<StepWatchCard watch={card} />);
  await user.click(screen.getByRole("button", { name: "Review fix with Crew for PR #184" }));
  expect(await screen.findByRole("dialog", { name: "Start a crew" })).toBeVisible();
  rerender(<StepWatchCard watch={{ ...card, step: { ...card.step!, revision: 4 } }} />);
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(wireWrites().map((write) => write.path)).toEqual([path + "/review"]);
});

it("confirms a scoped fix without transferring raw check names into the brief", async () => {
  const user = userEvent.setup();
  const card = fixture();
  render(<StepWatchCard watch={card} />);
  await user.click(screen.getByRole("button", { name: "Review fix with Crew for PR #184" }));
  const dialog = within(await screen.findByRole("dialog", { name: "Start a crew" }));
  await user.click(dialog.getByRole("button", { name: "Start crew" }));
  await waitFor(() => expect(wireWrites().map((write) => write.path)).toEqual([path + "/review", path + "/review", "/api/crew/tasks"]));
  expect(wireWrites()[2]?.body).toMatchObject({ project: "p-app", plan_step: card.step });
  expect(JSON.stringify(wireWrites()[2]?.body)).not.toMatch(/CSV round trip|Private note about the sample data/);
});

it("resolves a secondary repository through its owning project even if another workspace project shares its ID", async () => {
  mock.reset("crew-step-watch-secondary");
  const watch = fixture();
  expect(projects.some((project) => project.id === watch.repo_id)).toBe(false);
  useWorkspace.setState({ projects: {
    data: [...projects, { ...projects[0]!, id: watch.repo_id, name: "Unrelated project" }], loading: false, error: null,
  } });
  render(<StepWatchCard watch={watch} />);
  expect(await screen.findByText(/marketing-site · PR #184/)).toBeVisible();
  expect(screen.queryByText(/Unrelated project/)).toBeNull();
  expect(wire()).toContainEqual({ method: "GET", path: "/api/projects/p-app/repos" });
  expect(screen.queryByText("Review fix with Crew")).toBeNull();
});

it("routes a secondary repository stop by repository and prevents a primary-only Crew assignment", async () => {
  const user = userEvent.setup();
  render(<StepWatchCard watch={{ ...fixture(), repo_id: "other/one" }} />);
  expect(screen.getByText(/primary project/)).toBeVisible();
  expect(screen.queryByText("Review fix with Crew")).toBeNull();
  await user.click(screen.getByRole("button", { name: "Stop watching PR #184" }));
  await waitFor(() => expect(wireWrites()).toEqual([{ method: "DELETE", path: path + "?repo_id=other%2Fone" }]));
});

it("keeps failure evidence in the shared Inbox and resolves it on a service refresh", async () => {
  const user = userEvent.setup();
  const row = fixture();
  const read = vi.spyOn(stepWatchApi, "needs").mockResolvedValueOnce([row]).mockResolvedValue([]);
  vi.spyOn(stepWatchApi, "stop").mockResolvedValue(undefined);
  render(<NeedsYouShared><NeedsYouInbox /></NeedsYouShared>);
  const card = within(await screen.findByRole("article", { name: "Watched checks for PR #184" }));
  expect(card.getByText(/CSV round trip/)).toBeVisible();
  expect(card.getByRole("link", { name: "Open session for PR #184" })).toHaveAttribute("href", "#/threads/t-done");
  await user.click(card.getByRole("button", { name: "Stop watching PR #184" }));
  await waitFor(() => expect(screen.queryByRole("article", { name: "Watched checks for PR #184" })).toBeNull());
  expect(read).toHaveBeenCalledTimes(2);
});

it("shows recovered and superseded history only for the selected project", async () => {
  mock.reset("crew-step-watch-activity");
  const { rerender } = render(<StepWatchHistory project="p-app" />);
  expect(await screen.findByText("Checks passed")).toBeVisible();
  expect(screen.getByText("Watch superseded")).toBeVisible();
  expect(screen.getByText(/Recovered/)).toBeVisible();
  expect(screen.getByRole("article", { name: "Watched checks for PR #184" })).toHaveAttribute("data-status", "passing");
  expect(screen.getByRole("article", { name: "Superseded watched checks for PR #184 (7a3fe42)" })).toHaveAttribute("data-status", "superseded");
  expect(screen.getAllByRole("button", { name: "Stop watching PR #184" })).toHaveLength(1);
  rerender(<StepWatchHistory project="elsewhere" />);
  expect(screen.queryByText("Checks passed")).toBeNull();
});

it.each(["offline", "revoked", "degraded", "paused", "limited"])("shows %s coverage without offering a stale repair", (coverage) => {
  const watch = fixture();
  const checks = [{ ...watch.checks[0]!, url: "javascript:alert(1)" }];
  render(<StepWatchCard watch={{ ...watch, coverage, checks }} />);
  expect(screen.queryByText("Review fix with Crew")).toBeNull();
  expect(screen.queryByText("View check")).toBeNull();
  expect(screen.queryByText("Checks passed")).toBeNull();
  if (coverage === "revoked") expect(screen.queryByText(/CSV round trip/)).toBeNull();
});

it("keeps revoked access in Activity without an Inbox alert or a live watch", async () => {
  mock.reset("crew-step-watch-revoked");
  expect(mock.handle("GET", "/api/step-watches/needs-you").body).toEqual([]);
  expect(mock.handle("GET", "/api/threads/t-done/step-watches").body).toEqual([]);
  render(<StepWatchHistory project="p-app" />);
  expect(await screen.findByText("Access revoked")).toBeVisible();
  expect(screen.getByRole("link", { name: "Open session for PR #184" })).toBeVisible();
  expect(screen.queryByText("Stop watching")).toBeNull();
  expect(screen.queryByText("Review fix with Crew")).toBeNull();
  expect(screen.queryByText("View check")).toBeNull();
});

it("moves focus into StepWatchSetup on open and restores focus to the trigger on cancel", async () => {
  const user = userEvent.setup();
  const { unmount } = render(<PullStepWatch target={target} legacy={false} offline={false} />);
  await user.click(screen.getByRole("button", { name: "Watch this step" }));
  const planSelect = await screen.findByLabelText("Plan step");
  await waitFor(() => expect(planSelect).toHaveFocus());
  await user.click(screen.getByRole("button", { name: "Cancel" }));
  expect(screen.getByRole("button", { name: "Watch this step" })).toHaveFocus();
  unmount();

  mock.reset("crew-step-watch-stale");
  render(<StepWatchCard watch={fixture()} />);
  await user.click(screen.getByRole("button", { name: "Rebind step for PR #184" }));
  const rebindSelect = await screen.findByLabelText("Plan step");
  await waitFor(() => expect(rebindSelect).toHaveFocus());
  await user.click(screen.getByRole("button", { name: "Cancel" }));
  expect(screen.getByRole("button", { name: "Rebind step for PR #184" })).toHaveFocus();
});

it.each(["blocked", "assigned"] as const)("UX-175: promotes Open session and demotes Review fix with Crew when %s, while keeping retry working", async (state) => {
  const user = userEvent.setup();
  mock.reset(`crew-step-watch-${state}`);
  render(<StepWatchCard watch={fixture()} />);
  const reviewBtn = screen.getByRole("button", { name: "Review fix with Crew for PR #184" });
  const initialLink = screen.getByRole("link", { name: "Open session for PR #184" });
  expect(reviewBtn).toHaveClass("btn-primary");
  expect(initialLink).not.toHaveClass("btn-primary");

  await user.click(reviewBtn);
  expect(await screen.findByRole("alert")).toBeVisible();
  const promotedLink = screen.getByRole("link", { name: "Open session for PR #184" });
  expect(promotedLink).toHaveClass("btn-primary");
  expect(reviewBtn).toHaveClass("btn-secondary");
  expect(reviewBtn).toBeEnabled();
  const actions = promotedLink.closest(".sw-actions")!;
  expect(actions.firstElementChild).toBe(promotedLink);

  mock.reset("crew-step-watch-failed");
  await user.click(reviewBtn);
  expect(await screen.findByRole("dialog", { name: "Start a crew" })).toBeVisible();
});

it("UX-272: uses shared Set up watch heading with distinct Watch checks and Watch this step submit labels", async () => {
  const user = userEvent.setup();
  render(<PullStepWatch target={target} legacy={false} offline={false} />);
  await user.click(screen.getByRole("button", { name: "Watch this step" }));
  const group = screen.getByRole("group", { name: "Watch checks for PR #184" });
  expect(within(group).getByText("Set up watch")).toBeVisible();
  expect(within(group).queryByText("Watch this step")).toBeNull();
  expect(within(group).getByRole("button", { name: "Watch checks" })).toBeVisible();

  await user.click(await within(group).findByLabelText("Plan step"));
  await user.click(screen.getByRole("option", { name: "Verify CSV" }));
  expect(within(group).getByText("Set up watch")).toBeVisible();
  expect(within(group).getByRole("button", { name: "Watch this step" })).toBeVisible();
});

it("UX-273: keeps focus on Reload plan across repeated plan errors and save failures, never dropping to document.body", async () => {
  const user = userEvent.setup();
  const planSpy = vi.spyOn(stepWatchApi, "plan")
    .mockRejectedValueOnce(new Error("first"))
    .mockRejectedValueOnce(new Error("second"));
  render(<PullStepWatch target={target} legacy={false} offline={false} />);
  await user.click(screen.getByRole("button", { name: "Watch this step" }));
  const reloadBtn = await screen.findByRole("button", { name: "Reload plan" });
  await waitFor(() => expect(reloadBtn).toHaveFocus());

  await user.click(reloadBtn);
  await waitFor(() => expect(planSpy).toHaveBeenCalledTimes(2));
  await waitFor(() => expect(screen.getByRole("button", { name: "Reload plan" })).toHaveFocus());
  expect(document.activeElement).not.toBe(document.body);

  planSpy.mockRestore();
  await user.click(screen.getByRole("button", { name: "Reload plan" }));
  const planSelect = await screen.findByLabelText("Plan step");
  await waitFor(() => expect(planSelect).toHaveFocus());

  vi.spyOn(stepWatchApi, "start").mockRejectedValueOnce(new Error("save failed"));
  await user.click(screen.getByRole("button", { name: "Watch checks" }));
  const saveReload = await screen.findByRole("button", { name: "Reload plan" });
  await waitFor(() => expect(saveReload).toHaveFocus());
  expect(document.activeElement).not.toBe(document.body);
});
