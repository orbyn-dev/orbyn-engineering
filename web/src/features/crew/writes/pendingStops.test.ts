import { act, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  botAllStopKey,
  botStopKey,
  goalStopKey,
  isPending,
  jobStopKey,
  resetPendingStopsForTests,
  runPendingStop,
  subscribePendingStops,
  usePendingStop,
} from "./pendingStops";

afterEach(() => resetPendingStopsForTests());

describe("pendingStops store", () => {
  it("uses delimiter-safe scoped keys and isolates threads", () => {
    expect(botStopKey("a:b", "c")).not.toBe(botStopKey("a", "b:c"));
    expect(jobStopKey("t1", "j1")).not.toBe(jobStopKey("t2", "j1"));
    expect(botAllStopKey("t1")).not.toBe(goalStopKey("t1"));
  });

  it("blocks duplicate runs and releases on resolve, reject, sync throw, and throwing subscriber", async () => {
    let resolve!: () => void;
    const fn = vi.fn(() => new Promise<void>((res) => { resolve = res; }));
    const key = botStopKey("t1", "build");
    const { result } = renderHook(() => usePendingStop(key));
    expect(result.current).toBe(false);

    let first!: Promise<void> | false;
    act(() => { first = runPendingStop(key, fn); });
    expect(first).not.toBe(false);
    expect(isPending(key)).toBe(true);
    expect(result.current).toBe(true);
    expect(runPendingStop(key, fn)).toBe(false);
    expect(fn).toHaveBeenCalledTimes(1);

    await act(async () => { resolve(); await first; });
    expect(isPending(key)).toBe(false);
    expect(result.current).toBe(false);

    await act(async () => {
      await expect(runPendingStop(key, () => Promise.reject(new Error("boom")))).rejects.toThrow("boom");
    });
    expect(isPending(key)).toBe(false);

    await act(async () => {
      await expect(runPendingStop(key, () => { throw new Error("sync"); })).rejects.toThrow("sync");
    });
    expect(isPending(key)).toBe(false);

    const unsub = subscribePendingStops(() => { throw new Error("bad subscriber"); });
    try {
      await act(async () => {
        await expect(runPendingStop(key, () => Promise.resolve())).rejects.toThrow("bad subscriber");
      });
      expect(isPending(key)).toBe(false);
    } finally {
      unsub();
    }
  });
});
