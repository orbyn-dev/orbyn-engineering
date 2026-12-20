import { act, render, renderHook, screen, waitFor } from "@testing-library/react";
import { Activity } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import type { ThreadBotsResponse } from "../../../generated/ThreadBotsResponse";
import { useConnection } from "../../../product/state/connection";
import * as crew from "../../crew";
import type { ThreadChannelStreamHandlers } from "../../crew/home/crewChannelApi";
import { useThreadCrewChannel } from "./useThreadCrewChannel";

function bot(id: string, state: DelegatedBotSummary["state"]): DelegatedBotSummary {
  return {
    bot_id: id,
    name: id,
    role: "worker",
    state,
    task_id: null,
    summary: null,
    worker_thread_id: null,
    pending_approvals: 0,
    updated_at: "2026-01-01T00:00:00Z",
  } as unknown as DelegatedBotSummary;
}

describe("useThreadCrewChannel sequenced SSE snapshot fencing", () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("keeps goal updated from HTTP getThreadBots while ignoring stale bots/state after SSE snapshot and drops stale SSE updates", async () => {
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

    // Slow HTTP response still populates goalSnapshot while its stale bots/state are ignored.
    const goal = { id: "g-1", summary: "Ship recovery" } as unknown as ThreadBotsResponse["goal"];
    await act(async () => {
      resolveHttp({
        thread_id: "t-crew-seq",
        state: "idle",
        bots: [bot("b-stale", "dormant")],
        goal,
      } as unknown as ThreadBotsResponse);
    });
    expect(result.current.goal).toEqual(goal);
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
