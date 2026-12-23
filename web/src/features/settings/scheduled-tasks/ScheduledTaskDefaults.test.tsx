import { render, screen, waitFor } from "@testing-library/react";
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
