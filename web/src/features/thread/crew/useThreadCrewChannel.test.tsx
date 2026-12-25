import { act, render, renderHook, screen, waitFor } from "@testing-library/react";
import { Activity } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../api/client";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import type { ThreadBotsResponse } from "../../../generated/ThreadBotsResponse";
import { useConnection } from "../../../product/state/connection";
import * as crew from "../../crew";
import type { ThreadChannelStreamHandlers } from "../../crew/home/crewChannelApi";
import { useThreadCrewChannel } from "./useThreadCrewChannel";

function bot(id: string, state: DelegatedBotSummary["state"]): DelegatedBotSummary {
  return {
    thread_id: "t-crew",
    bot_id: id,
    bot_name: id,
    role: "builder",
    face_shape: "hex",
    face_color: "blue",
    state,
    status_label: state,
    active_task_id: null,
    queue_depth: 0,
    worker_thread_id: null,
    last_summary: null,
  };
}

describe("useThreadCrewChannel sequenced SSE snapshot fencing", () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("ignores stale HTTP getThreadBots goal, policy, goalStatus, bots, and state after SSE snapshot and drops stale SSE updates", async () => {
    let resolveHttp!: (value: ThreadBotsResponse) => void;
    let capturedSignal: AbortSignal | undefined;
    vi.spyOn(crew, "getThreadBots").mockImplementation((_threadId, signal) => {
      capturedSignal = signal;
      return new Promise<ThreadBotsResponse>((resolve) => {
        resolveHttp = resolve;
      });
    });

    let streamHandlers: ThreadChannelStreamHandlers | null = null;
    vi.spyOn(crew, "subscribeThreadChannel").mockImplementation((_threadId, handlers) => {
      streamHandlers = handlers;
      return () => undefined;
    });

    const { result } = renderHook(() => useThreadCrewChannel("t-crew-seq", true));
    await waitFor(() => expect(streamHandlers).not.toBeNull());

    const liveBot = bot("b-live", "executing");
    act(() => {
      streamHandlers?.onSnapshot?.(
        { thread_id: "t-crew-seq", state: "active", bots: [liveBot] } as never,
        1,
      );
    });

    expect(capturedSignal?.aborted).toBe(false);
    expect(result.current.bots.map((b) => b.bot_id)).toEqual(["b-live"]);
    expect(result.current.channelState).toBe("active");

    // Slow HTTP response started before SSE snapshot must not overwrite goalSnapshot or bots/state.
    const staleGoal = { id: "g-stale", summary: "Stale goal" } as unknown as ThreadBotsResponse["goal"];
    const stalePolicy = { mode: "stale" } as unknown as ThreadBotsResponse["policy"];
    const staleGoalStatus = { state: "running" } as unknown as ThreadBotsResponse["goal_status"];
    await act(async () => {
      resolveHttp({
        thread_id: "t-crew-seq",
        state: "idle",
        bots: [bot("b-stale", "dormant")],
        goal: staleGoal,
        policy: stalePolicy,
        goal_status: staleGoalStatus,
      } as unknown as ThreadBotsResponse);
    });
    expect(result.current.goal).toBeNull();
    expect(result.current.policy).toBeNull();
    expect(result.current.goalStatus).toBeNull();
    expect(result.current.bots.map((b) => b.bot_id)).toEqual(["b-live"]);
    expect(result.current.channelState).toBe("active");

    // Out-of-order/duplicate SSE update with seq <= 1 is ignored.
    act(() => {
      streamHandlers?.onUpdate?.(
        { thread_id: "t-crew-seq", state: "idle", bots: [bot("b-old", "dormant")] } as never,
        1,
      );
    });
    expect(result.current.bots.map((b) => b.bot_id)).toEqual(["b-live"]);

    // Newer SSE update with seq 2 applies cleanly.
    act(() => {
      streamHandlers?.onUpdate?.(
        { thread_id: "t-crew-seq", state: "idle", bots: [bot("b-done", "retired")] } as never,
        2,
      );
    });
    expect(result.current.bots.map((b) => b.bot_id)).toEqual(["b-done"]);
    expect(result.current.channelState).toBe("idle");
  });

  it("does not overwrite existing goal, policy, or goalStatus when a slow refresh returns after a newer SSE update", async () => {
    const freshGoal = { id: "g-fresh", summary: "Fresh goal" } as unknown as ThreadBotsResponse["goal"];
    const freshPolicy = { mode: "fresh" } as unknown as ThreadBotsResponse["policy"];
    const freshStatus = { state: "active" } as unknown as ThreadBotsResponse["goal_status"];
    const staleGoal = { id: "g-stale", summary: "Stale goal" } as unknown as ThreadBotsResponse["goal"];
    const stalePolicy = { mode: "stale" } as unknown as ThreadBotsResponse["policy"];
    const staleStatus = { state: "paused" } as unknown as ThreadBotsResponse["goal_status"];

    let resolveSlowRefresh!: (value: ThreadBotsResponse) => void;
    const readSpy = vi.spyOn(crew, "getThreadBots")
      .mockResolvedValueOnce({
        thread_id: "t-goal",
        state: "active",
        bots: [bot("b-1", "executing")],
        goal: freshGoal,
        policy: freshPolicy,
        goal_status: freshStatus,
      } as unknown as ThreadBotsResponse)
      .mockImplementationOnce(
        () =>
          new Promise<ThreadBotsResponse>((resolve) => {
            resolveSlowRefresh = resolve;
          }),
      );

    let streamHandlers: ThreadChannelStreamHandlers | null = null;
    vi.spyOn(crew, "subscribeThreadChannel").mockImplementation((_threadId, handlers) => {
      streamHandlers = handlers;
      return () => undefined;
    });

    const { result } = renderHook(() => useThreadCrewChannel("t-goal", true));
    await waitFor(() => expect(result.current.goal).toEqual(freshGoal));
    expect(result.current.policy).toEqual(freshPolicy);
    expect(result.current.goalStatus).toEqual(freshStatus);

    act(() => {
      result.current.refresh();
    });
    await waitFor(() => expect(readSpy).toHaveBeenCalledTimes(2));

    // Newer SSE update arrives while the HTTP refresh is still in flight.
    act(() => {
      streamHandlers?.onUpdate?.(
        { thread_id: "t-goal", state: "idle", bots: [bot("b-1", "retired")] } as never,
        2,
      );
    });
    expect(result.current.channelState).toBe("idle");

    // Slow refresh returns afterwards and must not roll goal/policy/goalStatus or bots backwards.
    await act(async () => {
      resolveSlowRefresh({
        thread_id: "t-goal",
        state: "active",
        bots: [bot("b-stale", "executing")],
        goal: staleGoal,
        policy: stalePolicy,
        goal_status: staleStatus,
      } as unknown as ThreadBotsResponse);
    });
    expect(result.current.goal).toEqual(freshGoal);
    expect(result.current.policy).toEqual(freshPolicy);
    expect(result.current.goalStatus).toEqual(freshStatus);
    expect(result.current.bots.map((b) => b.bot_id)).toEqual(["b-1"]);
    expect(result.current.channelState).toBe("idle");
  });

  it.each(["stopBot", "stopAll"] as const)(
    "does not clobber Thread B when %s from Thread A resolves after switching threads",
    async (action) => {
      const botA = bot("b-a", "executing");
      const botB = bot("b-b", "executing");
      const goalB = { id: "g-b", summary: "Thread B goal" } as unknown as ThreadBotsResponse["goal"];
      vi.spyOn(crew, "getThreadBots").mockImplementation(async (tid) =>
        tid === "t-a"
          ? ({ thread_id: "t-a", state: "active", bots: [botA] } as unknown as ThreadBotsResponse)
          : ({ thread_id: "t-b", state: "dispatched", bots: [botB], goal: goalB } as unknown as ThreadBotsResponse),
      );
      vi.spyOn(crew, "subscribeThreadChannel").mockImplementation(() => () => undefined);

      let resolveStop!: (value: ThreadBotsResponse) => void;
      const stopPromise = new Promise<ThreadBotsResponse>((resolve) => {
        resolveStop = resolve;
      });
      if (action === "stopBot") {
        vi.spyOn(crew, "stopThreadBot").mockReturnValue(stopPromise);
      } else {
        vi.spyOn(crew, "stopAllThreadBots").mockReturnValue(stopPromise);
      }

      const { result, rerender } = renderHook(
        ({ threadId }) => useThreadCrewChannel(threadId, true),
        { initialProps: { threadId: "t-a" } },
      );
      await waitFor(() => expect(result.current.bots.map((b) => b.bot_id)).toEqual(["b-a"]));

      const pending = action === "stopBot"
        ? result.current.stopBot("b-a")
        : result.current.stopAll();

      // Switch to Thread B before the stop response returns.
      rerender({ threadId: "t-b" });
      await waitFor(() => expect(result.current.bots.map((b) => b.bot_id)).toEqual(["b-b"]));
      expect(result.current.channelState).toBe("dispatched");
      expect(result.current.goal).toEqual(goalB);

      const staleStopRes = {
        thread_id: "t-a",
        state: "idle",
        bots: [bot("b-a", "retired")],
        goal: { id: "g-a" },
      } as unknown as ThreadBotsResponse;
      await act(async () => {
        resolveStop(staleStopRes);
        await pending;
      });

      expect(result.current.bots.map((b) => b.bot_id)).toEqual(["b-b"]);
      expect(result.current.channelState).toBe("dispatched");
      expect(result.current.goal).toEqual(goalB);
    },
  );

  it.each(["stopBot", "stopAll"] as const)(
    "reconciles goal/policy/goalStatus immediately via fresh refresh without rolling bots backwards when SSE moves during %s",
    async (action) => {
      vi.useFakeTimers();
      const initialGoal = { id: "g-initial", summary: "Initial" } as unknown as ThreadBotsResponse["goal"];
      const freshGoal = { id: "g-reconciled", summary: "Reconciled" } as unknown as ThreadBotsResponse["goal"];
      const freshPolicy = { mode: "reconciled" } as unknown as ThreadBotsResponse["policy"];
      const freshStatus = { state: "stopped" } as unknown as ThreadBotsResponse["goal_status"];
      const readSpy = vi.spyOn(crew, "getThreadBots")
        .mockResolvedValueOnce({
          thread_id: "t-same",
          state: "active",
          bots: [bot("b-1", "executing")],
          goal: initialGoal,
        } as unknown as ThreadBotsResponse)
        .mockResolvedValueOnce({
          thread_id: "t-same",
          state: "dispatched",
          bots: [bot("b-2", "executing")],
          goal: freshGoal,
          policy: freshPolicy,
          goal_status: freshStatus,
        } as unknown as ThreadBotsResponse);

      let streamHandlers: ThreadChannelStreamHandlers | null = null;
      vi.spyOn(crew, "subscribeThreadChannel").mockImplementation((_threadId, handlers) => {
        streamHandlers = handlers;
        return () => undefined;
      });

      let resolveStop!: (value: ThreadBotsResponse) => void;
      const stopPromise = new Promise<ThreadBotsResponse>((resolve) => {
        resolveStop = resolve;
      });
      if (action === "stopBot") {
        vi.spyOn(crew, "stopThreadBot").mockReturnValue(stopPromise);
      } else {
        vi.spyOn(crew, "stopAllThreadBots").mockReturnValue(stopPromise);
      }

      const { result, unmount } = renderHook(() => useThreadCrewChannel("t-same", true));
      try {
        await act(async () => { await Promise.resolve(); });
        expect(result.current.bots.map((b) => b.bot_id)).toEqual(["b-1"]);
        expect(result.current.goal).toEqual(initialGoal);

        const pending = action === "stopBot"
          ? result.current.stopBot("b-1")
          : result.current.stopAll();

        // Newer SSE update + debounced onEvent arrive while stop is still in flight.
        const sseEvent = { thread_id: "t-same", state: "dispatched", bots: [bot("b-2", "executing")] } as never;
        act(() => {
          streamHandlers?.onUpdate?.(sseEvent, 3);
          streamHandlers?.onEvent?.(sseEvent, "update", 3);
        });
        expect(result.current.bots.map((b) => b.bot_id)).toEqual(["b-2"]);
        expect(result.current.channelState).toBe("dispatched");
        expect(readSpy).toHaveBeenCalledTimes(1);

        // Stop resolves: must NOT roll bots/state backwards AND must immediately refresh(true) without waiting 300ms.
        await act(async () => {
          resolveStop({
            thread_id: "t-same",
            state: "idle",
            bots: [bot("b-1", "retired")],
            goal: { id: "g-old" },
          } as unknown as ThreadBotsResponse);
          await pending;
          await Promise.resolve();
        });

        expect(readSpy).toHaveBeenCalledTimes(2);
        expect(readSpy).toHaveBeenLastCalledWith("t-same", expect.any(AbortSignal), true);
        expect(result.current.bots.map((b) => b.bot_id)).toEqual(["b-2"]);
        expect(result.current.channelState).toBe("dispatched");
        expect(result.current.goal).toEqual(freshGoal);
        expect(result.current.policy).toEqual(freshPolicy);
        expect(result.current.goalStatus).toEqual(freshStatus);

        // Pending 300ms timer was cancelled, so advancing past 300ms does not fire a duplicate refresh.
        await act(async () => { await vi.advanceTimersByTimeAsync(310); });
        expect(readSpy).toHaveBeenCalledTimes(2);
      } finally {
        unmount();
        vi.useRealTimers();
      }
    },
  );

  it("ignores stale stopBot response after switching A -> B -> A via channel generation fencing", async () => {
    const secondVisitGoal = { id: "g-a2", summary: "Second visit" } as unknown as ThreadBotsResponse["goal"];
    vi.spyOn(crew, "getThreadBots")
      .mockResolvedValueOnce({ thread_id: "t-a", state: "active", bots: [bot("b-a1", "executing")] } as unknown as ThreadBotsResponse)
      .mockResolvedValueOnce({ thread_id: "t-b", state: "idle", bots: [] } as unknown as ThreadBotsResponse)
      .mockResolvedValueOnce({ thread_id: "t-a", state: "dispatched", bots: [bot("b-a2", "executing")], goal: secondVisitGoal } as unknown as ThreadBotsResponse);
    vi.spyOn(crew, "subscribeThreadChannel").mockImplementation(() => () => undefined);

    let resolveStop!: (value: ThreadBotsResponse) => void;
    vi.spyOn(crew, "stopThreadBot").mockReturnValue(new Promise<ThreadBotsResponse>((resolve) => {
      resolveStop = resolve;
    }));

    const { result, rerender } = renderHook(({ threadId }) => useThreadCrewChannel(threadId, true), {
      initialProps: { threadId: "t-a" },
    });
    await waitFor(() => expect(result.current.bots.map((b) => b.bot_id)).toEqual(["b-a1"]));

    const pending = result.current.stopBot("b-a1");
    rerender({ threadId: "t-b" });
    rerender({ threadId: "t-a" });
    await waitFor(() => expect(result.current.bots.map((b) => b.bot_id)).toEqual(["b-a2"]));

    await act(async () => {
      resolveStop({ thread_id: "t-a", state: "idle", bots: [bot("b-a1", "retired")], goal: { id: "g-stale" } } as unknown as ThreadBotsResponse);
      await pending;
    });
    expect(result.current.bots.map((b) => b.bot_id)).toEqual(["b-a2"]);
    expect(result.current.channelState).toBe("dispatched");
    expect(result.current.goal).toEqual(secondVisitGoal);
  });

  it("revalidates an empty opening snapshot when the initial read carries policy", async () => {
    vi.useFakeTimers();
    const policy = { mode: "guarded" } as unknown as ThreadBotsResponse["policy"];
    const idleWithPolicy = { thread_id: "t-pol", state: "idle", bots: [], goal: null, policy } as unknown as ThreadBotsResponse;
    const event = { thread_id: "t-pol", state: "idle", bots: [], timestamp: "2026-12-15T00:00:00Z" };
    let resolveInitial!: (value: ThreadBotsResponse) => void;
    const readSpy = vi.spyOn(crew, "getThreadBots")
      .mockImplementationOnce(() => new Promise<ThreadBotsResponse>((resolve) => { resolveInitial = resolve; }))
      .mockResolvedValueOnce(idleWithPolicy);
    let stream!: ThreadChannelStreamHandlers;
    vi.spyOn(crew, "subscribeThreadChannel").mockImplementation((_, handlers) => {
      stream = handlers;
      return () => undefined;
    });

    const { result, unmount } = renderHook(() => useThreadCrewChannel("t-pol", true));
    try {
      act(() => {
        stream.onSnapshot?.(event as never, 1);
        stream.onEvent?.(event as never, "snapshot", 1);
      });
      await act(async () => {
        resolveInitial(idleWithPolicy);
        await Promise.resolve();
      });
      await act(async () => { await vi.advanceTimersByTimeAsync(310); });
      expect(readSpy).toHaveBeenCalledTimes(2);
      expect(result.current.policy).toEqual(policy);
    } finally {
      unmount();
      vi.useRealTimers();
    }
  });

  it.each([401, 403] as const)(
    "clears stale bots, channelState, and goalSnapshot when refresh fails with HTTP %d",
    async (status) => {
      const goal = { id: "g-auth", summary: "Protected" } as unknown as ThreadBotsResponse["goal"];
      const policy = { mode: "restricted" } as unknown as ThreadBotsResponse["policy"];
      const goalStatus = { state: "running" } as unknown as ThreadBotsResponse["goal_status"];
      const readSpy = vi.spyOn(crew, "getThreadBots")
        .mockResolvedValueOnce({
          thread_id: "t-auth",
          state: "active",
          bots: [bot("b-live", "executing")],
          goal,
          policy,
          goal_status: goalStatus,
        } as unknown as ThreadBotsResponse)
        .mockRejectedValueOnce(new ApiFailure(`http_${status}`, "Access denied.", status));
      vi.spyOn(crew, "subscribeThreadChannel").mockImplementation(() => () => undefined);

      const { result } = renderHook(() => useThreadCrewChannel("t-auth", true));
      await waitFor(() => expect(result.current.bots.map((b) => b.bot_id)).toEqual(["b-live"]));
      expect(result.current.channelState).toBe("active");
      expect(result.current.goal).toEqual(goal);
      expect(result.current.policy).toEqual(policy);
      expect(result.current.goalStatus).toEqual(goalStatus);

      act(() => {
        result.current.refresh();
      });
      await waitFor(() => expect(readSpy).toHaveBeenCalledTimes(2));
      await waitFor(() => expect(result.current.bots).toEqual([]));
      expect(result.current.channelState).toBe("idle");
      expect(result.current.goal).toBeNull();
      expect(result.current.policy).toBeNull();
      expect(result.current.goalStatus).toBeNull();
    },
  );

  it("preserves current bots and state when refresh fails with a transient 500 or network error", async () => {
    const goal = { id: "g-500", summary: "Transient" } as unknown as ThreadBotsResponse["goal"];
    const readSpy = vi.spyOn(crew, "getThreadBots")
      .mockResolvedValueOnce({
        thread_id: "t-500",
        state: "active",
        bots: [bot("b-live", "executing")],
        goal,
      } as unknown as ThreadBotsResponse)
      .mockRejectedValueOnce(new ApiFailure("http_500", "Server error.", 500))
      .mockRejectedValueOnce(new Error("offline"));
    vi.spyOn(crew, "subscribeThreadChannel").mockImplementation(() => () => undefined);

    const { result } = renderHook(() => useThreadCrewChannel("t-500", true));
    await waitFor(() => expect(result.current.bots.map((b) => b.bot_id)).toEqual(["b-live"]));

    await act(async () => {
      result.current.refresh();
      await Promise.resolve();
    });
    await waitFor(() => expect(readSpy).toHaveBeenCalledTimes(2));
    expect(result.current.bots.map((b) => b.bot_id)).toEqual(["b-live"]);
    expect(result.current.channelState).toBe("active");
    expect(result.current.goal).toEqual(goal);

    await act(async () => {
      result.current.refresh();
      await Promise.resolve();
    });
    await waitFor(() => expect(readSpy).toHaveBeenCalledTimes(3));
    expect(result.current.bots.map((b) => b.bot_id)).toEqual(["b-live"]);
    expect(result.current.channelState).toBe("active");
    expect(result.current.goal).toEqual(goal);
  });
});


