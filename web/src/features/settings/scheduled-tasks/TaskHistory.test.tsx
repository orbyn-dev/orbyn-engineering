import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import * as fixtures from "../../../../mock/fixtures";
import { api } from "../../../api/client";
import { startDataRefresh } from "../../../lib/dataRefresh";
import { useConnection } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { wireWrites } from "../../../wire.test-support";
import * as settingsApi from "../api";
import { ScheduledTasksPage } from "./ScheduledTasks";

afterEach(() => {
  vi.restoreAllMocks();
  useConnection.setState({ offline: false, serviceDown: false });
});

async function openHistory() {
  useWorkspace.setState({
    projects: { data: fixtures.projects, error: null, loading: false },
    engines: { data: fixtures.engines, error: null, loading: false },
  });
  window.location.hash = "#/settings/tasks?task=task-hook";
  installMockFetch();
  render(<ScheduledTasksPage />);
  return screen.findByRole("table", { name: "Runs" });
}

it("shows the missed cancellation and paused switch when both network and service recover", async () => {
  window.location.hash = "#/tasks";
  installMockFetch();
  const task = fixtures.scheduledTasks()[0]!;
  const list = vi.spyOn(settingsApi, "listScheduledTasks").mockResolvedValueOnce([task])
    .mockResolvedValue([{ ...task, enabled: false, last_status: "cancelled: Task was paused before starting." }]);
  render(<ScheduledTasksPage />);
  const toggle = await screen.findByRole("switch", { name: "Enable Daily review" });
  expect(toggle).toBeChecked();
  act(() => useConnection.setState({ offline: true, serviceDown: true }));
  act(() => useConnection.getState().setOffline(false));
  expect(list).toHaveBeenCalledTimes(1);
  act(() => useConnection.getState().setServiceDown(false));
  await screen.findByText("Cancelled · Task was paused before starting.");
  expect(toggle).not.toBeChecked();
  expect(list).toHaveBeenCalledTimes(2);
  expect(wireWrites().filter(({ path }) => path.startsWith("/api/tasks"))).toEqual([]);
});

it.each([false, true])("preserves the draft when reconnect starts before Edit (%s) and removes the task", async (beforeEdit) => {
  window.location.hash = "#/tasks?task=task-review";
  installMockFetch();
  const user = userEvent.setup();
  let release!: () => void;
  const pending = new Promise<void>((resolve) => { release = resolve; });
  const list = vi.spyOn(settingsApi, "listScheduledTasks").mockResolvedValueOnce(fixtures.scheduledTasks())
    .mockImplementationOnce(async () => { await pending; return []; });
  render(<ScheduledTasksPage />);
  const edit = await screen.findByRole("button", { name: "Edit" });
  const reconnect = () => {
    act(() => useConnection.getState().setOffline(true));
    act(() => useConnection.getState().setOffline(false));
    expect(list).toHaveBeenCalledTimes(2);
  };
  if (beforeEdit) reconnect();
  await user.click(edit);
  const dialog = await screen.findByRole("dialog", { name: "Edit scheduled task" });
  const name = within(dialog).getByLabelText("Name");
  await user.type(name, " draft");
  if (!beforeEdit) reconnect();
  await act(async () => { release(); await pending; });
  expect(dialog).toBeVisible();
  expect(name).toHaveValue("Daily review draft");
  await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
  await screen.findByText("Task unavailable");
  expect(list).toHaveBeenCalledTimes(2);
  expect(wireWrites().filter(({ path }) => path.startsWith("/api/tasks"))).toEqual([]);
});

