import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import { useConnection } from "../../../../product/state/connection";
import { installMockFetch } from "../../../../test-support";
import { HELD_REFRESH_MS, useHeldCommands } from "../../autopilot/approvals/held";
import { NEEDS_REFRESH_MS, useNeedsYou } from "../useNeedsYou";
import {
  fetchHeld,
  HELD_CACHE_TTL_MS,
  invalidateHeldCache,
  resetPollCoordinator,
  startVisibilityPoll,
} from "./coordinator";

let mock: MockApi;

function setVisibility(state: DocumentVisibilityState): void {
  Object.defineProperty(document, "visibilityState", {
    configurable: true,
    get: () => state,
  });
}

const flush = () =>
  act(async () => {
    for (let step = 0; step < 8; step += 1) await Promise.resolve();
  });

const callsMatching = (part: string) =>
  vi.mocked(fetch).mock.calls.filter(([url]) => String(url).includes(part));

beforeEach(() => {
  vi.useFakeTimers();
  resetPollCoordinator();
  setVisibility("visible");
  mock = installMockFetch();
  mock.reset("crew-held-account");
  useConnection.setState({ remote: false, crewPreview: true });
});

afterEach(() => {
  resetPollCoordinator();
  setVisibility("visible");
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe("startVisibilityPoll", () => {
  it("pauses ticks while hidden, fires one coalesced tick on visibilitychange, and cleans up on stop", async () => {
    const onTick = vi.fn();
    const stop = startVisibilityPoll(1_000, onTick);

    await vi.advanceTimersByTimeAsync(1_000);
    expect(onTick).toHaveBeenCalledTimes(1);

    setVisibility("hidden");
    document.dispatchEvent(new Event("visibilitychange"));

    await vi.advanceTimersByTimeAsync(5_000);
    expect(onTick).toHaveBeenCalledTimes(1);

    // Returning to visible triggers one coalesced refresh immediately and resumes the interval.
    setVisibility("visible");
    document.dispatchEvent(new Event("visibilitychange"));
    expect(onTick).toHaveBeenCalledTimes(2);

    // Duplicate visible events without hiding again do not double-trigger.
    document.dispatchEvent(new Event("visibilitychange"));
    expect(onTick).toHaveBeenCalledTimes(2);

    await vi.advanceTimersByTimeAsync(1_000);
    expect(onTick).toHaveBeenCalledTimes(3);

    // Cleanup removes both timer and visibilitychange listener.
    stop();
    setVisibility("hidden");
    document.dispatchEvent(new Event("visibilitychange"));
    setVisibility("visible");
    document.dispatchEvent(new Event("visibilitychange"));
    await vi.advanceTimersByTimeAsync(5_000);
    expect(onTick).toHaveBeenCalledTimes(3);
  });

  it("guards against overlapping ticks while a previous async refresh is still in flight", async () => {
    let release!: () => void;
    const onTick = vi.fn(
      () =>
        new Promise<void>((resolve) => {
          release = resolve;
        }),
    );
    const stop = startVisibilityPoll(1_000, onTick);

    await vi.advanceTimersByTimeAsync(1_000);
    expect(onTick).toHaveBeenCalledTimes(1);

    // Next intervals while the first promise is pending must not overlap.
    await vi.advanceTimersByTimeAsync(3_000);
    expect(onTick).toHaveBeenCalledTimes(1);

    release();
    await Promise.resolve();
    await Promise.resolve();

    await vi.advanceTimersByTimeAsync(1_000);
    expect(onTick).toHaveBeenCalledTimes(2);
    stop();
  });
});

describe("held-command deduplication and visibility-aware polling", () => {
  it("deduplicates concurrent and TTL-window crewApi.held calls between useNeedsYou and useHeldCommands", async () => {
    const needsHook = renderHook(() => useNeedsYou(null));
    const heldHook = renderHook(() => useHeldCommands(() => undefined));
    await flush();

    // Both hooks mounted together share a single GET /api/crew/approvals/held call.
    expect(callsMatching("/api/crew/approvals/held")).toHaveLength(1);

    // Advancing one HELD_REFRESH_MS tick fires only ONE shared held request, not two.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(HELD_REFRESH_MS);
    });
    await flush();
    expect(callsMatching("/api/crew/approvals/held")).toHaveLength(2);

    // Hiding the tab pauses polling for both hooks.
    act(() => {
      setVisibility("hidden");
      document.dispatchEvent(new Event("visibilitychange"));
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(NEEDS_REFRESH_MS * 2);
    });
    await flush();
    expect(callsMatching("/api/crew/approvals/held")).toHaveLength(2);

    // Returning to visible triggers a single coalesced held read across both hooks.
    act(() => {
      setVisibility("visible");
      document.dispatchEvent(new Event("visibilitychange"));
    });
    await flush();
    expect(callsMatching("/api/crew/approvals/held")).toHaveLength(3);

    needsHook.unmount();
    heldHook.unmount();
  });

  it("isolates per-caller AbortSignal so one caller aborting does not cancel another shared caller", async () => {
    let release!: () => void;
    const real = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementation(async (input, init) => {
      if (String(input).includes("/api/crew/approvals/held")) {
        await new Promise<void>((resolve) => {
          release = resolve;
        });
      }
      return real(input, init);
    });

    const abortA = new AbortController();
    const abortB = new AbortController();
    const callA = fetchHeld(abortA.signal);
    const callB = fetchHeld(abortB.signal);
    await flush();
    expect(callsMatching("/api/crew/approvals/held")).toHaveLength(1);

    abortA.abort();
    await expect(callA).rejects.toMatchObject({ name: "AbortError" });

    release();
    const resultB = await callB;
    expect(resultB.items.length).toBeGreaterThan(0);

    // Cached snapshot is reused within TTL and bypassed after explicit invalidation.
    await fetchHeld();
    expect(callsMatching("/api/crew/approvals/held")).toHaveLength(1);

    invalidateHeldCache();
    const freshCall = fetchHeld();
    await flush();
    release();
    await freshCall;
    expect(callsMatching("/api/crew/approvals/held")).toHaveLength(2);

    // After TTL expires, a new request is issued.
    await vi.advanceTimersByTimeAsync(HELD_CACHE_TTL_MS + 10);
    const expiredCall = fetchHeld();
    await flush();
    release();
    await expiredCall;
    expect(callsMatching("/api/crew/approvals/held")).toHaveLength(3);
  });

  it("starts a fresh request when a follow-up fetch runs synchronously after the sole caller aborts", async () => {
    const releases: Array<() => void> = [];
    const real = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementation(async (input, init) => {
      if (String(input).includes("/api/crew/approvals/held")) {
        await new Promise<void>((resolve, reject) => {
          releases.push(resolve);
          init?.signal?.addEventListener("abort", () => reject(new DOMException("Aborted", "AbortError")), { once: true });
        });
      }
      return real(input, init);
    });

    const soleAbort = new AbortController();
    const first = fetchHeld(soleAbort.signal);
    await flush();
    expect(callsMatching("/api/crew/approvals/held")).toHaveLength(1);

    // Abort sole caller and immediately issue a synchronous follow-up fetch on the same tick.
    soleAbort.abort();
    const second = fetchHeld();
    await expect(first).rejects.toMatchObject({ name: "AbortError" });
    await flush();
    expect(callsMatching("/api/crew/approvals/held")).toHaveLength(2);

    releases.at(-1)?.();
    const result = await second;
    expect(result.items.length).toBeGreaterThan(0);
  });

  it("prevents overlapping refresh cycles in useNeedsYou while a slow tick is still in flight", async () => {
    const hook = renderHook(() => useNeedsYou(null));
    await flush();

    const initialStopsCalls = callsMatching("/api/crew/stops").length;
    expect(initialStopsCalls).toBe(1);

    // Hold the next /api/crew/stops request open across two NEEDS_REFRESH_MS intervals.
    let releaseSlow!: () => void;
    const real = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementation(async (input, init) => {
      if (String(input).includes("/api/crew/stops")) {
        await new Promise<void>((resolve) => {
          releaseSlow = resolve;
        });
      }
      return real(input, init);
    });

    await act(async () => {
      await vi.advanceTimersByTimeAsync(NEEDS_REFRESH_MS);
    });
    expect(callsMatching("/api/crew/stops")).toHaveLength(2);

    // Second interval while first refresh cycle is still pending must not start a third cycle.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(NEEDS_REFRESH_MS);
    });
    expect(callsMatching("/api/crew/stops")).toHaveLength(2);

    releaseSlow();
    await flush();

    // Next interval after settling runs normally.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(NEEDS_REFRESH_MS);
    });
    expect(callsMatching("/api/crew/stops")).toHaveLength(3);

    releaseSlow();
    await flush();
    hook.unmount();
  });
});
