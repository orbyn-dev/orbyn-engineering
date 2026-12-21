import { act, cleanup, fireEvent, render, renderHook, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { CrewPolicyRead } from "../../../../../generated/CrewPolicyRead";
import type { DelegatedBotSummary } from "../../../../../generated/DelegatedBotSummary";
import { resetPendingStopsForTests } from "../../../../crew";
import { BotSessionPanel } from "../../BotSessionPanel";
import { ThreadDelegationCard } from "../../ThreadDelegationCard";
import * as sessionViewApi from "../../session/sessionViewApi";
import { JobSection } from "../../session/JobSection";
import type { JobRow } from "../../session/sessionRows";
import * as sessionHook from "../../session/useThreadSessionView";
import { clearLiveHumanStopsForTest } from "../liveStop";
import { useBotStopDelivery, useCrewStopQueue } from "../useCrewStopQueue";

const finite: CrewPolicyRead = {
  saved_policy: { mode: "finite", version: 1 },
  effective_policy: { mode: "finite", version: 1 },
  fallback: false,
  turn_budget: 20,
  chief_wake_ceiling: 4,
};

const bot = (botId: string): DelegatedBotSummary => ({
  thread_id: "t-remount",
  bot_id: botId,
  bot_name: botId === "build" ? "Builder" : "Reviewer",
  role: "builder",
  face_shape: "squircle",
  face_color: "#4F8EF7",
  state: "executing",
  status_label: "Working",
  active_task_id: null,
  queue_depth: 0,
  worker_thread_id: "w-" + botId,
});

const bots = [bot("build"), bot("review")];

const jobRow = (taskId: string, workerThreadId: string | null = null): JobRow => ({
  job: { task_id: taskId, title: "Cargo test", kind: "shell", state: "running", stoppable: true, worker_thread_id: workerThreadId } as JobRow["job"],
  title: "Cargo test",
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
});

afterEach(() => {
  cleanup();
  resetPendingStopsForTests();
  clearLiveHumanStopsForTest();
  vi.restoreAllMocks();
});

describe("pending stop remount and dual-instance guards", () => {
  it("shares in-flight guard across useBotStopDelivery instances, blocks per-bot while stopAll is pending, and retries after failure", async () => {
    let rejectBot!: (err: Error) => void;
    const stopThreadBot = vi.fn<() => Promise<void>>()
      .mockImplementationOnce(() => new Promise<void>((_, rej) => { rejectBot = rej; }))
      .mockResolvedValueOnce(undefined);
    const first = renderHook(() => useBotStopDelivery());
    const second = renderHook(() => useBotStopDelivery());

    const pending = first.result.current("t-dual", "build", stopThreadBot);
    expect(second.result.current("t-dual", "build", stopThreadBot)).toBeUndefined();
    expect(stopThreadBot).toHaveBeenCalledTimes(1);

    rejectBot(new Error("network"));
    await expect(pending).rejects.toThrow("network");

    await second.result.current("t-dual", "build", stopThreadBot);
    expect(stopThreadBot).toHaveBeenCalledTimes(2);

    let resolveAll!: () => void;
    const stopAll = vi.fn(() => new Promise<void>((res) => { resolveAll = res; }));
    const stopBot = vi.fn(async () => {});
    const queue = renderHook(() => useCrewStopQueue({ threadId: "t-remount", bots, policy: finite, stopBot, stopAll }));
    const allPending = queue.result.current.requestStopAll();
    expect(queue.result.current.requestStopBot("build")).toBeUndefined();
    expect(stopBot).not.toHaveBeenCalled();

    await act(async () => { resolveAll(); await allPending; });
    await act(async () => { await queue.result.current.requestStopBot("build"); });
    expect(stopBot).toHaveBeenCalledTimes(1);
  });

  it("keeps ThreadDelegationCard Stop all disabled across remount and sends at most one stopAll request", async () => {
    vi.spyOn(sessionHook, "useThreadSessionView").mockReturnValue({
      view: null, refresh: vi.fn(), status: "ready", refreshing: false, lastUpdatedAt: null, error: null,
    });
    let resolve!: () => void;
    const stopAll = vi.fn(() => new Promise<void>((res) => { resolve = res; }));

    function Harness() {
      const queue = useCrewStopQueue({ threadId: "t-remount", bots, policy: finite, stopBot: vi.fn(async () => {}), stopAll });
      return <ThreadDelegationCard threadId="t-remount" bots={bots} policy={finite} onSelectBot={vi.fn()} onStopAll={queue.requestStopAll} />;
    }

    const first = render(<Harness />);
    fireEvent.click(screen.getByRole("button", { name: "Stop all" }));
    expect(stopAll).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("button", { name: "Stopping…" })).toBeDisabled();
    first.unmount();

    render(<Harness />);
    const remounted = screen.getByRole("button", { name: "Stopping…" });
    expect(remounted).toBeDisabled();
    fireEvent.click(remounted);
    expect(stopAll).toHaveBeenCalledTimes(1);

    await act(async () => { resolve(); });
    expect(screen.getByRole("button", { name: "Stop all" })).not.toBeDisabled();
  });

  it("keeps default DirectComposer and Chief header Stop disabled across remount and allows retry after failure", async () => {
    vi.spyOn(sessionHook, "useThreadSessionView").mockReturnValue({
      view: null, refresh: vi.fn(), status: "ready", refreshing: false, lastUpdatedAt: null, error: null,
    });
    let reject!: (err: Error) => void;
    const stopThreadBot = vi.fn<() => Promise<void>>()
      .mockImplementationOnce(() => new Promise<void>((_, rej) => { reject = rej; }))
      .mockResolvedValueOnce(undefined);

    function PanelHarness() {
      const deliver = useBotStopDelivery();
      return (
        <BotSessionPanel
          bot={bots[0]!}
          threadId="t-remount"
          projectId="p-1"
          onStop={(botId) => { void deliver("t-remount", botId, stopThreadBot)?.catch(() => {}); }}
        />
      );
    }

    const first = render(<PanelHarness />);
    fireEvent.click(screen.getByRole("button", { name: "Stop Builder" }));
    expect(stopThreadBot).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("button", { name: "Stopping…" })).toBeDisabled();
    first.unmount();

    render(<PanelHarness />);
    const remountedDirect = screen.getByRole("button", { name: "Stopping…" });
    expect(remountedDirect).toBeDisabled();
    fireEvent.click(remountedDirect);
    fireEvent.click(screen.getByRole("radio", { name: /Ask Chief about Builder/i }));
    expect(screen.getByRole("button", { name: "Stop Builder" })).toBeDisabled();
    expect(stopThreadBot).toHaveBeenCalledTimes(1);

    await act(async () => { reject(new Error("offline")); });
    const retryBtn = screen.getByRole("button", { name: "Stop Builder" });
    expect(retryBtn).not.toBeDisabled();
    await act(async () => { fireEvent.click(retryBtn); });
    expect(stopThreadBot).toHaveBeenCalledTimes(2);
  });

  it("scopes JobSection pending Stop by thread and keeps Stop disabled across tab-switch remount", async () => {
    let resolve!: () => void;
    const stopJobSpy = vi.spyOn(sessionViewApi, "stopBackgroundJob").mockImplementation(
      () => new Promise<void>((res) => { resolve = res; }),
    );
    const onRefresh = vi.fn();

    const first = render(<JobSection rows={[jobRow("job-42")]} threadId="t-a" threadTasks={{}} onRefresh={onRefresh} />);
    fireEvent.click(screen.getByRole("button", { name: "Stop" }));
    expect(stopJobSpy).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("button", { name: "Stopping…" })).toBeDisabled();
    first.unmount();

    // Another thread with the same task_id is NOT locked.
    const other = render(<JobSection rows={[jobRow("job-42")]} threadId="t-b" threadTasks={{}} onRefresh={onRefresh} />);
    expect(screen.getByRole("button", { name: "Stop" })).not.toBeDisabled();
    other.unmount();

    // Switching back to thread t-a keeps Stop disabled and blocks duplicates.
    render(<JobSection rows={[jobRow("job-42")]} threadId="t-a" threadTasks={{}} onRefresh={onRefresh} />);
    const remounted = screen.getByRole("button", { name: "Stopping…" });
    expect(remounted).toBeDisabled();
    fireEvent.click(remounted);
    expect(stopJobSpy).toHaveBeenCalledTimes(1);

    await act(async () => { resolve(); });
    expect(onRefresh).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("button", { name: "Stop" })).not.toBeDisabled();
  });
});
