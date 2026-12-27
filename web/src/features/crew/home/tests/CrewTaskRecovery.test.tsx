import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { useConnection } from "../../../../product/state/connection";
import { installMockFetch } from "../../../../test-support";
import { holdFetch, wireWrites } from "../../../../wire.test-support";
import { flowApi } from "../../flow/live/api";
import { useWrites } from "../../writes/store";
import { CrewTaskDetailDrawer } from "../CrewTaskDetailDrawer";

let mock: ReturnType<typeof installMockFetch>;
beforeEach(() => {
  mock = installMockFetch();
  mock.reset("crew");
  useWrites.setState({ ops: {} });
  useConnection.setState({ remote: false });
});
afterEach(() => {
  vi.restoreAllMocks();
  useConnection.setState({ remote: false });
});

const drawer = (id: string) => <CrewTaskDetailDrawer taskId={id} projectId="p-app" onClose={() => undefined} />;

it.each([401, 403])("removes previously visible task details and controls after a %i reload", async (status) => {
  const user = userEvent.setup();
  render(drawer("task-redirect"));
  const dialog = await screen.findByRole("dialog", { name: "Use next in the auth redirect" });
  mock.fail("/api/crew/flow/tasks/task-redirect", 1, status, "forbidden", "Access denied.");
  await user.click(within(dialog).getByRole("button", { name: "Stop" }));
  expect(await within(dialog).findByText("This task is no longer available")).toBeVisible();
  expect(dialog).not.toHaveTextContent("Use next");
  expect(within(dialog).queryByRole("button", { name: "Stop" })).toBeNull();
  expect(wireWrites().filter(({ path }) => path.includes("/cancel"))).toHaveLength(1);
});

it.each(["task", "remote"])("discards an open retry on a change of %s", async (change) => {
  const user = userEvent.setup();
  const sample = await flowApi.task("task-redirect");
  vi.spyOn(flowApi, "task").mockImplementation(async (id) => ({
    ...sample, row: { ...sample.row, id, name: id === "first" ? "First task" : "Second task", could_not_start: true },
  }));
  const view = render(drawer("first"));
  await user.click(await screen.findByRole("button", { name: "Retry" }));
  const prompt = { name: "Retry on another engine?" };
  expect(await screen.findByRole("dialog", prompt)).toBeVisible();
  if (change === "task") {
    view.rerender(drawer("second"));
    await screen.findByRole("dialog", { name: "Second task" });
  } else {
    act(() => useConnection.setState({ remote: true }));
    expect(screen.queryByRole("dialog", prompt)).toBeNull();
    act(() => useConnection.setState({ remote: false }));
  }
  expect(screen.queryByRole("dialog", prompt)).toBeNull();
  expect(wireWrites()).toEqual([]);
});

it("does not offer another task’s actions when the response names a different task", async () => {
  const other = await flowApi.task("task-redirect");
  vi.spyOn(flowApi, "task").mockResolvedValueOnce(other);
  render(drawer("selected"));
  const dialog = await screen.findByRole("dialog");
  expect(await within(dialog).findByText("This task is no longer available")).toBeVisible();
  expect(dialog).not.toHaveTextContent("Use next");
  expect(within(dialog).queryByRole("button", { name: "Stop" })).toBeNull();
});

it("offers a read retry after a temporary failure without repeating Stop", async () => {
  const user = userEvent.setup();
  render(drawer("task-redirect"));
  const dialog = await screen.findByRole("dialog", { name: "Use next in the auth redirect" });
  mock.fail("/api/crew/flow/tasks/task-redirect", 1, 503, "unavailable", "Service unavailable.");
  await user.click(within(dialog).getByRole("button", { name: "Stop" }));
  await user.click(await within(dialog).findByRole("button", { name: "Retry" }));
  expect(await within(dialog).findByText("Use next when it points inside the app")).toBeVisible();
  expect(wireWrites().filter(({ path }) => path.includes("/cancel"))).toHaveLength(1);
});

it("keeps Stop disabled until its follow-up read settles", async () => {
  const user = userEvent.setup();
  render(drawer("task-redirect"));
  const dialog = await screen.findByRole("dialog", { name: "Use next in the auth redirect" });
  const stop = within(dialog).getByRole("button", { name: "Stop" });
  const held = holdFetch("GET", "/api/crew/flow/tasks/task-redirect");
  try {
    await user.click(stop);
    await within(dialog).findByText(/Cancelled\./);
    expect(held.signals).toHaveLength(1);
    expect(stop).toBeDisabled();
    await user.click(stop);
    expect(wireWrites().filter(({ path }) => path.includes("/cancel"))).toHaveLength(1);
  } finally {
    await act(async () => held.release());
  }
});

it("traps Tab and Shift+Tab inside CrewTaskDetailDrawer without escaping to background controls", async () => {
  const user = userEvent.setup();
  render(
    <>
      <button type="button">Background action</button>
      {drawer("task-redirect")}
    </>,
  );
  const dialog = await screen.findByRole("dialog", { name: "Use next in the auth redirect" });
  const closeBtn = within(dialog).getByRole("button", { name: "Close" });
  const summary = dialog.querySelector<HTMLElement>("details summary");
  expect(summary).not.toBeNull();
  expect(closeBtn).toHaveFocus();

  await user.tab({ shift: true });
  expect(summary).toHaveFocus();
  expect(dialog.contains(document.activeElement)).toBe(true);

  await user.tab();
  expect(closeBtn).toHaveFocus();
  expect(dialog.contains(document.activeElement)).toBe(true);
});
