import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import * as fixtures from "../../../../mock/fixtures";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { ScheduledTasksPage } from "./ScheduledTasks";

beforeEach(() => {
  useWorkspace.setState({
    projects: { data: fixtures.projects, error: null, loading: false },
    engines: { data: fixtures.engines, error: null, loading: false },
  });
  window.location.hash = "#/tasks";
  installMockFetch();
});
afterEach(() => vi.restoreAllMocks());

it("tasks: draws the Scheduled tasks page with its New task button and a table of Task, When, Last run and On", async () => {
  render(<ScheduledTasksPage />);
  expect(await screen.findByRole("heading", { name: "Scheduled tasks" })).toBeVisible();
  expect(screen.getByRole("button", { name: "New task" })).toBeEnabled();
  const table = await screen.findByRole("table", { name: "Tasks" });
  expect(within(table).getAllByRole("columnheader").map((head) => head.textContent)).toEqual(["Task", "When", "Last run", "On", "Actions"]);
  const rows = within(table).getAllByRole("row").slice(1);
  expect(rows.length).toBeGreaterThan(0);
  for (const row of rows) {
    expect(within(row).getByRole("switch")).toBeInTheDocument();
    expect(within(row).getByRole("button", { name: /^Edit / })).toBeVisible();
    expect(row.querySelector(".task-name small")).not.toBeNull();
  }
  const daily = within(table).getByRole("button", { name: "Open Daily review" });
  expect(daily.closest("[role=row]")).toHaveTextContent("Every 30 min");
  // The Last run column says "—" before a first run, then when a run started, or that it failed and why; the frame's "Today 09:00 · done" is not drawn.
  for (const row of rows) expect(row.querySelector(".task-last")).toHaveTextContent(/^(—|Started|Failed · )/);
});

it("task-new: the New scheduled task form asks for a name, what to do, a project and a schedule, and At a time adds the time and the days", async () => {
  const user = userEvent.setup();
  render(<ScheduledTasksPage />);
  await user.click(await screen.findByRole("button", { name: "New task" }));
  const dialog = within(await screen.findByRole("dialog", { name: "New scheduled task" }));
  expect(dialog.getByRole("textbox", { name: "Name" })).toHaveAttribute("placeholder", "Name this task");
  expect(dialog.getByRole("textbox", { name: "What should the agent do?" })).toBeVisible();
  expect(dialog.getByRole("combobox", { name: "Project" })).toBeVisible();
  const schedule = dialog.getByRole("combobox", { name: "Schedule" });
  expect(within(schedule).getAllByRole("option").map((option) => option.textContent)).toEqual([
    "Every few minutes", "At a time", "From a webhook", "After another thread",
  ]);
  await user.selectOptions(schedule, "At a time");
  expect(dialog.getByLabelText("Time")).toHaveValue("09:00");
  const days = dialog.getByRole("group", { name: "Days, none for every day" });
  expect(within(days).getAllByRole("checkbox").map((box) => box.parentElement?.textContent)).toEqual(["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"]);
  expect(dialog.getByRole("button", { name: "Cancel" })).toBeEnabled();
  expect(dialog.getByRole("button", { name: "Save task" })).toBeDisabled();
});
