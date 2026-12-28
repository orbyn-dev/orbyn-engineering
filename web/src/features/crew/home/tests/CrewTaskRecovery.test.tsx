import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { FlowTaskDetail } from "../../../../generated/FlowTaskDetail";
import { useConnection } from "../../../../product/state/connection";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import { holdFetch, wireWrites } from "../../../../wire.test-support";
import { flowApi } from "../../flow/live/api";
import { useWrites } from "../../writes/store";
import { CrewHome } from "../CrewHome";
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

it("UX-493: displays same-engine review authorization source (person_once, autopilot_full, unknown) beside the stage", async () => {
  const baseDetail = (allowedBy: unknown, sameEngine = true): FlowTaskDetail => ({
    crew: "crew-1",
    row: {
      id: "task-same-auth", name: "Auth redirect check", kind: "change", state: "passed", owner: "Builder",
      engine: "claude", could_not_start: false, round: 1, resumed: false,
      created_at: "2026-11-07T13:55:00Z", updated_at: "2026-11-07T14:00:00Z",
      cells: [{ stage: "build", state: "done" }, { stage: "security", state: "running" }],
    },
    brief: { purpose: "Verify redirect allowlist", files: [], budget_turns: 20, budget_minutes: 30 },
    route: { engine: "claude", model: "Opus 5.5", tier: "lead" },
    lanes: [{
      lane: "security", group: "security", task: "l-sec", round: 1, state: "running",
      engine: "claude", model: "Opus 5.5", findings: 0, confirmed: 0, unconfirmed: 0,
      same_engine: sameEngine, same_engine_allowed_by: allowedBy as FlowTaskDetail["lanes"][number]["same_engine_allowed_by"],
    }],
    findings: [], gates: [], rounds: [], truncated: false,
  });
  const cases: Array<[unknown, boolean, string | null]> = [
    ["person_once", true, "Same engine as author · Allowed once by you"],
    ["autopilot_full", true, "Same engine as author · Allowed by full autopilot"],
    [null, true, "Same engine as author · Authorization unknown"],
    ["policy_override", true, "Same engine as author · Authorization unknown (policy_override)"],
    [null, false, null],
  ];
  for (const [allowedBy, sameEngine, expected] of cases) {
    const spy = vi.spyOn(flowApi, "task").mockResolvedValueOnce(baseDetail(allowedBy, sameEngine));
    const { unmount } = render(<CrewTaskDetailDrawer taskId="task-same-auth" projectId="p-app" onClose={() => undefined} />);
    const dialog = await screen.findByRole("dialog", { name: "Auth redirect check" });
    await within(dialog).findByText("Security review");
    if (expected) expect(within(dialog).getByText(expected)).toBeVisible();
    else expect(within(dialog).queryByText(/Same engine as author/)).toBeNull();
    unmount();
    spy.mockRestore();
  }
});

it("UX-568: moves initial focus inside direct-linked task drawer and restores to row Details or heading on dismiss", async () => {
  const user = userEvent.setup();
  useWorkspace.setState({
    projects: {
      data: [{ id: "p-app", name: "orbyn-engineering", path: "/fixture/p-app", trusted: true, is_git: true, managed: false, scratch: false, created_at: "2026-11-01T00:00:00Z" }],
      error: null, loading: false,
    },
  });
  const { unmount } = render(<CrewHome initialTab="activity" initialTaskId="task-redirect" />);
  const dialog = await screen.findByRole("dialog");
  expect(dialog).toHaveAttribute("data-keep-route-focus");
  const closeBtn = within(dialog).getByRole("button", { name: "Close" });
  expect(closeBtn).toHaveAttribute("data-autofocus");
  expect(closeBtn).toHaveFocus();

  const list = await screen.findByRole("list", { name: "Crew activity" });
  const detailsBtn = await within(list).findByRole("button", { name: "Details: Use next in the auth redirect" });
  await user.click(closeBtn);
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(detailsBtn).toHaveFocus();
  unmount();

  render(<CrewHome initialTab="activity" initialTaskId="task-vanished-404" />);
  const missingDialog = await screen.findByRole("dialog");
  expect(within(missingDialog).getByRole("button", { name: "Close" })).toHaveFocus();
  await user.keyboard("{Escape}");
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(screen.getByRole("heading", { name: "Project activity" })).toHaveFocus();
});