it("reads the finished run once both network and service recover without running it again", async () => {
  const running = fixtures.taskRuns("task-hook").find((row) => row.outcome === "running")!;
  const completed = { ...running, outcome: "completed", ended_at: new Date(Date.parse(running.started_at) + 60_000).toISOString() };
  const runs = vi.spyOn(api, "taskRuns").mockResolvedValueOnce([running]).mockResolvedValue([completed]);
  const table = await openHistory();
  await within(table).findByText("Running");
  act(() => useConnection.setState({ offline: true, serviceDown: true }));
  act(() => useConnection.getState().setOffline(false));
  expect(runs).toHaveBeenCalledTimes(1);
  act(() => useConnection.getState().setServiceDown(false));
  await within(table).findByText("Completed");
  expect(within(table).queryByText("Running")).toBeNull();
  expect(runs).toHaveBeenCalledTimes(2);
  expect(wireWrites().filter(({ path }) => path.startsWith("/api/tasks"))).toEqual([]);
});

it("refreshes only the visible history after a focus burst and offers Retry when it fails", async () => {
  const stop = startDataRefresh();
  try {
    const runs = vi.spyOn(api, "taskRuns");
    const deliveries = vi.spyOn(api, "taskDeliveries").mockResolvedValueOnce([]).mockRejectedValueOnce(new Error("offline"));
    const user = userEvent.setup();
    await openHistory();
    await user.click(screen.getByRole("tab", { name: "Webhook deliveries" }));
    await screen.findByText("No deliveries yet.");
    act(() => {
      window.dispatchEvent(new Event("focus"));
      window.dispatchEvent(new Event("focus"));
    });
    await user.click(await screen.findByRole("button", { name: "Retry" }));
    await waitFor(() => expect(screen.getByRole("table", { name: "Deliveries" })).toBeVisible());
    expect(deliveries).toHaveBeenCalledTimes(3);
    expect(runs).toHaveBeenCalledTimes(1);
    expect(wireWrites().filter(({ path }) => path.startsWith("/api/tasks"))).toEqual([]);
  } finally {
    stop();
  }
});

it("retires a delayed recovery when another task opens", async () => {
  const user = userEvent.setup();
  const runs = vi.spyOn(api, "taskRuns").mockResolvedValueOnce(fixtures.taskRuns("task-hook"));
  await openHistory();
  let release!: () => void;
  const pending = new Promise<void>((resolve) => { release = resolve; });
  runs.mockImplementationOnce(async () => { await pending; return []; });
  act(() => useConnection.getState().setOffline(true));
  act(() => useConnection.getState().setOffline(false));
  expect(runs).toHaveBeenCalledTimes(2);
  const signal = runs.mock.calls[1]?.[1];
  await user.click(screen.getByRole("button", { name: "Scheduled tasks" }));
  await user.click(await screen.findByRole("button", { name: "Open Daily review" }));
  await screen.findByRole("heading", { name: "Daily review" });
  await screen.findByRole("table", { name: "Runs" });
  expect(signal?.aborted).toBe(true);
  await act(async () => { release(); await pending; });
  expect(screen.getByRole("table", { name: "Runs" })).toBeVisible();
  expect(runs.mock.calls.at(-1)?.[0]).toBe("task-review");
});

it("explains skipped checks, cancellations and check failures without showing raw Git errors", async () => {
  const base = fixtures.taskRuns("task-hook")[0]!;
  const results = [
    ["skipped_prerequisite", "Branch 'main' has not changed since the last run (abc1234)."],
    ["prerequisite_error", "Prerequisite check timed out after 5000ms."],
    ["prerequisite_error", "Could not read branch 'main': fatal: /private/repo"],
    ["cancelled", "Task was paused before starting."],
  ] as const;
  vi.spyOn(api, "taskRuns").mockResolvedValue(results.map(([outcome, error], i) => ({
    ...base, id: String(i), outcome, error, thread_id: null,
  })));
  const table = await openHistory();
  const rows = within(table).getAllByRole("row").slice(1);
  expect(rows.map((row) => within(row).getAllByRole("cell")[2]?.textContent)).toEqual([
    "Skipped · Branch 'main' has not changed since the last run (abc1234).",
    "Check failed · The branch check timed out.",
    "Check failed · Check the branch and checkout access.",
    "Cancelled · Task was paused before starting.",
  ]);
  expect(within(table).getAllByText("No run started")).toHaveLength(4);
  expect(within(table).queryByText("Open thread")).toBeNull();
  expect(wireWrites().filter(({ path }) => path.startsWith("/api/tasks"))).toEqual([]);
});

