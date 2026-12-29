import { act, render } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import * as sse from "../../api/sse";
import * as streamHub from "../../api/streamHub";
import type { WireThreadEvent } from "../../api/types";
import { emptyLog } from "../timeline/projection";
import { MAX_CACHED_THREADS, coolAllThreads, useThreadLogs, useThreadStream, warmThread } from "./threadLogs";

afterEach(() => {
  coolAllThreads();
  vi.useRealTimers();
  vi.restoreAllMocks();
  useThreadLogs.setState(useThreadLogs.getInitialState(), true);
});

function Probe({ threadId, activeRunId }: { threadId: string; activeRunId?: string | null }) {
  useThreadStream(threadId, activeRunId);
  return null;
}

describe("useThreadStream catch-up reconciliation (#3222)", () => {
  it("requests a single catch-up resubscribe when activeRunId becomes null while an open run remains in log.runs", () => {
    vi.spyOn(sse, "followThread").mockImplementation(() => () => undefined);
    const resubscribe = vi.spyOn(streamHub, "resubscribeTopic").mockImplementation(() => undefined);

    useThreadLogs.setState({
      streams: { t1: { status: "live", failure: null } },
      logs: {
        t1: {
          ...emptyLog,
          lastSeq: 3934,
          runs: { r1: { startedAt: "2026-12-11T08:00:00Z", endedAt: null, outcome: null } },
        },
      },
    });

    // While the run is still active on the server, no catch-up resubscribe fires.
    const view = render(<Probe threadId="t1" activeRunId="r1" />);
    expect(resubscribe).not.toHaveBeenCalled();

    // Once active_run becomes null on the server while log.runs.r1.endedAt is still null, trigger catch-up once.
    view.rerender(<Probe threadId="t1" activeRunId={null} />);
    expect(resubscribe).toHaveBeenCalledTimes(1);
    expect(resubscribe).toHaveBeenCalledWith("thread:t1");

    // Re-rendering in the same state does not loop.
    view.rerender(<Probe threadId="t1" activeRunId={null} />);
    expect(resubscribe).toHaveBeenCalledTimes(1);
  });

  it("does not re-subscribe on every streamed chunk during idle reconciliation", () => {
    vi.useFakeTimers();
    vi.spyOn(sse, "followThread").mockImplementation(() => () => undefined);
    const retry = vi.spyOn(streamHub, "resubscribeTopic").mockImplementation(() => undefined);
    const open = { startedAt: "2026-12-11T08:00:00Z", endedAt: null, outcome: null };
    const tick = (lastSeq: number, runId = "r1") => useThreadLogs.setState({
      streams: { t1: { status: "live", failure: null } },
      logs: { t1: { ...emptyLog, lastSeq, runs: { [runId]: open } } },
    });
    tick(10);
    render(<Probe threadId="t1" activeRunId={null} />);
    act(() => tick(11));
    act(() => tick(12));
    expect(retry).toHaveBeenCalledTimes(1);
    for (const status of ["reconnecting", "failed"] as const) {
      const previous = retry.mock.calls.length;
      act(() => useThreadLogs.getState().setStream("t1", status));
      expect(retry).toHaveBeenCalledTimes(previous);
      act(() => useThreadLogs.getState().setStream("t1", "live"));
      expect(retry).toHaveBeenCalledTimes(previous + 1);
    }
    act(() => tick(13, "r2"));
    act(() => vi.advanceTimersByTime(200));
    expect(retry).toHaveBeenCalledTimes(4);
  });

  it("lets historical runs finish replaying without restarting the subscription for each run", () => {
    vi.useFakeTimers();
    vi.spyOn(sse, "followThread").mockImplementation(() => () => undefined);
    const retry = vi.spyOn(streamHub, "resubscribeTopic").mockImplementation(() => undefined);
    const tick = (seq: number, id: string, ended = false) => {
      const startedAt = "2026-12-11T08:00:00Z";
      const run = { startedAt, endedAt: ended ? startedAt : null, outcome: null };
      act(() => useThreadLogs.setState({
        streams: { t1: { status: "live", failure: null } },
        logs: { t1: { ...emptyLog, lastSeq: seq, runs: { [id]: run } } },
      }));
    };
    tick(1, "first");
    const view = render(<Probe threadId="t1" activeRunId={null} />);
    expect(retry).toHaveBeenCalledTimes(1);
    for (let i = 1; i <= 30; i++) {
      tick(i * 2, "history" + i);
      act(() => vi.advanceTimersByTime(16));
      tick(i * 2 + 1, "history" + i, true);
    }
    act(() => vi.advanceTimersByTime(500));
    expect(retry).toHaveBeenCalledTimes(1);
    tick(62, "unfinished");
    act(() => vi.advanceTimersByTime(500));
    expect(retry).toHaveBeenCalledTimes(2);
    tick(63, "leaving");
    view.unmount();
    act(() => vi.advanceTimersByTime(500));
    expect(retry).toHaveBeenCalledTimes(2);
  });

  it("does not resubscribe when all runs in log.runs already have endedAt", () => {
    vi.spyOn(sse, "followThread").mockImplementation(() => () => undefined);
    const resubscribe = vi.spyOn(streamHub, "resubscribeTopic").mockImplementation(() => undefined);

    useThreadLogs.setState({
      streams: { t1: { status: "live", failure: null } },
      logs: {
        t1: {
          ...emptyLog,
          lastSeq: 3988,
          runs: { r1: { startedAt: "2026-12-11T08:00:00Z", endedAt: "2026-12-11T08:05:27Z", outcome: "success" } },
        },
      },
    });

    render(<Probe threadId="t1" activeRunId={null} />);
    expect(resubscribe).not.toHaveBeenCalled();
  });
});

