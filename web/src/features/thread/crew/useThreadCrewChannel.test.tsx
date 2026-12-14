import { act, renderHook, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import type { ThreadBotsResponse } from "../../../generated/ThreadBotsResponse";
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