it("shares only concurrent navigation reads, and isolates explicit refresh, abort and project changes", async () => {
  const previous = useConnection.getState().crewPreview;
  useConnection.setState({ crewPreview: true });
  const fetch = vi.spyOn(globalThis, "fetch").mockImplementation(async () => Response.json({ bots: [] }));
  try {
    const controller = new AbortController();
    const departed = crew.readCrewThreadBotsSafe("same", controller.signal);
    const remaining = crew.getThreadBots("same", undefined, false);
    controller.abort();
    await expect(departed).resolves.toEqual({ status: "unavailable" });
    await expect(remaining).resolves.toEqual({ bots: [] });
    expect(fetch).toHaveBeenCalledTimes(1);
    await Promise.all([crew.getThreadBots("same", undefined, false), crew.getThreadBots("same")]);
    expect(fetch).toHaveBeenCalledTimes(3);
    await Promise.all([
      crew.getProjectCrewProfile("a", undefined, false), crew.getProjectCrewProfile("a", undefined, false),
      crew.getProjectCrewProfile("b", undefined, false), crew.getProjectCrewProfile("a"),
    ]);
    expect(fetch).toHaveBeenCalledTimes(6);
  } finally {
    fetch.mockRestore();
    useConnection.setState({ crewPreview: previous });
  }
});

