import { describe, expect, it, vi } from "vitest";
import type { HubSink } from "./streamHub";

const mockFollow = vi.hoisted(() => vi.fn());
vi.mock("./streamHub", () => ({ followTopic: mockFollow }));

import { followShell } from "./shell";

describe("auxiliary shell compatibility", () => {
  it("falls back to the old shared topic when the auxiliary topic is refused", () => {
    mockFollow.mockReset();
    const stops = [vi.fn(), vi.fn()];
    mockFollow.mockReturnValueOnce(stops[0]).mockReturnValueOnce(stops[1]);
    const stop = followShell(() => undefined, true);
    expect(mockFollow.mock.calls[0]?.[0]).toBe("shell-auxiliary");
    const sink = mockFollow.mock.calls[0]?.[1] as HubSink;
    sink.closed("refused");
    expect(mockFollow.mock.calls[1]?.[0]).toBe("shell");
    stop();
    expect(stops[0]).toHaveBeenCalledOnce();
    expect(stops[1]).toHaveBeenCalledOnce();
  });
});
