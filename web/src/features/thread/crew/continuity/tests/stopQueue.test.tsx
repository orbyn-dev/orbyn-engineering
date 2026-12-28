import { useConnection } from "../../../../../product/state/connection";
import { useUi } from "../../../../../product/state/ui";
import type { ReactElement } from "react";
import { makeThread } from "../../support/fakeCrewServer";
import { useThreadBotPanelTabs } from "../../useThreadBotPanelTabs";
import { ThreadDelegationCard } from "../../ThreadDelegationCard";
import * as session from "../../session/useThreadSessionView";
import { act, fireEvent, render, renderHook, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { CrewPolicyRead } from "../../../../../generated/CrewPolicyRead";
import type { DelegatedBotSummary } from "../../../../../generated/DelegatedBotSummary";
import { clearLiveHumanStopsForTest, liveHumanStopOf } from "../../../../crew";
import { useCrewStopQueue } from "../useCrewStopQueue";

const continuous = (): CrewPolicyRead => ({ saved_policy: { mode: "continuous", version: 1 }, effective_policy: { mode: "continuous", version: 1 }, chief_wake_ceiling: 20 });
const bot = (state: string, botId: string): DelegatedBotSummary => ({ thread_id: "t1", bot_id: botId, bot_name: botId, state: state as DelegatedBotSummary["state"], status_label: state, queue_depth: 0 } as DelegatedBotSummary);
const bots = [bot("executing", "build"), bot("queued", "review"), bot("executing", "chief")];

afterEach(() => clearLiveHumanStopsForTest());

function setup(policy: CrewPolicyRead | null) {
  const stopBot = vi.fn(async (_botId: string) => ({ ok: true }));
  const stopAll = vi.fn(async () => ({ ok: true }));
  const hook = renderHook(() => useCrewStopQueue({ threadId: "t1", bots, policy, stopBot, stopAll }));
  return { ...hook, stopBot, stopAll };
}

describe("Order 5 S2 stop queue wiring", () => {
  it("Unknown/missing policy stops directly without a pending confirm", async () => {
    clearLiveHumanStopsForTest();
    const { result, stopBot } = setup(null);
    expect(result.current.confirmRequired).toBe(false);
    await act(async () => { await result.current.requestStopBot("build"); });
    expect(stopBot).toHaveBeenCalledWith("build");
    expect(result.current.pendingStop).toBeNull();
    expect(liveHumanStopOf("t1", "build")).toBe(true);
  });

  it("Continuous queues the confirm; Keep working/Escape clears it without stopping; Stop runs then marks live", async () => {
    const { result, stopBot } = setup(continuous());
    expect(result.current.confirmRequired).toBe(true);
    act(() => { result.current.requestStopBot("build"); });
    expect(stopBot).not.toHaveBeenCalled();
    expect(result.current.pendingStop).not.toBeNull();
    act(() => { result.current.clearPendingStop(); });
    expect(result.current.pendingStop).toBeNull();
    expect(stopBot).not.toHaveBeenCalled();
    expect(liveHumanStopOf("t1", "build")).toBe(false);

    act(() => { result.current.requestStopBot("build"); });
    const pending = result.current.pendingStop;
    expect(pending).not.toBeNull();
    await act(async () => { await pending!.run(); });
    expect(stopBot).toHaveBeenCalledTimes(1);
    expect(liveHumanStopOf("t1", "build")).toBe(true);
  });

  it("Stop all queues under Continuous and marks only live delegated bots, never the Chief", async () => {
    const { result, stopAll } = setup(continuous());
    act(() => { result.current.requestStopAll(); });
    expect(stopAll).not.toHaveBeenCalled();
    const pending = result.current.pendingStop;
    expect(pending).not.toBeNull();
    await act(async () => { await pending!.run(); });
    expect(stopAll).toHaveBeenCalledTimes(1);
    expect(liveHumanStopOf("t1", "build")).toBe(true);
    expect(liveHumanStopOf("t1", "review")).toBe(true);
    expect(liveHumanStopOf("t1", "chief")).toBe(false);
  });

  it.each([
    ["all finished", []],
    ["finish", [bot("dormant", "build"), bots[1]!]],
    ["replacement", [{ ...bots[0]!, active_task_id: "next" }, bots[1]!]],
    ["retry", [{ ...bots[0]!, attempt_id: "retry" }, bots[1]!]],
    ["arrival", [...bots, bot("queued", "new")]],
  ] as const)("retires Stop all after a live bot %s, even if the original list returns", async (_, changed) => {
    const stopAll = vi.fn(async () => ({}));
    const { result, rerender } = renderHook((rows: readonly DelegatedBotSummary[]) => useCrewStopQueue({
      threadId: "t1", bots: rows, policy: continuous(), stopBot: vi.fn(), stopAll,
    }), { initialProps: bots });
    act(() => { result.current.requestStopAll(); });
    const old = result.current.pendingStop!;
    rerender([...changed]);
    rerender(bots);
    expect(result.current.pendingStop).toBeNull();
    await old.run();
    expect(stopAll).not.toHaveBeenCalled();
    expect(liveHumanStopOf("t1", "build")).toBe(false);
  });

  it("keeps Stop all across reordering, status updates and unrelated bot changes", async () => {
    const stopAll = vi.fn(async () => ({}));
    const { result, rerender } = renderHook((rows: DelegatedBotSummary[]) => useCrewStopQueue({
      threadId: "t1", bots: rows, policy: continuous(), stopBot: vi.fn(), stopAll,
    }), { initialProps: bots });
    act(() => { result.current.requestStopAll(); });
    const pending = result.current.pendingStop!;
    rerender([bots[1]!, { ...bots[0]!, status_label: "Progress" }, bot("dormant", "other")]);
    expect(result.current.pendingStop).toBe(pending);
    await act(async () => { await pending.run(); });
    expect(stopAll).toHaveBeenCalledTimes(1);
  });

  it("Stop all under unknown policy stops directly and marks live without a pending confirm", async () => {
    const { result, stopAll } = setup(null);
    await act(async () => { await result.current.requestStopAll(); });
    expect(stopAll).toHaveBeenCalledTimes(1);
    expect(result.current.pendingStop).toBeNull();
    expect(liveHumanStopOf("t1", "build")).toBe(true);
  });
});

describe("Bot Stop delivery", () => {
  it("allows only one pending Stop per thread and bot, then unlocks on failure or success", async () => {
    const { result, stopBot } = setup(null);
    let reject!: (error: Error) => void;
    stopBot.mockImplementationOnce(() => new Promise((_, fail) => { reject = fail; }));
    const first = result.current.requestStopBot("build");
    result.current.requestStopBot("build");
    await result.current.requestStopBot("review");
    expect(stopBot.mock.calls).toEqual([["build"], ["review"]]);
    reject(new Error("offline"));
    await expect(first).rejects.toThrow("offline");
    expect(liveHumanStopOf("t1", "build")).toBe(false);
    await result.current.requestStopBot("build");
    await result.current.requestStopBot("build");
    expect(stopBot).toHaveBeenCalledTimes(4);
  });

  it("releases the delivery lock after a synchronous transport error", async () => {
    const { result, stopBot } = setup(null);
    stopBot.mockImplementationOnce(() => { throw new Error("offline"); });
    await expect(result.current.requestStopBot("build")).rejects.toThrow("offline");
    await result.current.requestStopBot("build");
    expect(stopBot).toHaveBeenCalledTimes(2);
  });

  function panelSetup(policy: CrewPolicyRead | null) {
    const thread = makeThread({ id: "t1" });
    const stopBot = vi.fn(async () => {});
    const onRefreshThread = vi.fn(async () => {});
    const onRefreshBots = vi.fn();
    const { result } = renderHook(() => {
      const queue = useCrewStopQueue({ threadId: "t1", bots, policy, stopBot, stopAll: vi.fn() });
      const tabs = useThreadBotPanelTabs({
        threadId: "t1", thread, bots, onRefreshThread, onRefreshBots, onStopBot: queue.requestStopBot,
      });
      const panel = tabs.renderBotTab("build") as ReactElement<{ onStop: (id: string) => void }>;
      return { ...queue, stop: () => panel.props.onStop("build") };
    });
    return { result, stopBot, onRefreshThread, onRefreshBots };
  }

  it("distinguishes a refresh failure from a failed Stop without asking for another write", async () => {
    const { result, stopBot, onRefreshThread } = panelSetup(null);
    const toast = vi.spyOn(useUi.getState(), "pushToast").mockReturnValue(1);
    try {
      onRefreshThread.mockRejectedValueOnce(new Error("offline"));
      await act(async () => { result.current.stop(); result.current.stop(); });
      expect(stopBot).toHaveBeenCalledTimes(1);
      expect(onRefreshThread).toHaveBeenCalledTimes(1);
      expect(toast.mock.calls).toEqual([["Couldn’t refresh this chat."]]);
    } finally {
      toast.mockRestore();
    }
  });

  it("refreshes a continuous bot panel only after a confirmed Stop succeeds", async () => {
    const { result, stopBot, onRefreshThread, onRefreshBots } = panelSetup(continuous());
    stopBot.mockRejectedValueOnce(new Error("offline"));
    await act(async () => { result.current.stop(); });
    act(() => result.current.clearPendingStop());
    expect(onRefreshBots).not.toHaveBeenCalled();
    expect(onRefreshThread).not.toHaveBeenCalled();
    await act(async () => { result.current.stop(); });
    const request = result.current.pendingStop!;
    await expect(request.run()).rejects.toThrow("offline");
    expect(onRefreshThread).not.toHaveBeenCalled();
    await Promise.all([request.run(), request.run()]);
    expect(stopBot).toHaveBeenCalledTimes(2);
    expect(onRefreshBots).toHaveBeenCalledTimes(1);
    expect(onRefreshThread.mock.calls).toEqual([["t1"]]);
  });

  it("omits Stop on cached tabs while the current bot list has no matching target", () => {
    const thread = makeThread({ id: "t1" });
    const { result, rerender } = renderHook((rows: DelegatedBotSummary[]) => useThreadBotPanelTabs({
      threadId: "t1", thread, bots: rows, onRefreshThread: vi.fn(async () => {}),
    }), { initialProps: bots });
    const panel = () => result.current.renderBotTab("build") as ReactElement<{ onStop?: unknown }>;
    expect(panel().props.onStop).toBeTypeOf("function");
    rerender([]);
    expect(panel().props.onStop).toBeUndefined();
    rerender(bots);
    expect(panel().props.onStop).toBeTypeOf("function");
  });

  it("offers Stop on the run card only for the matching live task", () => {
    const worker = { bot_id: "build", task_id: "first", attempt_id: "first", group: "running", turns_used: 24, bot_name: "Builder" };
    const read = vi.spyOn(session, "useThreadSessionView").mockReturnValue({
      view: { thread_id: "t1", workers: [worker] } as session.ThreadSessionViewState["view"],
      refresh: vi.fn(), status: "ready", refreshing: false, lastUpdatedAt: null, error: null,
    });
    const stop = vi.fn();
    const card = (rows: DelegatedBotSummary[]) => (
      <ThreadDelegationCard threadId="t1" bots={rows} policy={continuous()} onStopBot={stop} onSelectBot={vi.fn()} />
    );
    try {
      const { rerender } = render(card([bot("executing", "review")]));
      expect(screen.getByText(/is running continuously/)).toBeVisible();
      expect(screen.queryByRole("button", { name: "Stop" })).toBeNull();
      rerender(card([{ ...bot("executing", "build"), active_task_id: "second" }]));
      expect(screen.queryByRole("button", { name: "Stop" })).toBeNull();
      const paused = { ...bot("paused", "build"), attempt_id: "second" };
      act(() => useConnection.getState().setOffline(true));
      rerender(card([paused]));
      expect(screen.queryByRole("button", { name: "Stop" })).toBeNull();
      act(() => useConnection.getState().setOffline(false));
      expect(screen.queryByRole("button", { name: "Stop" })).toBeNull();
      const staleToken = read.mock.lastCall?.[1];
      rerender(card([{ ...paused, attempt_id: "first" }]));
      expect(read.mock.lastCall?.[1]).not.toBe(staleToken);
      expect(screen.getByRole("button", { name: "Stop" })).toBeVisible();
      rerender(card([{ ...bot("executing", "build"), active_task_id: "first" }]));
      fireEvent.click(screen.getByRole("button", { name: "Stop" }));
      expect(stop.mock.calls).toEqual([["build"]]);
    } finally {
      act(() => useConnection.getState().setOffline(false));
      read.mockRestore();
    }
  });

  it("keeps a single stop through status changes but retires it on a new attempt of the same task", async () => {
    const stopBot = vi.fn(async () => {});
    const first = { ...bot("executing", "build"), active_task_id: "task", attempt_id: "first" };
    const { result, rerender } = renderHook((row: DelegatedBotSummary) => useCrewStopQueue({
      threadId: "t1", bots: [row], policy: continuous(), stopBot, stopAll: vi.fn(),
    }), { initialProps: first });
    act(() => { result.current.requestStopBot("build"); });
    const old = result.current.pendingStop!;
    rerender({ ...first, state: "compacting", status_label: "Compacting" });
    expect(result.current.pendingStop).toBe(old);
    rerender({ ...first, attempt_id: "second" });
    rerender(first);
    expect(result.current.pendingStop).toBeNull();
    await old.run();
    expect(stopBot).not.toHaveBeenCalled();
  });

  it("retires a confirmation when the bot moves to a different task, even if it returns", async () => {
    const stopBot = vi.fn(async () => {});
    const { result, rerender } = renderHook((task: string) => useCrewStopQueue({
      threadId: "t1", bots: [{ ...bot("executing", "build"), active_task_id: task }], policy: continuous(), stopBot, stopAll: vi.fn(),
    }), { initialProps: "first" });
    act(() => { result.current.requestStopBot("build"); });
    const old = result.current.pendingStop!;
    rerender("second");
    rerender("first");
    expect(result.current.pendingStop).toBeNull();
    await old.run();
    expect(stopBot).not.toHaveBeenCalled();
  });
});