it("absorbs only an empty opening snapshot and revalidates updates and reconnects", async () => {
  vi.useFakeTimers();
  const idle = { thread_id: "t", state: "idle", bots: [] } as ThreadBotsResponse;
  const event = { ...idle, timestamp: "2026-12-15T00:00:00Z" };
  const read = vi.spyOn(crew, "getThreadBots").mockResolvedValue(idle);
  let stream!: ThreadChannelStreamHandlers;
  vi.spyOn(crew, "subscribeThreadChannel").mockImplementation((_, handlers) => {
    stream = handlers;
    return () => undefined;
  });
  const { unmount } = renderHook(() => useThreadCrewChannel("t", true));
  try {
    const snapshot = () => {
      stream.onSnapshot?.(event, 1);
      stream.onEvent?.(event, "snapshot", 1);
    };
    await act(async () => { snapshot(); await vi.advanceTimersByTimeAsync(310); });
    expect(read).toHaveBeenCalledTimes(1);
    await act(async () => {
      stream.onUpdate?.(event, 2);
      stream.onEvent?.(event, "update", 2);
      await vi.advanceTimersByTimeAsync(310);
    });
    expect(read).toHaveBeenCalledTimes(2);
    await act(async () => {
      stream.onReset?.();
      snapshot();
      await vi.advanceTimersByTimeAsync(310);
    });
    expect(read).toHaveBeenCalledTimes(3);
  } finally {
    unmount();
    vi.useRealTimers();
    vi.restoreAllMocks();
  }
});