function msgEvent(threadId: string, seq: number, text: string): WireThreadEvent[] {
  return [
    {
      seq,
      thread_id: threadId,
      run_id: "r1",
      ts: "2026-12-15T00:00:00Z",
      event: { type: "TEXT_MESSAGE_START", messageId: "m1", role: "assistant" },
    },
    {
      seq: seq + 1,
      thread_id: threadId,
      run_id: "r1",
      ts: "2026-12-15T00:00:01Z",
      event: { type: "TEXT_MESSAGE_CONTENT", messageId: "m1", delta: text },
    },
  ];
}

describe("useThreadLogs LRU eviction (#3442)", () => {
  it("evicts the oldest inactive threads once MAX_CACHED_THREADS is exceeded", () => {
    const store = useThreadLogs.getState();
    const total = MAX_CACHED_THREADS + 4;
    for (let i = 0; i < total; i += 1) {
      store.ingest(`t-${i}`, msgEvent(`t-${i}`, 1, `msg ${i}`));
    }

    const cachedIds = Object.keys(useThreadLogs.getState().logs);
    expect(cachedIds).toHaveLength(MAX_CACHED_THREADS);
    // The 4 oldest inactive threads were evicted; the newest MAX_CACHED_THREADS remain.
    for (let i = 0; i < 4; i += 1) {
      expect(useThreadLogs.getState().logs[`t-${i}`]).toBeUndefined();
    }
    for (let i = 4; i < total; i += 1) {
      expect(useThreadLogs.getState().logs[`t-${i}`]).toBeDefined();
    }
  });

  it("never evicts an actively watched thread even when it is the oldest cached thread", () => {
    vi.spyOn(sse, "followThread").mockImplementation(() => () => undefined);
    const view = render(<Probe threadId="t-active" activeRunId={null} />);

    const store = useThreadLogs.getState();
    store.ingest("t-active", msgEvent("t-active", 1, "active thread"));

    const extra = MAX_CACHED_THREADS + 3;
    for (let i = 0; i < extra; i += 1) {
      store.ingest(`t-bg-${i}`, msgEvent(`t-bg-${i}`, 1, `bg ${i}`));
    }

    const logs = useThreadLogs.getState().logs;
    expect(Object.keys(logs)).toHaveLength(MAX_CACHED_THREADS);
    expect(logs["t-active"]).toBeDefined();
    // Oldest inactive background threads were evicted instead of t-active.
    expect(logs["t-bg-0"]).toBeUndefined();
    expect(logs["t-bg-1"]).toBeUndefined();
    expect(logs["t-bg-2"]).toBeUndefined();
    expect(logs["t-bg-3"]).toBeUndefined();
    expect(logs[`t-bg-${extra - 1}`]).toBeDefined();

    view.unmount();
  });
});

it("hands a pending read to the opened thread and releases it on return to Inbox", () => {
  vi.useFakeTimers();
  const stop = vi.fn();
  const follow = vi.spyOn(sse, "followThread").mockReturnValue(stop);
  warmThread("lead");
  const view = render(<Probe threadId="lead" />);
  warmThread("lead");
  expect(follow).toHaveBeenCalledTimes(1);
  vi.advanceTimersByTime(11_000);
  expect(stop).not.toHaveBeenCalled();
  view.unmount();
  expect(stop).toHaveBeenCalledTimes(1);
});

it("expires an unused read without stopping a different open thread", () => {
  vi.useFakeTimers();
  const stop = vi.fn();
  vi.spyOn(sse, "followThread").mockImplementation((id) => () => stop(id));
  warmThread("ignored");
  const view = render(<Probe threadId="other" />);
  vi.advanceTimersByTime(11_000);
  expect(stop.mock.calls).toEqual([["ignored"]]);
  view.unmount();
  expect(stop.mock.calls).toEqual([["ignored"], ["other"]]);
});

it("retries a failed preview when the thread opens", () => {
  const stop = vi.fn();
  const follow = vi.spyOn(sse, "followThread").mockReturnValue(stop);
  warmThread("failed");
  follow.mock.calls[0]![1].onStatus("failed");
  const view = render(<Probe threadId="failed" />);
  expect(follow).toHaveBeenCalledTimes(2);
  expect(stop).toHaveBeenCalledTimes(1);
  view.unmount();
  expect(stop).toHaveBeenCalledTimes(2);
});
