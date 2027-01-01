import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import * as fixtures from "../../../../../mock/fixtures";
import { ApiFailure } from "../../../../api/client";
import { useConnection } from "../../../../product/state/connection";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import * as settingsApi from "../../api";
import { ScheduledTasksPage } from "../ScheduledTasks";

afterEach(() => {
  vi.restoreAllMocks();
  useConnection.setState({ offline: false, serviceDown: false });
  window.location.hash = "";
});

function ready() {
  useWorkspace.setState({
    projects: { data: fixtures.projects, error: null, loading: false },
    engines: { data: fixtures.engines, error: null, loading: false },
  });
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

it("pins .task-dialog-error full-width in .dialog-foot with wrapping and delete alignment (UX-752 / UX-584)", () => {
  const css = readFileSync(join(process.cwd(), "src/features/settings/ScheduledTasks.css"), "utf8");
  expect(css).toMatch(/\.dialog\.task-dialog\s*\{[^}]*calc\(\(100vw - 32px\)\s*\/\s*var\(--ui-scale,\s*1\)\)/s);
  expect(css).toMatch(/\.dialog\.task-dialog\s+\.dialog-foot\s*\{[^}]*box-sizing:\s*border-box;[^}]*min-width:\s*0;[^}]*max-width:\s*100%;[^}]*flex-wrap:\s*wrap;/s);
  expect(css).toMatch(/\.task-dialog-error\s*\{[^}]*flex:\s*1 0 100%;[^}]*margin:\s*0;[^}]*overflow-wrap:\s*anywhere;[^}]*max-height:\s*calc\(25dvh\s*\/\s*var\(--ui-scale,\s*1\)\);[^}]*overflow-y:\s*auto;/s);
  expect(css).toMatch(/\.task-delete\s*\{[^}]*margin-right:\s*auto;/s);
});

it("renders a single save error in .dialog-foot, keeps the webhook draft intact, and preserves focus on Save changes", async () => {
  ready();
  window.location.hash = "#/settings/tasks?task=task-hook&edit=1";
  installMockFetch();
  const taskHook = fixtures.scheduledTasks().find((entry) => entry.id === "task-hook")!;
  vi.spyOn(settingsApi, "saveScheduledTask")
    .mockRejectedValueOnce(new ApiFailure("invalid_webhook", "Webhook signature requires a secret.", 400))
    .mockResolvedValueOnce(taskHook);

  const user = userEvent.setup();
  render(<ScheduledTasksPage />);
  const dialog = await screen.findByRole("dialog", { name: "Edit scheduled task" });
  const body = dialog.querySelector(".dialog-body") as HTMLElement;
  const foot = dialog.querySelector(".dialog-foot") as HTMLElement;

  await user.type(within(dialog).getByLabelText("Name"), " v2");
  await user.type(within(dialog).getByLabelText("Header"), "X-Hub-Signature-256");
  await user.click(within(dialog).getByRole("button", { name: "Add filter" }));
  await user.type(within(dialog).getByLabelText("Filter 1 path"), "action");
  await user.type(within(dialog).getByLabelText("Filter 1 value"), "opened");

  const saveBtn = within(foot).getByRole("button", { name: "Save changes" });
  await user.click(saveBtn);

  const alert = await within(foot).findByRole("alert");
  expect(alert).toHaveTextContent("Webhook signature requires a secret.");
  expect(alert).toHaveClass("field-error", "task-dialog-error");
  expect(foot.firstElementChild).toBe(alert);
  expect(within(dialog).getAllByRole("alert")).toHaveLength(1);
  expect(within(body).queryByRole("alert")).toBeNull();
  expect(saveBtn).toHaveFocus();
  expect(within(foot).getByRole("button", { name: "Delete task…" })).toBeEnabled();
  expect(within(foot).getByRole("button", { name: "Cancel" })).toBeEnabled();
  expect(within(dialog).getByLabelText("Name")).toHaveValue("Incoming hook v2");
  expect(within(dialog).getByLabelText("Header")).toHaveValue("X-Hub-Signature-256");
  expect(within(dialog).getByLabelText("Filter 1 path")).toHaveValue("action");
  expect(within(dialog).getByLabelText("Filter 1 value")).toHaveValue("opened");

  await user.click(saveBtn);
  await waitFor(() => expect(screen.queryByRole("dialog", { name: "Edit scheduled task" })).toBeNull());
});

