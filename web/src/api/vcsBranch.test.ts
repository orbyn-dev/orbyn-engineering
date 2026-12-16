// @vitest-environment node
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { VcsBranch } from "../generated/VcsBranch";
import type { HubSink } from "./streamHub";
import { followVcsBranch } from "./vcsBranch";

const followed: { topic: string; sink: HubSink; legacy: () => () => void; stop: ReturnType<typeof vi.fn> }[] = [];
vi.mock("./streamHub", () => ({
  followTopic: (topic: string, sink: HubSink, legacy: () => () => void) => {
    const stop = vi.fn();
    followed.push({ topic, sink, legacy, stop });
    return stop;
  },
}));

const branch = (extra: Partial<VcsBranch> = {}): VcsBranch => ({ project_id: "p", worktree_id: "w", branch: "main", detached: false, head: "abc1234", upstream: null, ahead: 0, behind: 0, ...extra });

beforeEach(() => vi.useFakeTimers());
afterEach(() => {
  followed.length = 0;
  vi.useRealTimers();
});

it("vcs-branch-live: follows one topic keyed by the worktrees and hands each branch frame on", () => {
  const seen: VcsBranch[] = [];
  const stop = followVcsBranch([["p", "w"], ["p", "w2"]], (next) => seen.push(next));
  expect(followed.map((entry) => entry.topic)).toEqual(['vcs-branch:[["p","w"],["p","w2"]]']);
  followed[0]?.sink.frames([branch(), { nonsense: true }, branch({ branch: null, detached: true, head: "f00d" })]);
  expect(seen.map((next) => [next.branch, next.detached])).toEqual([["main", false], [null, true]]);
  stop();
  expect(followed[0]?.stop).toHaveBeenCalledTimes(1);
});

it("vcs-branch-live: a service with no shared stream follows nothing, and no worktree follows nothing", () => {
  followVcsBranch([["p", "w"]], () => undefined);
  expect(followed[0]?.legacy()()).toBeUndefined();
  followVcsBranch([], () => undefined);
  expect(followed).toHaveLength(1);
});

it("vcs-branch-live: follows again after a watch the service says is gone, backing off, and never retries a refusal or a stopped follow", async () => {
  const stop = followVcsBranch([["p", "w"]], () => undefined);
  followed[0]?.sink.closed("gone");
  expect(followed).toHaveLength(1);
  await vi.advanceTimersByTimeAsync(3000);
  expect(followed).toHaveLength(2);
  followed[1]?.sink.closed("gone");
  await vi.advanceTimersByTimeAsync(3000);
  expect(followed).toHaveLength(2);
  await vi.advanceTimersByTimeAsync(3000);
  expect(followed).toHaveLength(3);
  followed[2]?.sink.closed("refused");
  await vi.advanceTimersByTimeAsync(120_000);
  expect(followed).toHaveLength(3);
  stop();
  const second = followVcsBranch([["p", "w"]], () => undefined);
  followed[3]?.sink.closed("gone");
  second();
  await vi.advanceTimersByTimeAsync(120_000);
  expect(followed).toHaveLength(4);
});

it("vcs-branch-live: retries on unavailable with exponential backoff and resets on live", async () => {
  const stop = followVcsBranch([["p", "w"]], () => undefined);
  followed[0]?.sink.closed("unavailable");
  expect(followed).toHaveLength(1);
  await vi.advanceTimersByTimeAsync(3000);
  expect(followed).toHaveLength(2);
  followed[1]?.sink.closed("unavailable");
  await vi.advanceTimersByTimeAsync(5999);
  expect(followed).toHaveLength(2);
  await vi.advanceTimersByTimeAsync(1);
  expect(followed).toHaveLength(3);
  followed[2]?.sink.status("live");
  followed[2]?.sink.closed("unavailable");
  await vi.advanceTimersByTimeAsync(3000);
  expect(followed).toHaveLength(4);
  stop();
});
