import { act, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { flowMock } from "../../../../../mock/flow";
import { ApiFailure } from "../../../../api/client";
import type { FlowTaskDetail } from "../../../../generated/FlowTaskDetail";
import { useConnection } from "../../../../product/state/connection";
import { installMockFetch } from "../../../../test-support";
import { CrewSurface } from "../../autopilot/approvals/CrewSurface";
import { CrewHome } from "../../home/CrewHome";
import { flowApi } from "./api";

const detail = (id: string, name: string, crew = "crew-docs-0002"): FlowTaskDetail => {
  const sample = flowMock("crew", "GET", "/api/crew/flow/tasks/task-redirect", new URLSearchParams())!.body as FlowTaskDetail;
  return { ...sample, crew, row: { ...sample.row, id, name } };
};
let mock: ReturnType<typeof installMockFetch>;
beforeEach(() => {
  mock = installMockFetch();
  useConnection.setState({ crewPreview: true });
  window.location.hash = "";
  window.localStorage.clear();
});
afterEach(() => vi.restoreAllMocks());
const writes = () => vi.mocked(fetch).mock.calls.filter(([, init]) => init?.method && init.method !== "GET");

it("opens a task outside the current page through CrewSurface and CrewHome", async () => {
  mock.reset("crew");
  const read = vi.spyOn(flowApi, "task").mockResolvedValue(detail("older-task", "Older task"));
  const { unmount } = render(<CrewSurface tab="flow" task="older-task" />);
  expect(await screen.findByRole("heading", { name: "Older task" })).toBeVisible();
  expect(read).toHaveBeenCalledWith("older-task", expect.any(AbortSignal));
  expect(writes()).toHaveLength(0);
  unmount();

  render(<CrewHome initialTab="activity" initialTaskId="older-task" />);
  expect(await screen.findByRole("heading", { name: "Older task" })).toBeVisible();
  expect(writes()).toHaveLength(0);
});

it("uses the missing task view gracefully on 404 without writes", async () => {
  mock.reset("crew");
  vi.spyOn(flowApi, "task").mockRejectedValue(new ApiFailure("not_found", "task", 404));
  render(<CrewSurface tab="flow" task="deleted-task" />);
  expect(await screen.findByText("This task is no longer available")).toBeVisible();
  expect(writes()).toHaveLength(0);
});

it("makes no task read while Preview is off", async () => {
  mock.reset("default");
  useConnection.setState({ crewPreview: false });
  const read = vi.spyOn(flowApi, "task");
  render(<CrewSurface tab="flow" task="older-task" />);
  expect(vi.mocked(fetch).mock.calls).toHaveLength(0);
  expect(screen.getByRole("heading", { level: 1, name: "Crew is turned off" })).toBeVisible();
  expect(screen.queryByRole("tablist")).toBeNull();
  expect(read).not.toHaveBeenCalled();
  expect(writes()).toHaveLength(0);
});

it("never lets an earlier locator response replace the new task", async () => {
  mock.reset("crew");
  let finishOld!: (value: FlowTaskDetail) => void;
  const old = new Promise<FlowTaskDetail>((resolve) => {
    finishOld = resolve;
  });
  const read = vi.spyOn(flowApi, "task").mockImplementation((id) => (id === "old-task" ? old : Promise.resolve(detail("new-task", "New task"))));
  const view = render(<CrewHome initialTab="activity" initialTaskId="old-task" />);
  await waitFor(() => expect(read).toHaveBeenCalledWith("old-task", expect.any(AbortSignal)));
  view.rerender(<CrewHome initialTab="activity" initialTaskId="new-task" />);
  expect(await screen.findByRole("heading", { name: "New task" })).toBeVisible();
  await act(async () => {
    finishOld(detail("old-task", "Old task", "crew-redirect-0001"));
  });
  expect(screen.queryByRole("heading", { name: "Old task" })).toBeNull();
  expect(writes()).toHaveLength(0);
});