it("clears the stale error while saving, re-announces repeated identical rejections, and closes on retry", async () => {
  ready();
  window.location.hash = "#/settings/tasks?task=task-hook&edit=1";
  installMockFetch();
  const taskHook = fixtures.scheduledTasks().find((entry) => entry.id === "task-hook")!;
  const second = deferred<typeof taskHook>();
  const saveSpy = vi.spyOn(settingsApi, "saveScheduledTask")
    .mockRejectedValueOnce(new ApiFailure("invalid_webhook", "Invalid filter expression.", 400))
    .mockImplementationOnce(() => second.promise)
    .mockResolvedValueOnce(taskHook);

  const user = userEvent.setup();
  render(<ScheduledTasksPage />);
  const dialog = await screen.findByRole("dialog", { name: "Edit scheduled task" });
  const foot = dialog.querySelector(".dialog-foot") as HTMLElement;
  const saveBtn = within(foot).getByRole("button", { name: "Save changes" });

  await user.click(saveBtn);
  expect(await within(foot).findByRole("alert")).toHaveTextContent("Invalid filter expression.");

  await user.click(saveBtn);
  expect(within(dialog).queryByRole("alert")).toBeNull();
  expect(saveBtn).toHaveAttribute("aria-busy", "true");
  expect(saveBtn).toHaveAttribute("aria-disabled", "true");
  expect(saveBtn).toHaveFocus();
  expect(saveBtn).not.toBeDisabled();
  await user.click(saveBtn);
  await user.keyboard("{Enter}");
  expect(saveSpy).toHaveBeenCalledTimes(2);

  await act(async () => {
    second.reject(new ApiFailure("invalid_webhook", "Invalid filter expression.", 400));
    await Promise.resolve();
  });
  expect(await within(foot).findByRole("alert")).toHaveTextContent("Invalid filter expression.");
  expect(within(dialog).getAllByRole("alert")).toHaveLength(1);
  expect(saveBtn).toHaveFocus();

  await user.click(saveBtn);
  await waitFor(() => expect(screen.queryByRole("dialog", { name: "Edit scheduled task" })).toBeNull());
  expect(saveSpy).toHaveBeenCalledTimes(3);
});

it("shows Save task errors in .dialog-foot for new webhook tasks and preserves offline disabled state", async () => {
  ready();
  window.location.hash = "#/settings/tasks";
  installMockFetch();
  const created = fixtures.scheduledTasks().find((entry) => entry.id === "task-hook")!;
  vi.spyOn(settingsApi, "saveScheduledTask")
    .mockRejectedValueOnce(new ApiFailure("server_error", "Could not create webhook task.", 500))
    .mockResolvedValueOnce(created);

  const user = userEvent.setup();
  render(<ScheduledTasksPage />);
  await waitFor(() => expect(screen.queryByText("Loading tasks")).toBeNull());
  await user.click(screen.getByRole("button", { name: "New task" }));
  const dialog = await screen.findByRole("dialog", { name: "New scheduled task" });
  const body = dialog.querySelector(".dialog-body") as HTMLElement;
  const foot = dialog.querySelector(".dialog-foot") as HTMLElement;

  await user.type(within(dialog).getByLabelText("Name"), "PR webhook");
  await user.type(within(dialog).getByLabelText("What should the agent do?"), "Inspect the pull request.");
  await user.click(within(dialog).getByRole("button", { name: "Schedule" }));
  await user.click(within(screen.getByRole("listbox")).getByRole("option", { name: "From a webhook" }));

  const saveBtn = within(foot).getByRole("button", { name: "Save task" });
  await user.click(saveBtn);
  expect(await within(foot).findByRole("alert")).toHaveTextContent("Could not create webhook task.");
  expect(within(body).queryByRole("alert")).toBeNull();
  expect(saveBtn).toHaveFocus();

  act(() => useConnection.setState({ offline: true }));
  expect(saveBtn).toBeDisabled();
  expect(within(body).getByRole("status")).toHaveTextContent("Reconnect to save changes. Your edits are still here.");
  expect(within(dialog).getAllByRole("alert")).toHaveLength(1);

  act(() => useConnection.setState({ offline: false }));
  await user.click(saveBtn);
  await waitFor(() => expect(screen.queryByRole("dialog", { name: "New scheduled task" })).toBeNull());
});
