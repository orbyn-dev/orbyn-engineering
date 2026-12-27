import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { resetStreamHub, withoutSharedStream } from "./streamHub";
import { SseParser, followThread, type StreamStatus } from "./sse";
import type { WireThreadEvent } from "./types";

describe("SseParser", () => {
  it("joins frames split across chunks", () => {
    const parser = new SseParser();
    expect(parser.push('id: 1\ndata: {"a"')).toEqual([]);
    expect(parser.push(":1}\n")).toEqual([]);
    expect(parser.push("\n")).toEqual(['{"a":1}']);
  });

  it("handles CRLF, comments and multi-line data", () => {
    const parser = new SseParser();
    expect(parser.push(": ping\r\n\r\ndata: a\r\ndata: b\r\n\r\n")).toEqual(["a\nb"]);
  });

  it("does not treat a CR at a chunk edge as two line ends", () => {
    const parser = new SseParser();
    expect(parser.push("data: a\r")).toEqual([]);
    expect(parser.push("\n\r\n")).toEqual(["a"]);
  });
});

const frame = (seq: number) =>
  `id: ${seq}\ndata: ${JSON.stringify({ seq, thread_id: "t", run_id: null, ts: "", event: { type: "RUN_STARTED", threadId: "t", runId: "r" } })}\n\n`;

const streamOf = (text: string) =>
  new Response(
    new ReadableStream({
      start(controller) {
        controller.enqueue(new TextEncoder().encode(text));
        controller.close();
      },
    }),
    { status: 200 },
  );

describe("followThread", () => {
  beforeEach(() => withoutSharedStream());
  afterEach(() => resetStreamHub());
  it("reconnects with Last-Event-ID and reports each state", async () => {
    vi.useFakeTimers();
    const seen: WireThreadEvent[] = [];
    const statuses: StreamStatus[] = [];
    const fetchMock = vi
      .fn()
      .mockResolvedValueOnce(streamOf(frame(1) + frame(2)))
      .mockReturnValue(new Promise(() => undefined));
    vi.stubGlobal("fetch", fetchMock);

    const stop = followThread("t", {
      onEvents: (events) => seen.push(...events),
      onStatus: (status) => statuses.push(status),
      lastSeq: () => seen.at(-1)?.seq ?? 0,
    });
    await vi.advanceTimersByTimeAsync(10);
    expect(seen.map((event) => event.seq)).toEqual([1, 2]);
    expect(statuses).toEqual(["connecting", "live", "reconnecting"]);

    await vi.advanceTimersByTimeAsync(600);
    expect(fetchMock).toHaveBeenCalledTimes(2);
    const [, init] = fetchMock.mock.calls[1] as [string, RequestInit];
    expect(init.headers).toMatchObject({ "Last-Event-ID": "2" });
    stop();
    vi.useRealTimers();
  });

  it("stops without retrying when the thread is gone", async () => {
    const statuses: StreamStatus[] = [];
    vi.stubGlobal("fetch", vi.fn(async () => new Response(null, { status: 404 })));
    followThread("t", {
      onEvents: () => undefined,
      onStatus: (status) => statuses.push(status),
      lastSeq: () => 0,
    });
    await vi.waitFor(() => expect(statuses.at(-1)).toBe("failed"));
  });
});