it("marks cancelled runs before starting as No run started while keeping destination and thread for started cancelled runs", async () => {
  const base = fixtures.taskRuns("task-hook")[0]!;
  vi.spyOn(api, "taskRuns").mockResolvedValue([
    { ...base, id: "cancelled-before-start", outcome: "cancelled", error: "Task was paused before starting.", thread_id: null },
    { ...base, id: "cancelled-after-start", outcome: "cancelled", error: null, thread_id: "task-hook-thread-3" },
  ]);
  const table = await openHistory();
  const [beforeStart, afterStart] = within(table).getAllByRole("row").slice(1);
  expect(within(beforeStart!).getAllByRole("cell")[3]?.textContent).toBe("No run started");
  expect(within(beforeStart!).queryByRole("button", { name: /^Open thread for run / })).toBeNull();
  expect(within(afterStart!).getAllByRole("cell")[3]?.textContent).toBe("Not recorded");
  expect(within(afterStart!).getByRole("button", { name: /^Open thread for run / })).toBeVisible();
});

it("blocks stale switches during recovery and serializes a resume across remount and refresh", async () => {
  window.location.hash = "#/tasks";
  installMockFetch();
  const user = userEvent.setup();
  const task = fixtures.scheduledTasks()[0]!;
  const paused = { ...task, enabled: false };
  let recover!: () => void;
  let save!: () => void;
  let refresh!: () => void;
  const list = vi.spyOn(settingsApi, "listScheduledTasks")
    .mockResolvedValueOnce([task])
    .mockImplementationOnce(() => new Promise((resolve) => { recover = () => resolve([paused]); }))
    .mockResolvedValueOnce([paused])
    .mockImplementationOnce(() => new Promise((resolve) => { refresh = () => resolve([task]); }));
  const write = vi.spyOn(settingsApi, "setScheduledTaskEnabled")
    .mockImplementation(() => new Promise((resolve) => { save = () => resolve(task); }));
  const view = render(<ScheduledTasksPage />);
  const toggle = () => screen.findByRole("switch", { name: "Enable Daily review" });
  const original = await toggle();
  act(() => useConnection.getState().setOffline(true));
  act(() => useConnection.getState().setOffline(false));
  await user.click(original);
  expect(write).not.toHaveBeenCalled();
  await act(async () => recover());
  expect(original).not.toBeChecked();
  await user.click(original);
  await user.click(original);
  view.unmount();
  render(<ScheduledTasksPage />);
  const restored = await toggle();
  expect(restored).toBeDisabled();
  await user.click(restored);
  await act(async () => save());
  expect(list).toHaveBeenCalledTimes(4);
  expect(restored).toBeDisabled();
  await user.click(restored);
  await act(async () => refresh());
  expect(restored).toBeChecked();
  expect(restored).toBeEnabled();
  expect(write.mock.calls).toEqual([["task-review", true]]);
});

it("releases a rejected pause so the person can retry", async () => {
  window.location.hash = "#/tasks";
  installMockFetch();
  const write = vi.spyOn(settingsApi, "setScheduledTaskEnabled").mockRejectedValueOnce(new Error("Rejected"));
  const user = userEvent.setup();
  render(<ScheduledTasksPage />);
  const toggle = await screen.findByRole("switch", { name: "Enable Daily review" });
  await user.click(toggle);
  await waitFor(() => expect(toggle).toBeEnabled());
  expect(toggle).toBeChecked();
  await user.click(toggle);
  await waitFor(() => expect(toggle).not.toBeChecked());
  expect(write).toHaveBeenCalledTimes(2);
});