it.each(["offline", "delayed", "goal", "changed", "gap", "intervening"])(
  "revalidates the initial channel when the opening read is %s", async (reason) => {
    vi.useFakeTimers();
    const idle = { thread_id: "t", state: "idle", bots: [] } as ThreadBotsResponse;
    const event = { ...idle, timestamp: "2026-12-15T00:00:00Z" };
    const read = vi.spyOn(crew, "getThreadBots").mockResolvedValue(idle);
    if (reason === "offline") read.mockRejectedValueOnce(new Error("offline"));
    if (reason === "goal") read.mockResolvedValueOnce({ ...idle, goal: { id: "g" } as ThreadBotsResponse["goal"] });
    if (reason === "changed") event.bots = [bot("one", "executing")];
    let stream!: ThreadChannelStreamHandlers;
    vi.spyOn(crew, "subscribeThreadChannel").mockImplementation((_, handlers) => {
      stream = handlers;
      return () => undefined;
    });
    const { unmount } = renderHook(() => useThreadCrewChannel("t", true));
    try {
      await act(async () => {
        if (reason === "delayed") await vi.advanceTimersByTimeAsync(301);
        if (reason === "gap") stream.onReset?.();
        stream.onSnapshot?.(event, 1);
        stream.onEvent?.(event, "snapshot", 1);
        if (reason === "intervening") {
          stream.onUpdate?.(event, 2);
          stream.onEvent?.(event, "update", 2);
        }
        await vi.advanceTimersByTimeAsync(310);
      });
      expect(read).toHaveBeenCalledTimes(2);
      expect(read).toHaveBeenLastCalledWith("t", expect.any(AbortSignal), true);
    } finally {
      unmount();
      vi.useRealTimers();
      vi.restoreAllMocks();
    }
  },
);

