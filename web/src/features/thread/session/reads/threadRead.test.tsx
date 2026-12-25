import { act, renderHook } from "@testing-library/react";
import { StrictMode } from "react";
import { afterEach, expect, it, vi } from "vitest";
import { dataChanged } from "../../../../api/shell";
import type { ThreadSessionView } from "../../../../generated/ThreadSessionView";
import { COALESCE_MS, startDataRefresh } from "../../../../lib/dataRefresh";
import * as api from "../../api";
import * as sessions from "../../crew/session/sessionViewApi";
import { useThreadSessionView } from "../../crew/session/useThreadSessionView";
import { useSessionFollow } from "../SessionFollow";
import { useSessionPlan } from "./useSessionPlan";

const view = (id: string, revision: number): ThreadSessionView => ({
  thread_id: id, revision, project_id: "project", generated_at: "2026-01-01T00:00:00Z",
  environment: { project_name: "App", trusted: true },
  workers: [], shared_tasks: [], background_jobs: [], notices: [],
});

afterEach(() => {
  vi.restoreAllMocks();
  vi.useRealTimers();
});

it("shares one session request, snapshot and visible-tab poller until the last consumer leaves", async () => {
  vi.useFakeTimers();
  const intervals = vi.spyOn(window, "setInterval");
  const read = vi.spyOn(sessions, "getThreadSession").mockResolvedValue(view("one", 1));
  const first = renderHook(() => useThreadSessionView("one", "transcript"), { wrapper: StrictMode });
  await act(async () => {});
  const second = renderHook(() => useThreadSessionView("one", "panel"));
  expect(read).toHaveBeenCalledTimes(1);
  expect(intervals.mock.calls.filter(([, delay]) => delay === 15_000)).toHaveLength(1);
  expect(second.result.current.view).toBe(first.result.current.view);
  first.unmount();
  read.mockResolvedValue(view("one", 2));
  await act(() => vi.advanceTimersByTimeAsync(15_000));
  expect(second.result.current.view?.revision).toBe(2);
  expect(read).toHaveBeenCalledTimes(2);
  second.unmount();
  await act(() => vi.advanceTimersByTimeAsync(15_000));
  expect(read).toHaveBeenCalledTimes(2);
});

it("keeps session invalidation thread-scoped and rejects late responses on a switch", async () => {
  vi.useFakeTimers();
  const stop = startDataRefresh();
  const read = vi.spyOn(sessions, "getThreadSession");
  let finish!: (result: ThreadSessionView) => void;
  read.mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; })).mockResolvedValue(view("two", 1));
  const result = renderHook((id) => useThreadSessionView(id), { initialProps: "one" });
  result.rerender("two");
  await act(async () => { finish(view("one", 2)); });
  expect(result.result.current.view?.thread_id).toBe("two");
  expect(read.mock.calls[0]?.[1]?.aborted).toBe(true);
  try {
    dataChanged("session:one");
    await act(() => vi.advanceTimersByTimeAsync(COALESCE_MS));
    expect(read).toHaveBeenCalledTimes(2);
    dataChanged("session:two");
    dataChanged("session:two");
    await act(() => vi.advanceTimersByTimeAsync(COALESCE_MS));
    expect(read).toHaveBeenCalledTimes(3);
  } finally {
    stop();
    result.unmount();
  }
});

it("shares the header and dock read and queues only one fresh read for changes in flight", async () => {
  vi.useFakeTimers();
  const stop = startDataRefresh();
  let release!: () => void;
  const read = vi.spyOn(api, "readSessionPlan")
    .mockImplementationOnce(() => new Promise((resolve) => { release = () => resolve({ revision: 1, plan: null }); }))
    .mockResolvedValue({ revision: 2, plan: { title: "Updated", id: "p", markdown: "", constraints: "", steps: [] } });
  const header = renderHook(() => useSessionFollow("one", "project"));
  const dock = renderHook(() => useSessionPlan("one", "project"));
  try {
    expect(read).toHaveBeenCalledTimes(1);
    for (const topic of ["session_plan:one", "session-plan:one"]) {
      dataChanged(topic);
      await act(() => vi.advanceTimersByTimeAsync(COALESCE_MS));
      expect(read).toHaveBeenCalledTimes(1);
    }
    await act(async () => { release(); });
    expect(read).toHaveBeenCalledTimes(2);
    expect(header.result.current).toBe("Updated");
    expect(dock.result.current.data?.revision).toBe(2);
    const panel = renderHook(() => useSessionPlan("one", "project"));
    expect(panel.result.current.data).toBe(dock.result.current.data);
    expect(read).toHaveBeenCalledTimes(2);
    panel.unmount();
  } finally {
    stop();
    header.unmount();
    dock.unmount();
  }
});
