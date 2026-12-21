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
import { clearLiveHumanStopsForTest, liveHumanStopOf } from "../liveStop";
import { useCrewStopQueue } from "../useCrewStopQueue";

const continuous = (): CrewPolicyRead => ({ saved_policy: { mode: "continuous", version: 2 }, effective_policy: { mode: "continuous", version: 2 }, fallback: false, turn_budget: 20, chief_wake_ceiling: 4 });
const finite = (over: Partial<CrewPolicyRead> = {}): CrewPolicyRead => ({ saved_policy: { mode: "finite", version: 1 }, effective_policy: { mode: "finite", version: 1 }, fallback: false, turn_budget: 20, chief_wake_ceiling: 4, ...over });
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
  it("Finite, fallback and unknown policies stop directly without a pending confirm", async () => {
    for (const policy of [finite(), finite({ saved_policy: { mode: "finite", version: 2 }, fallback: true }), null]) {
      clearLiveHumanStopsForTest();
      const { result, stopBot } = setup(policy);
      expect(result.current.confirmRequired).toBe(false);
      await act(async () => { await result.current.requestStopBot("build"); });
      expect(stopBot).toHaveBeenCalledWith("build");
      expect(result.current.pendingStop).toBeNull();
      expect(liveHumanStopOf("t1", "build")).toBe(true);
    }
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

  it("Stop all under Finite stops directly and marks live without a pending confirm", async () => {
    const { result, stopAll } = setup(finite());
    await act(async () => { await result.current.requestStopAll(); });
    expect(stopAll).toHaveBeenCalledTimes(1);
    expect(result.current.pendingStop).toBeNull();
    expect(liveHumanStopOf("t1", "build")).toBe(true);
  });
});

describe("Bot Stop delivery", () => {
  it("allows only one pending Stop per thread and bot, then unlocks on failure or success", async () => {
    const { result, stopBot } = setup(finite());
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
    const { result, stopBot } = setup(finite());
    stopBot.mockImplementationOnce(() => { throw new Error("offline"); });
    await expect(result.current.requestStopBot("build")).rejects.toThrow("offline");
    await result.current.requestStopBot("build");
    expect(stopBot).toHaveBeenCalledTimes(2);
  });

  function panelSetup(policy: CrewPolicyRead) {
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
    const { result, stopBot, onRefreshThread } = panelSetup(finite());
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
    const worker = { bot_id: "build", task_id: "first", group: "running", turns_used: 24, bot_name: "Builder" };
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
      expect(screen.getByText(/is past the/)).toBeVisible();
      expect(screen.queryByRole("button", { name: "Stop" })).toBeNull();
      rerender(card([{ ...bot("executing", "build"), active_task_id: "second" }]));
      expect(screen.queryByRole("button", { name: "Stop" })).toBeNull();
      rerender(card([{ ...bot("executing", "build"), active_task_id: "first" }]));
      fireEvent.click(screen.getByRole("button", { name: "Stop" }));
      expect(stop.mock.calls).toEqual([["build"]]);
    } finally {
      read.mockRestore();
    }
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
