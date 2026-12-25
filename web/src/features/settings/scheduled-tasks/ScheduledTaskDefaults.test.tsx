import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it } from "vitest";
import * as fixtures from "../../../../mock/fixtures";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { ScheduledTaskDefaults, ScheduledTasksPage } from "./ScheduledTasks";

beforeEach(() => {
  installMockFetch();
  window.location.hash = "#/tasks";
  useWorkspace.setState({
    projects: { data: fixtures.projects, error: null, loading: false },
    engines: { data: fixtures.engines, error: null, loading: false },
  });
});

it("s-tasks: renders generalized provider wording and mounts task defaults under Defaults on ScheduledTasksPage", async () => {
  const user = userEvent.setup();
  const { unmount } = render(<ScheduledTaskDefaults />);
  expect(screen.queryByRole("button", { name: "New task" })).toBeNull();
  expect(screen.queryByRole("table", { name: "Tasks" })).toBeNull();
  expect(await screen.findByRole("switch", { name: "Skip a run when a limit is near" })).toBeVisible();
  expect(
    screen.getByText(
      "Waits when a provider’s usage window reaches 90%+. Applies to scheduled and follow-up runs.",
    ),
  ).toBeVisible();
  expect(screen.getByRole("switch", { name: "Notify when a run finishes or fails" })).toBeChecked();
  expect(screen.queryByText(/while closed/i)).toBeNull();
  unmount();

  render(<ScheduledTasksPage />);
  await waitFor(() => expect(screen.queryByText("Loading tasks")).toBeNull());
  const toggle = screen.getByRole("button", { name: /^Defaults/ });
  expect(toggle).toHaveAttribute("aria-expanded", "false");
  await user.click(toggle);
  expect(await screen.findByRole("switch", { name: "Skip a run when a limit is near" })).toBeVisible();
  expect(screen.getByRole("switch", { name: "Notify when a run finishes or fails" })).toBeVisible();
});

it("blocks saving a webhook task when dedupe key is set and window is empty", async () => {
  const user = userEvent.setup();
  render(<ScheduledTasksPage />);
  await waitFor(() => expect(screen.queryByText("Loading tasks")).toBeNull());
  await user.click(screen.getByRole("button", { name: "New task" }));
  const dialog = await screen.findByRole("dialog", { name: "New scheduled task" });
  await user.type(within(dialog).getByRole("textbox", { name: "Name" }), "Webhook triage");
  await user.type(within(dialog).getByRole("textbox", { name: "What should the agent do?" }), "Handle hook.");
  await user.click(within(dialog).getByRole("button", { name: "Schedule" }));
  await user.click(within(screen.getByRole("listbox")).getByRole("option", { name: "From a webhook" }));
  await user.type(within(dialog).getByRole("textbox", { name: "Skip repeats of this field" }), "delivery.id");
  const windowInput = within(dialog).getByRole("spinbutton", { name: "Within (seconds)" });
  fireEvent.change(windowInput, { target: { value: "" } });
  expect(within(dialog).getByRole("button", { name: "Save task" })).toBeDisabled();
  expect(within(dialog).getByText(/a window of at least 1 second/)).toBeVisible();
});
