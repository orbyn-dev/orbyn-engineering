import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { dataChanged } from "../../../api/shell";
import type { HubSink } from "../../../api/streamHub";
import { followExplorer } from "./watch";

vi.mock("../../../api/shell", () => ({ dataChanged: vi.fn() }));

const followed: { topic: string; sink: HubSink; stop: ReturnType<typeof vi.fn> }[] = [];
vi.mock("../../../api/streamHub", () => ({
  followTopic: (topic: string, sink: HubSink) => {
    const stop = vi.fn();
    followed.push({ topic, sink, stop });
    return stop;
  },
}));

let focused = true;
let stop: (() => void) | undefined;
const pair = '[["p","wt-123"]]';
beforeEach(() => {
  vi.useFakeTimers();
  focused = true;
  vi.spyOn(document, "hasFocus").mockImplementation(() => focused);
  vi.mocked(dataChanged).mockClear();
});
afterEach(() => {
  stop?.();
  stop = undefined;
  followed.length = 0;
  vi.restoreAllMocks();
  vi.useRealTimers();
});

it("follows the explorer topic keyed by the worktrees and refreshes on each of its hints", () => {
  stop = followExplorer(pair);
  expect(followed.map((entry) => entry.topic)).toEqual([`explorer:${pair}`]);
  followed[0]?.sink.frames([{ type: "data_changed", what: "explorer:p" }, { type: "data_changed", what: "tree" }]);
  expect(dataChanged).toHaveBeenCalledTimes(1);
  expect(dataChanged).toHaveBeenCalledWith("explorer:p");
});

it("unfollows on blur, which releases the lease, and follows again on focus", () => {
  stop = followExplorer(pair);
  focused = false;
  window.dispatchEvent(new Event("blur"));
  expect(followed[0]?.stop).toHaveBeenCalledTimes(1);
  focused = true;
  window.dispatchEvent(new Event("focus"));
  expect(followed).toHaveLength(2);
});

it("follows again after a watch the service says is gone, backing off, and does not retry a refusal", async () => {
  stop = followExplorer(pair);
  followed[0]?.sink.closed("gone");
  expect(followed).toHaveLength(1);
  await vi.advanceTimersByTimeAsync(3000);
  expect(followed).toHaveLength(2);
  followed[1]?.sink.closed("refused");
  await vi.advanceTimersByTimeAsync(120_000);
  expect(followed).toHaveLength(2);
});

it("follows nothing when no worktree is unfolded", () => {
  stop = followExplorer("[]");
  expect(followed).toHaveLength(0);
});

it("retries with exponential backoff when closed as unavailable and resets on live", async () => {
  stop = followExplorer(pair);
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
});
