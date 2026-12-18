import { act, renderHook } from "@testing-library/react";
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