it("keeps its bots and one subscription when a kept screen hides and shows again", async () => {
  const liveBot = bot("b-live", "executing");
  const response = { thread_id: "t-keep", state: "dispatched", bots: [liveBot] } as ThreadBotsResponse;
  vi.spyOn(crew, "getThreadBots").mockResolvedValue(response);
  let subscriptions = 0;
  let activeSubscriptions = 0;
  vi.spyOn(crew, "subscribeThreadChannel").mockImplementation((_threadId, handlers) => {
    subscriptions += 1;
    activeSubscriptions += 1;
    handlers.onSnapshot?.(response as never, 1);
    return () => {
      activeSubscriptions -= 1;
    };
  });
  function Surface() {
    const channel = useThreadCrewChannel("t-keep", true);
    return <span>{channel.bots.length + ":" + channel.channelState}</span>;
  }
  function Host({ active }: { active: boolean }) {
    return (
      <div hidden={!active}>
        <Activity mode={active ? "visible" : "hidden"}>
          <Surface />
        </Activity>
      </div>
    );
  }

  const view = render(<Host active />);
  expect(await screen.findByText("1:dispatched")).toBeVisible();
  expect({ subscriptions, activeSubscriptions }).toEqual({ subscriptions: 1, activeSubscriptions: 1 });

  view.rerender(<Host active={false} />);
  expect(activeSubscriptions).toBe(0);
  expect(screen.getByText("1:dispatched").closest("[hidden]")).not.toBeNull();

  view.rerender(<Host active />);
  expect(await screen.findByText("1:dispatched")).toBeVisible();
  expect({ subscriptions, activeSubscriptions }).toEqual({ subscriptions: 2, activeSubscriptions: 1 });
  vi.restoreAllMocks();
});
