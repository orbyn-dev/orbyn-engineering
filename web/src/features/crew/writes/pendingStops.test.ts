import { act, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  PENDING_STOPS_CHANNEL,
  REMOTE_STOP_TTL_MS,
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

  it("propagates pending stops across sibling windows via BroadcastChannel without duplicate requests", async () => {
    const origBC = globalThis.BroadcastChannel;
    const channels: FakeBroadcastChannel[] = [];
    class FakeBroadcastChannel {
      readonly name: string;
      onmessage: ((event: MessageEvent) => void) | null = null;
      closed = false;
      constructor(name: string) {
        this.name = name;
        channels.push(this);
      }
      postMessage(data: unknown) {
        if (this.closed) return;
        for (const peer of channels) {
          if (peer !== this && !peer.closed && peer.name === this.name) {
            peer.onmessage?.({ data } as MessageEvent);
          }
        }
      }
      close() {
        this.closed = true;
      }
    }
    globalThis.BroadcastChannel = FakeBroadcastChannel as unknown as typeof BroadcastChannel;

    try {
      const sibling = new FakeBroadcastChannel(PENDING_STOPS_CHANNEL);
      const received: unknown[] = [];
      sibling.onmessage = (event) => received.push(event.data);

      const key = botStopKey("t-sync", "bot-1");
      const { result } = renderHook(() => usePendingStop(key));
      expect(result.current).toBe(false);

      // Sibling window initiates a stop -> local window immediately marks pending and blocks duplicates.
      act(() => sibling.postMessage({ type: "start", key }));
      expect(isPending(key)).toBe(true);
      expect(result.current).toBe(true);
      const duplicateFn = vi.fn(() => Promise.resolve());
      expect(runPendingStop(key, duplicateFn)).toBe(false);
      expect(duplicateFn).not.toHaveBeenCalled();

      // Sibling window finishes -> local window clears pending state.
      act(() => sibling.postMessage({ type: "end", key }));
      expect(isPending(key)).toBe(false);
      expect(result.current).toBe(false);

      // Local window runs a stop -> broadcasts start and end to sibling window.
      let resolveLocal!: () => void;
      let run!: Promise<void> | false;
      act(() => {
        run = runPendingStop(key, () => new Promise<void>((res) => { resolveLocal = res; }));
      });
      expect(received).toEqual([{ type: "start", key }]);
      await act(async () => {
        resolveLocal();
        await run;
      });
      expect(received).toEqual([
        { type: "start", key },
        { type: "end", key },
      ]);
    } finally {
      resetPendingStopsForTests();
      if (origBC) globalThis.BroadcastChannel = origBC;
      else delete (globalThis as { BroadcastChannel?: unknown }).BroadcastChannel;
    }
  });

  it("auto-expires remote locks after REMOTE_STOP_TTL_MS, never clears active local stops on remote end, and broadcasts end on pagehide", async () => {
    vi.useFakeTimers();
    const origBC = globalThis.BroadcastChannel;
    const channels: FakeBroadcastChannel[] = [];
    class FakeBroadcastChannel {
      readonly name: string;
      onmessage: ((event: MessageEvent) => void) | null = null;
      closed = false;
      constructor(name: string) {
        this.name = name;
        channels.push(this);
      }
      postMessage(data: unknown) {
        if (this.closed) return;
        for (const peer of channels) {
          if (peer !== this && !peer.closed && peer.name === this.name) {
            peer.onmessage?.({ data } as MessageEvent);
          }
        }
      }
      close() {
        this.closed = true;
      }
    }
    globalThis.BroadcastChannel = FakeBroadcastChannel as unknown as typeof BroadcastChannel;

    try {
      const sibling = new FakeBroadcastChannel(PENDING_STOPS_CHANNEL);
      const received: unknown[] = [];
      sibling.onmessage = (event) => received.push(event.data);

      const remoteKey = botStopKey("t-ttl", "bot-remote");
      const { result } = renderHook(() => usePendingStop(remoteKey));
      act(() => sibling.postMessage({ type: "start", key: remoteKey }));
      expect(result.current).toBe(true);

      act(() => vi.advanceTimersByTime(REMOTE_STOP_TTL_MS - 1));
      expect(result.current).toBe(true);

      act(() => vi.advanceTimersByTime(1));
      expect(result.current).toBe(false);
      expect(isPending(remoteKey)).toBe(false);

      // Remote "end" must never clear an active local stop.
      const localKey = botStopKey("t-ttl", "bot-local");
      let resolveLocal!: () => void;
      let run!: Promise<void> | false;
      act(() => {
        run = runPendingStop(localKey, () => new Promise<void>((res) => { resolveLocal = res; }));
      });
      expect(isPending(localKey)).toBe(true);
      act(() => sibling.postMessage({ type: "end", key: localKey }));
      expect(isPending(localKey)).toBe(true);

      // Window pagehide broadcasts "end" for active local stops.
      window.dispatchEvent(new Event("pagehide"));
      expect(received).toContainEqual({ type: "end", key: localKey });

      await act(async () => {
        resolveLocal();
        await run;
      });
      expect(isPending(localKey)).toBe(false);
    } finally {
      resetPendingStopsForTests();
      vi.useRealTimers();
      if (origBC) globalThis.BroadcastChannel = origBC;
      else delete (globalThis as { BroadcastChannel?: unknown }).BroadcastChannel;
    }
  });
});
