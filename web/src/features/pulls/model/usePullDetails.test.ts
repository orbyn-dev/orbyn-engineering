import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { pullsApi } from "../../../api/pulls";
import type { PullRowEntry } from "./pullModel";
import { usePullDetails } from "./usePullDetails";

const row = (number: number): PullRowEntry => ({
  project_id: "p",
  pull: {
    number, title: `Pull ${number}`, url: `https://github.com/o/r/pull/${number}`, state: "open", draft: false,
    labels: [], head: `feat/${number}`, base: "main", author: "riley", updated_at: null, review_state: null, checks_state: null,
  },
});

const flush = () => act(async () => { await Promise.resolve(); await Promise.resolve(); });

beforeEach(() => { vi.useFakeTimers(); });
afterEach(() => { vi.useRealTimers(); vi.restoreAllMocks(); });

describe("usePullDetails rate-limit timing and persistence", () => {
  it("applies a recheck backoff floor when resume_at is already past or imminent", async () => {
    const details = vi.spyOn(pullsApi, "details").mockResolvedValue({
      details: [],
      paused: ["requested_reviewers"],
      resume_at: new Date(Date.now() - 1_000).toISOString(),
    });
    const { result } = renderHook(({ entries }) => usePullDetails(entries), { initialProps: { entries: [row(1)] } });
    await flush();
    expect(details).toHaveBeenCalledTimes(1);
    expect(result.current.paused).toEqual(["requested_reviewers"]);
    expect(result.current.stillLimited).toBe(false);

    // Must not recheck within < 500 ms (or < 2 s floor).
    await act(async () => { await vi.advanceTimersByTimeAsync(1_500); });
    expect(details).toHaveBeenCalledTimes(1);

    await act(async () => { await vi.advanceTimersByTimeAsync(1_100); });
    expect(details).toHaveBeenCalledTimes(2);
    expect(result.current.stillLimited).toBe(true);
  });

  it("preserves paused and stillLimited across subsequent list refreshes until the limit clears", async () => {
    const details = vi.spyOn(pullsApi, "details").mockImplementation(async () => ({
      details: [],
      paused: ["requested_reviewers"],
      resume_at: new Date(Date.now() + 2_000).toISOString(),
    }));
    const { result, rerender } = renderHook(({ entries }) => usePullDetails(entries), { initialProps: { entries: [row(1)] } });
    await flush();
    expect(result.current.stillLimited).toBe(false);

    // Timed recheck flips stillLimited to true.
    await act(async () => { await vi.advanceTimersByTimeAsync(2_600); });
    expect(result.current.stillLimited).toBe(true);

    // A background refresh (new entries reference) within 450 ms must not blank paused or demote stillLimited.
    let resolveRefresh!: (value: { details: []; paused: string[]; resume_at?: string }) => void;
    details.mockImplementationOnce(() => new Promise((resolve) => { resolveRefresh = resolve; }));
    rerender({ entries: [row(1)] });
    expect(result.current.paused).toEqual(["requested_reviewers"]);
    expect(result.current.stillLimited).toBe(true);

    await act(async () => { resolveRefresh({ details: [], paused: ["requested_reviewers"], resume_at: new Date(Date.now() + 5_000).toISOString() }); });
    expect(result.current.stillLimited).toBe(true);

    // Once the forge answers without paused fields, stillLimited clears.
    details.mockResolvedValueOnce({ details: [{ project_id: "p", number: 1, requested_reviewers: [] }], paused: [] });
    rerender({ entries: [row(1)] });
    await flush();
    expect(result.current.paused).toEqual([]);
    expect(result.current.stillLimited).toBe(false);
    expect(result.current.nextCheckAt).toBeNull();
  });

  it("clears stale rate-limit state and refs when entries becomes empty", async () => {
    vi.spyOn(pullsApi, "details").mockResolvedValue({
      details: [],
      paused: ["requested_reviewers"],
      resume_at: new Date(Date.now() + 2_000).toISOString(),
    });
    const { result, rerender } = renderHook(({ entries }) => usePullDetails(entries), { initialProps: { entries: [row(1)] } });
    await flush();
    await act(async () => { await vi.advanceTimersByTimeAsync(2_600); });
    expect(result.current.stillLimited).toBe(true);

    rerender({ entries: [] });
    expect(result.current.status).toBe("idle");
    expect(result.current.paused).toEqual([]);
    expect(result.current.stillLimited).toBe(false);
    expect(result.current.nextCheckAt).toBeNull();

    rerender({ entries: [row(2)] });
    await flush();
    expect(result.current.stillLimited).toBe(false);
  });
});