describe("followThread on the shared stream", () => {
  beforeEach(() => resetStreamHub());
  afterEach(() => {
    resetStreamHub();
    vi.unstubAllGlobals();
    vi.useRealTimers();
  });

  it("retries only the unavailable topic with backoff and resets attempt when live", async () => {
    vi.useFakeTimers();
    const encoder = new TextEncoder();
    let subscribeCalls = 0;
    let push: (frame: unknown) => void = () => undefined;

    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: string, init?: RequestInit) => {
        if (input === "/api/stream") {
          const body = new ReadableStream<Uint8Array>({
            start(controller) {
              push = (frame) => controller.enqueue(encoder.encode(`data: ${JSON.stringify(frame)}\n\n`));
              init?.signal?.addEventListener("abort", () => controller.error(new DOMException("Aborted", "AbortError")));
              push({ stream_id: "st1" });
            },
          });
          return new Response(body, { status: 200 });
        }
        if (input === "/api/stream/st1/subscribe") {
          subscribeCalls += 1;
          if (subscribeCalls <= 2 || subscribeCalls === 4) {
            return new Response(JSON.stringify({ code: "watch_unavailable", message: "Watch unavailable" }), { status: 503 });
          }
          return new Response(null, { status: 204 });
        }
        if (input === "/api/stream/st1/unsubscribe") {
          return new Response(null, { status: 204 });
        }
        throw new Error(`unexpected ${input}`);
      }),
    );

    const statuses: StreamStatus[] = [];
    const failures: number[] = [];
    const stop = followThread("t1", {
      onEvents: () => undefined,
      onStatus: (status, failure) => {
        statuses.push(status);
        if (failure) failures.push(failure.status);
      },
      lastSeq: () => 0,
    });

    // 1st subscribe -> 503 -> reconnecting, schedules 500ms retry
    await vi.advanceTimersByTimeAsync(0);
    expect(subscribeCalls).toBe(1);
    expect(statuses).toEqual(["connecting", "reconnecting"]);
    expect(failures).toEqual([]);

    // Before 500ms elapses, no retry yet; at 500ms -> 2nd subscribe (503) -> schedules 1000ms retry
    await vi.advanceTimersByTimeAsync(499);
    expect(subscribeCalls).toBe(1);
    await vi.advanceTimersByTimeAsync(1);
    expect(subscribeCalls).toBe(2);

    // Before 1000ms elapses, no retry; at 1000ms -> 3rd subscribe (204) -> live & attempt resets to 0
    await vi.advanceTimersByTimeAsync(999);
    expect(subscribeCalls).toBe(2);
    await vi.advanceTimersByTimeAsync(1);
    expect(subscribeCalls).toBe(3);
    expect(statuses).toEqual(["connecting", "reconnecting", "reconnecting", "live"]);

    // Subsequent control:closed unavailable uses reset backoff (500ms, not 2000ms)
    push({ topic: "thread:t1", control: "closed", reason: "unavailable" });
    await vi.advanceTimersByTimeAsync(0);
    expect(statuses).toEqual(["connecting", "reconnecting", "reconnecting", "live", "reconnecting"]);
    await vi.advanceTimersByTimeAsync(500);
    expect(subscribeCalls).toBe(4);

    // Stopping cancels any pending retry timer
    stop();
    await vi.advanceTimersByTimeAsync(10_000);
    expect(subscribeCalls).toBe(4);
    expect(failures).toEqual([]);
  });

  it("maps permanent topic refusals (unauthorized, forbidden, not_found, rate_limited, refused) to failed without retrying", async () => {
    const cases: Array<[number, number]> = [
      [401, 401],
      [403, 403],
      [404, 404],
      [429, 404],
    ];
    for (const [httpStatus, expectedStatus] of cases) {
      resetStreamHub();
      let subscribes = 0;
      vi.stubGlobal(
        "fetch",
        vi.fn(async (input: string, init?: RequestInit) => {
          if (input === "/api/stream") {
            const body = new ReadableStream<Uint8Array>({
              start(controller) {
                controller.enqueue(new TextEncoder().encode(`data: ${JSON.stringify({ stream_id: "st1" })}\n\n`));
                init?.signal?.addEventListener("abort", () => controller.error(new DOMException("Aborted", "AbortError")));
              },
            });
            return new Response(body, { status: 200 });
          }
          if (input === "/api/stream/st1/subscribe") {
            subscribes += 1;
            return new Response(JSON.stringify({ message: "refused" }), { status: httpStatus });
          }
          return new Response(null, { status: 204 });
        }),
      );

      const results: Array<[StreamStatus, number | undefined]> = [];
      const stop = followThread("t1", {
        onEvents: () => undefined,
        onStatus: (status, failure) => results.push([status, failure?.status]),
        lastSeq: () => 0,
      });
      await vi.waitFor(() => expect(results.at(-1)?.[0]).toBe("failed"));
      expect(results.at(-1)?.[1]).toBe(expectedStatus);
      expect(subscribes).toBe(1);
      stop();
    }

    // Stream control:closed rate_limited maps to 429 failed without retrying
    resetStreamHub();
    let pushRateLimited: (frame: unknown) => void = () => undefined;
    let subscribes = 0;
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: string, init?: RequestInit) => {
        if (input === "/api/stream") {
          const body = new ReadableStream<Uint8Array>({
            start(controller) {
              pushRateLimited = (frame) => controller.enqueue(new TextEncoder().encode(`data: ${JSON.stringify(frame)}\n\n`));
              init?.signal?.addEventListener("abort", () => controller.error(new DOMException("Aborted", "AbortError")));
              pushRateLimited({ stream_id: "st1" });
            },
          });
          return new Response(body, { status: 200 });
        }
        if (input === "/api/stream/st1/subscribe") {
          subscribes += 1;
          return new Response(null, { status: 204 });
        }
        return new Response(null, { status: 204 });
      }),
    );

    const rateLimitedResults: Array<[StreamStatus, number | undefined]> = [];
    const stop = followThread("t1", {
      onEvents: () => undefined,
      onStatus: (status, failure) => rateLimitedResults.push([status, failure?.status]),
      lastSeq: () => 0,
    });
    await vi.waitFor(() => expect(rateLimitedResults.at(-1)?.[0]).toBe("live"));
    pushRateLimited({ topic: "thread:t1", control: "closed", reason: "rate_limited" });
    await vi.waitFor(() => expect(rateLimitedResults.at(-1)?.[0]).toBe("failed"));
    expect(rateLimitedResults.at(-1)?.[1]).toBe(429);
    expect(subscribes).toBe(1);
    stop();
  });

  it("sends last observed epoch on subscribe and resets cursor on epoch_mismatch resync", async () => {
    const encoder = new TextEncoder();
    const subscribeBodies: Array<Record<string, unknown>> = [];
    let push: (frame: unknown) => void = () => undefined;
    let streamCount = 0;
    let closeStream: () => void = () => undefined;

    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: string, init?: RequestInit) => {
        if (input === "/api/stream") {
          streamCount += 1;
          const id = `st${streamCount}`;
          const epoch = streamCount === 1 ? "epoch-a" : "epoch-b";
          const body = new ReadableStream<Uint8Array>({
            start(controller) {
              push = (frame) => controller.enqueue(encoder.encode(`data: ${JSON.stringify(frame)}\n\n`));
              closeStream = () => controller.close();
              init?.signal?.addEventListener("abort", () => controller.error(new DOMException("Aborted", "AbortError")));
              push({ stream_id: id, version: 1, epoch });
            },
          });
          return new Response(body, { status: 200 });
        }
        if (input.endsWith("/subscribe")) {
          subscribeBodies.push(JSON.parse(String(init?.body)) as Record<string, unknown>);
          return new Response(null, { status: 204 });
        }
        if (input.endsWith("/unsubscribe")) return new Response(null, { status: 204 });
        throw new Error(`unexpected ${input}`);
      }),
    );

    let seq = 0;
    let resyncs = 0;
    const stop = followThread("t-epoch", {
      onEvents: (events) => {
        seq = Math.max(seq, ...events.map((e) => e.seq));
      },
      onStatus: () => undefined,
      onResync: () => {
        resyncs += 1;
        seq = 0;
      },
      lastSeq: () => seq,
    });

    await vi.waitFor(() => expect(subscribeBodies).toHaveLength(1));
    expect(subscribeBodies[0]).toEqual({ topic: "thread:t-epoch", last_seq: 0, epoch: "epoch-a" });

    push({ topic: "thread:t-epoch", seq: 3, event: { seq: 3, thread_id: "t-epoch", run_id: "r1", ts: "", event: { type: "RAW" } } });
    await vi.waitFor(() => expect(seq).toBe(3));

    // Drop the first stream and reconnect to a daemon with a new epoch.
    closeStream();
    await vi.waitFor(() => expect(subscribeBodies).toHaveLength(2));
    expect(subscribeBodies[1]).toEqual({ topic: "thread:t-epoch", last_seq: 3, epoch: "epoch-a" });

    // Server signals epoch_mismatch -> client resets seq and resubscribes from 0 with epoch-b.
    push({ topic: "thread:t-epoch", control: "resync", reason: "epoch_mismatch" });
    await vi.waitFor(() => expect(subscribeBodies).toHaveLength(3));
    expect(resyncs).toBe(1);
    expect(subscribeBodies[2]).toEqual({ topic: "thread:t-epoch", last_seq: 0, epoch: "epoch-b" });
    stop();
  });

  function reconnectStream(prefix: string) {
    const encoder = new TextEncoder();
    let push: (frame: unknown) => void = () => undefined;
    let closeStream: () => void = () => undefined;
    let streamCount = 0;

    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: string, init?: RequestInit) => {
        if (input === "/api/stream") {
          streamCount += 1;
          const id = `${prefix}-${streamCount}`;
          const body = new ReadableStream<Uint8Array>({
            start(controller) {
              push = (frame) => controller.enqueue(encoder.encode(`data: ${JSON.stringify(frame)}\n\n`));
              closeStream = () => controller.close();
              init?.signal?.addEventListener("abort", () => controller.error(new DOMException("Aborted", "AbortError")));
              push({ stream_id: id, version: 1, epoch: "e1" });
            },
          });
          return new Response(body, { status: 200 });
        }
        return new Response(null, { status: 204 });
      }),
    );
    return { push: (frame: unknown) => push(frame), closeStream: () => closeStream() };
  }

  it("discards buffered frames when a topic closes before reconciliation finishes", async () => {
    vi.useFakeTimers();
    const { push, closeStream } = reconnectStream("st-closed");
    const statuses: StreamStatus[] = [];
    const onEvents = vi.fn();
    let finish!: () => void;
    const stop = followThread("t-closed", {
      onEvents,
      onStatus: (status) => statuses.push(status),
      onReconnect: () => new Promise<void>((resolve) => { finish = resolve; }),
      lastSeq: () => 0,
    });
    await vi.advanceTimersByTimeAsync(0);
    closeStream();
    await vi.advanceTimersByTimeAsync(500);
    push({ topic: "thread:t-closed", seq: 1, event: { seq: 1, thread_id: "t-closed", run_id: "r1", ts: "", event: { type: "RAW" } } });
    await vi.advanceTimersByTimeAsync(0);
    expect(onEvents).not.toHaveBeenCalled();
    push({ topic: "thread:t-closed", control: "closed", reason: "forbidden" });
    await vi.advanceTimersByTimeAsync(0);
    expect(statuses.at(-1)).toBe("failed");
    finish();
    await vi.advanceTimersByTimeAsync(0);
    expect(statuses.at(-1)).toBe("failed");
    expect(onEvents).not.toHaveBeenCalled();
    stop();
  });

  it("buffers live SSE deltas on reconnect until onReconnect finishes, then drains monotonically", async () => {
    const { push, closeStream } = reconnectStream("st-r");

    const received: number[] = [];
    let heldSeq = 0;
    let finishReconnect: (() => void) | null = null;
    const statuses: StreamStatus[] = [];

    const stop = followThread("t-reconcile", {
      onEvents: (events) => {
        for (const ev of events) {
          received.push(ev.seq);
          heldSeq = Math.max(heldSeq, ev.seq);
        }
      },
      onStatus: (status) => statuses.push(status),
      onReconnect: () =>
        new Promise<void>((resolve) => {
          finishReconnect = resolve;
        }),
      lastSeq: () => heldSeq,
    });

    // Initial connect is immediate and non-blocking.
    await vi.waitFor(() => expect(statuses.at(-1)).toBe("live"));
    push({ topic: "thread:t-reconcile", seq: 1, event: { seq: 1, thread_id: "t-reconcile", run_id: "r1", ts: "", event: { type: "RAW" } } });
    await vi.waitFor(() => expect(received).toEqual([1]));

    // Disconnect -> reconnect starts onReconnect gate.
    closeStream();
    await vi.waitFor(() => expect(statuses).toContain("reconnecting"));
    await vi.waitFor(() => expect(finishReconnect).not.toBeNull());

    // Live deltas arrive while reconciliation is still in flight -> must be buffered!
    push({ topic: "thread:t-reconcile", seq: 2, event: { seq: 2, thread_id: "t-reconcile", run_id: "r1", ts: "", event: { type: "RAW" } } });
    push({ topic: "thread:t-reconcile", seq: 3, event: { seq: 3, thread_id: "t-reconcile", run_id: "r1", ts: "", event: { type: "RAW" } } });
    for (let i = 0; i < 6; i += 1) await Promise.resolve();
    expect(received).toEqual([1]);

    // Reconciliation completes -> buffered events drain monotonically (seq > reconciled).
    heldSeq = 2; // Simulate reconciled state already covering seq 2.
    finishReconnect!();
    await vi.waitFor(() => expect(received).toEqual([1, 3]));
    expect(statuses.at(-1)).toBe("live");
    stop();
  });

  it("stays reconnecting and retries when onReconnect rejects instead of marking stream live", async () => {
    vi.useFakeTimers();
    const warnSpy = vi.spyOn(console, "warn").mockImplementation(() => undefined);
    const { push, closeStream } = reconnectStream("st-fail");

    const received: number[] = [];
    const statuses: StreamStatus[] = [];
    let reconnectCalls = 0;

    const stop = followThread("t-reconcile-fail", {
      onEvents: (events) => received.push(...events.map((e) => e.seq)),
      onStatus: (status) => statuses.push(status),
      onReconnect: async () => {
        reconnectCalls += 1;
        if (reconnectCalls === 1) throw new Error("temporary reconcile error");
      },
      lastSeq: () => received.at(-1) ?? 0,
    });

    await vi.advanceTimersByTimeAsync(0);
    expect(statuses.at(-1)).toBe("live");

    closeStream();
    await vi.advanceTimersByTimeAsync(500);
    expect(reconnectCalls).toBe(1);
    expect(warnSpy).toHaveBeenCalledTimes(1);
    expect(statuses.at(-1)).toBe("reconnecting");

    // Buffered events stay held while waiting for retry backoff.
    push({ topic: "thread:t-reconcile-fail", seq: 2, event: { seq: 2, thread_id: "t-reconcile-fail", run_id: "r1", ts: "", event: { type: "RAW" } } });
    await vi.advanceTimersByTimeAsync(100);
    expect(received).toEqual([]);
    expect(statuses.at(-1)).toBe("reconnecting");

    // Backoff fires -> retry succeeds -> buffered events drain and status turns live.
    await vi.advanceTimersByTimeAsync(400);
    expect(reconnectCalls).toBe(2);
    expect(received).toEqual([2]);
    expect(statuses.at(-1)).toBe("live");
    stop();
    warnSpy.mockRestore();
  });
});
