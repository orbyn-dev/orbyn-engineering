import { act, renderHook, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import { MOCK_CREW } from "../../../../../mock/flow";
import { installMockFetch } from "../../../../test-support";
import { useFlowTasks } from "./useFlow";

let mock: MockApi;
beforeEach(() => {
  mock = installMockFetch();
});

const nextPages = () => vi.mocked(fetch).mock.calls.filter(([url]) => String(url).includes("offset=50"));

describe("useFlowTasks, the next page", () => {
  it("sends one read when showMore is called twice before the first answer, whatever a button does", async () => {
    mock.reset("crew-flow-many");
    const real = vi.mocked(fetch).getMockImplementation()!;
    let release!: () => void;
    const gate = new Promise<void>((resolve) => { release = resolve; });
    vi.mocked(fetch).mockImplementation(async (input, init) => {
      if (String(input).includes("offset=50")) await gate;
      return real(input, init);
    });
    const { result } = renderHook(() => useFlowTasks({ crew: MOCK_CREW, filter: "all", q: "", engine: null }));
    await waitFor(() => expect(result.current.rows).toHaveLength(50));
    // Two calls in one turn: no render separates them, so only the hook's own guard can stop the second.
    await act(async () => {
      void result.current.showMore();
      void result.current.showMore();
    });
    release();
    await waitFor(() => expect(result.current.rows).toHaveLength(60));
    expect(nextPages()).toHaveLength(1);
  });

  it("drops in-flight busy/failure state and allows showMore when query changes mid-fetch", async () => {
    mock.reset("crew-flow-many");
    const real = vi.mocked(fetch).getMockImplementation()!;
    let failFirst!: (error: Error) => void;
    const firstGate = new Promise<never>((_, reject) => { failFirst = reject; });
    vi.mocked(fetch).mockImplementation(async (input, init) => {
      const url = String(input);
      if (url.includes("offset=50") && !url.includes("q=second")) return firstGate;
      return real(input, init);
    });
    const { result, rerender } = renderHook(
      ({ q }) => useFlowTasks({ crew: MOCK_CREW, filter: "all", q, engine: null }),
      { initialProps: { q: "" } },
    );
    await waitFor(() => expect(result.current.rows).toHaveLength(50));

    let firstMore!: Promise<void>;
    act(() => { firstMore = result.current.showMore(); });
    expect(result.current.busy).toBe(true);

    // Switch query while first showMore is still in flight.
    rerender({ q: "second" });
    expect(result.current.busy).toBe(false);
    expect(result.current.failure).toBeNull();

    // Old request rejecting must not leak failure onto the new query.
    await act(async () => {
      failFirst(new TypeError("network down"));
      await firstMore;
    });
    expect(result.current.failure).toBeNull();
    expect(result.current.busy).toBe(false);
  });
});
