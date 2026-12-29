import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useThreadLogs } from "../../../../product/state/threadLogs";
import { emptyLog } from "../../../../product/timeline/projection";
import type { BackgroundTaskState } from "../../../../product/timeline/types";
import { resetPendingStopsForTests } from "../../../crew";
import { JobSection } from "../../../thread/crew/session/JobSection";
import type { JobRow } from "../../../thread/crew/session/sessionRows";
import * as sessionViewApi from "../../../thread/crew/session/sessionViewApi";
import * as panelsApi from "../../api";
import { BackgroundTasks } from "../BackgroundTasks";

function runningTask(taskId: string): BackgroundTaskState {
  return {
    taskId,
    kind: "shell",
    command: "cargo test",
    startedAt: "2026-12-21T03:55:00Z",
    state: "running",
    stoppable: true,
  };
}

function runningJobRow(taskId: string, workerThreadId: string | null = null): JobRow {
  return {
    job: {
      task_id: taskId,
      title: "cargo test",
      kind: "shell",
      state: "running",
      stoppable: true,
      worker_thread_id: workerThreadId,
    } as JobRow["job"],
    title: "cargo test",
    detail: "Running",
    meta: "2s",
    duration: "2s",
    stateLabel: "Running",
    tone: "info",
    sourceLabel: "Thread",
    exitCode: null,
    failureReason: null,
    outputAvailable: null,
    outputTail: null,
  };
}

function seedThreadTasks(entries: Record<string, Record<string, BackgroundTaskState>>) {
  const logs: Record<string, typeof emptyLog> = {};
  for (const [threadId, backgroundTasks] of Object.entries(entries)) {
    logs[threadId] = { ...emptyLog, backgroundTasks };
  }
  useThreadLogs.setState({ logs, streams: {}, prompts: {} });
}

beforeEach(() => {
  useThreadLogs.setState({ logs: {}, streams: {}, prompts: {} });
  resetPendingStopsForTests();
});

afterEach(() => {
  cleanup();
  resetPendingStopsForTests();
  vi.restoreAllMocks();
});

describe("BackgroundTasks shared pending stop", () => {
  it("keeps Stop disabled across remount while in flight, scopes by thread, and allows retry after failure", async () => {
    seedThreadTasks({
      "t-a": { "task-42": runningTask("task-42") },
      "t-b": { "task-42": runningTask("task-42") },
    });

    let rejectFirst!: (err: Error) => void;
    const stopSpy = vi.spyOn(panelsApi, "stopBackgroundTask")
      .mockImplementationOnce(() => new Promise<void>((_, rej) => { rejectFirst = rej; }))
      .mockResolvedValueOnce(undefined);

    const first = render(<BackgroundTasks threadId="t-a" />);
    const firstStop = screen.getByRole("button", { name: "Stop cargo test" });
    expect(firstStop).toHaveTextContent("Stop");
    fireEvent.click(firstStop);
    expect(stopSpy).toHaveBeenCalledTimes(1);
    expect(stopSpy).toHaveBeenCalledWith("t-a", "task-42");
    const firstStopping = screen.getByRole("button", { name: "Stopping cargo test" });
    expect(firstStopping).toBeDisabled();
    expect(firstStopping).toHaveTextContent("Stopping…");
    first.unmount();

    // Another thread with the same taskId is not locked.
    const other = render(<BackgroundTasks threadId="t-b" />);
    expect(screen.getByRole("button", { name: "Stop cargo test" })).not.toBeDisabled();
    other.unmount();

    // Reopening Activity panel for t-a keeps Stop disabled and sends no duplicate request.
    render(<BackgroundTasks threadId="t-a" />);
    const remounted = screen.getByRole("button", { name: "Stopping cargo test" });
    expect(remounted).toBeDisabled();
    fireEvent.click(remounted);
    expect(stopSpy).toHaveBeenCalledTimes(1);

    await act(async () => { rejectFirst(new Error("stop failed")); });
    const retry = screen.getByRole("button", { name: "Stop cargo test" });
    expect(retry).not.toBeDisabled();

    await act(async () => { fireEvent.click(retry); });
    expect(stopSpy).toHaveBeenCalledTimes(2);
  });

  it("gives each running task Stop button a per-task aria-label while keeping visible Stop text", () => {
    seedThreadTasks({
      "t-multi": {
        "task-1": { ...runningTask("task-1"), command: "cargo test" },
        "task-2": { ...runningTask("task-2"), command: "npm run build" },
      },
    });
    vi.spyOn(panelsApi, "stopBackgroundTask").mockImplementation(() => new Promise<void>(() => {}));

    render(<BackgroundTasks threadId="t-multi" />);
    const stopCargo = screen.getByRole("button", { name: "Stop cargo test" });
    const stopBuild = screen.getByRole("button", { name: "Stop npm run build" });
    expect(stopCargo).toHaveTextContent("Stop");
    expect(stopBuild).toHaveTextContent("Stop");

    fireEvent.click(stopBuild);
    const stoppingBuild = screen.getByRole("button", { name: "Stopping npm run build" });
    expect(stoppingBuild).toBeDisabled();
    expect(stoppingBuild).toHaveTextContent("Stopping…");
    expect(screen.getByRole("button", { name: "Stop cargo test" })).not.toBeDisabled();
  });

  it("shares the jobStopKey lock between JobSection and BackgroundTasks in both directions", async () => {
    seedThreadTasks({
      "t-shared": { "job-99": runningTask("job-99") },
    });

    let resolveSessionStop!: () => void;
    const sessionStopSpy = vi.spyOn(sessionViewApi, "stopBackgroundJob").mockImplementation(
      () => new Promise<void>((res) => { resolveSessionStop = res; }),
    );
    let resolvePanelStop!: () => void;
    const panelStopSpy = vi.spyOn(panelsApi, "stopBackgroundTask").mockImplementation(
      () => new Promise<void>((res) => { resolvePanelStop = res; }),
    );

    render(
      <>
        <JobSection rows={[runningJobRow("job-99")]} threadId="t-shared" threadTasks={{}} onRefresh={vi.fn()} />
        <BackgroundTasks threadId="t-shared" />
      </>,
    );

    const sessionList = screen.getByRole("list", { name: "Background jobs" });
    const activitySection = screen.getByRole("region", { name: "Background tasks" });

    // 1) Stop from JobSection disables Stop in BackgroundTasks and prevents duplicate call.
    fireEvent.click(within(sessionList).getByRole("button", { name: "Stop cargo test" }));
    expect(sessionStopSpy).toHaveBeenCalledTimes(1);
    const activityStopping = within(activitySection).getByRole("button", { name: "Stopping cargo test" });
    expect(activityStopping).toBeDisabled();
    fireEvent.click(activityStopping);
    expect(panelStopSpy).not.toHaveBeenCalled();

    await act(async () => { resolveSessionStop(); });
    expect(within(activitySection).getByRole("button", { name: "Stop cargo test" })).not.toBeDisabled();

    // 2) Stop from BackgroundTasks disables Stop in JobSection and prevents duplicate call.
    fireEvent.click(within(activitySection).getByRole("button", { name: "Stop cargo test" }));
    expect(panelStopSpy).toHaveBeenCalledTimes(1);
    const sessionStopping = within(sessionList).getByRole("button", { name: "Stopping… cargo test" });
    expect(sessionStopping).toBeDisabled();
    fireEvent.click(sessionStopping);
    expect(sessionStopSpy).toHaveBeenCalledTimes(1);

    await act(async () => { resolvePanelStop(); });
    expect(within(sessionList).getByRole("button", { name: "Stop cargo test" })).not.toBeDisabled();
  });
});
