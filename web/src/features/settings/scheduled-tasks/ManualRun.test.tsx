import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { api } from "../../../api/client";
import * as settingsApi from "../api";
import { installMockFetch } from "../../../test-support";
import { ScheduledTasksSection } from "./ScheduledTasks";

afterEach(() => { vi.restoreAllMocks(); });

it.each([false, true])("keeps a pending manual request across navigation (acknowledgement lost %s)", async (lost) => {
  window.location.hash = "#/settings/tasks?task=task-review";
  installMockFetch();
  const user = userEvent.setup();
  let release!: () => void;
  const pending = new Promise<void>((resolve) => { release = resolve; });
  const request = vi.spyOn(api, "runTask").mockImplementationOnce(async () => {
    await pending;
    if (lost) throw new Error("Disconnected");
  }).mockResolvedValue(undefined);
  const runs = vi.spyOn(api, "taskRuns").mockResolvedValue([]);
  render(<ScheduledTasksSection />);
  await user.click(await screen.findByRole("button", { name: "Run now" }));
  await user.click(screen.getByRole("button", { name: "Scheduled tasks" }));
  await user.click(await screen.findByRole("button", { name: "Open Incoming hook" }));
  expect(screen.getByRole("button", { name: "Run now" })).toBeEnabled();
  await user.click(screen.getByRole("button", { name: "Scheduled tasks" }));
  await user.click(await screen.findByRole("button", { name: "Open Daily review" }));
  const again = await screen.findByRole("button", { name: "Run now" });
  expect(again).toBeDisabled();
  await user.click(again);
  const reads = runs.mock.calls.length;
  expect(request.mock.calls).toEqual([["task-review"]]);
  await act(async () => { release(); });
  await waitFor(() => expect(runs.mock.calls.length).toBeGreaterThan(reads));
  const retry = await screen.findByRole("button", { name: "Run now" });
  expect(retry).toBeEnabled();
  expect(request).toHaveBeenCalledOnce();
  if (lost) {
    await user.click(retry);
    expect(request.mock.calls).toEqual([["task-review"], ["task-review"]]);
  }
});

it("refreshes the task list if the acknowledgement arrives after leaving the detail", async () => {
  window.location.hash = "#/settings/tasks?task=task-review";
  installMockFetch();
  const user = userEvent.setup();
  const list = vi.spyOn(settingsApi, "listScheduledTasks");
  let release!: () => void;
  vi.spyOn(api, "runTask").mockReturnValue(new Promise<void>((resolve) => { release = resolve; }));
  render(<ScheduledTasksSection />);
  await user.click(await screen.findByRole("button", { name: "Run now" }));
  await user.click(screen.getByRole("button", { name: "Scheduled tasks" }));
  await screen.findByRole("button", { name: "Open Daily review" });
  const reads = list.mock.calls.length;
  await act(async () => { release(); });
  await waitFor(() => expect(list).toHaveBeenCalledTimes(reads + 1));
});
