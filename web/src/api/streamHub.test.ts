import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { followTopic, openHubStreams, resetStreamHub, type HubSink } from "./streamHub";

const encoder = new TextEncoder();

/** A stand-in service: GET /api/stream is one open stream the test writes frames to; POSTs are recorded. */
function standIn(options: { stream?: number } = {}) {
  const posts: { path: string; body: Record<string, unknown> }[] = [];
  let gets = 0;
  let push: (frame: unknown) => void = () => undefined;
  let end: () => void = () => undefined;
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: string, init?: RequestInit) => {
      if (init?.method === "POST") {
        posts.push({ path: input, body: JSON.parse(String(init.body)) as Record<string, unknown> });
        return new Response(null, { status: 204 });
      }
      if (input === "/api/stream") {
        gets += 1;
        if (options.stream) return new Response("no", { status: options.stream });
        const body = new ReadableStream<Uint8Array>({
          start(controller) {
            push = (frame) => controller.enqueue(encoder.encode(`data: ${JSON.stringify(frame)}\n\n`));
            end = () => controller.close();
            init?.signal?.addEventListener("abort", () => controller.error(new DOMException("Aborted", "AbortError")));
            push({ stream_id: "st1" });
          },
        });
        return new Response(body, { status: 200 });
      }
      throw new Error(`unexpected ${input}`);
    }),
  );
  return { posts, gets: () => gets, push: (frame: unknown) => push(frame), end: () => end() };
}

function sink(extra: Partial<HubSink> = {}) {
  const got: unknown[][] = [];
  const statuses: string[] = [];
  const closed: string[] = [];
  const value: HubSink = {
    frames: (payloads) => got.push(payloads),
    status: (status) => statuses.push(status),
    closed: (reason) => closed.push(reason),
    ...extra,
  };
  return { value, got, statuses, closed };
}

const settle = async () => {
  for (let at = 0; at < 20; at++) await Promise.resolve();
  await new Promise((resolve) => setTimeout(resolve, 0));
};

describe("the window's single event stream", () => {
  beforeEach(() => resetStreamHub());
  afterEach(() => {
    resetStreamHub();
    vi.unstubAllGlobals();
  });

  it("holds one stream for every follow and subscribes each by topic with its own last seq", async () => {
    const service = standIn();
    const a = sink({ lastSeq: () => 7 });
    const b = sink();
    const stopA = followTopic("thread:t1", a.value, () => vi.fn());
    const stopB = followTopic("shell", b.value, () => vi.fn());
    await settle();
    expect(service.gets()).toBe(1);
    expect(openHubStreams()).toBe(1);
    expect(service.posts.map((post) => [post.path, post.body["topic"], post.body["last_seq"]])).toEqual([
      ["/api/stream/st1/subscribe", "thread:t1", 7],
      ["/api/stream/st1/subscribe", "shell", 0],
    ]);
    stopA();
    stopB();
  });

  it("hands each follow only its own frames, in one batch per chunk, and goes live", async () => {
    const service = standIn();
    const a = sink();
    const b = sink();
    const stopA = followTopic("thread:t1", a.value, () => vi.fn());
    const stopB = followTopic("thread:t2", b.value, () => vi.fn());
    await settle();
    service.push({ topic: "thread:t1", seq: 1, event: { n: 1 } });
    service.push({ topic: "thread:t2", seq: 1, event: { n: 9 } });
    service.push({ topic: "thread:t1", seq: 2, event: { n: 2 } });
    await settle();
    expect(a.got.flat()).toEqual([{ n: 1 }, { n: 2 }]);
    expect(b.got.flat()).toEqual([{ n: 9 }]);
    expect(a.statuses).toContain("live");
    stopA();
    stopB();
  });

  it("unsubscribes a stopped follow and closes the stream with the last one", async () => {
    const service = standIn();
    const a = sink();
    const b = sink();
    const stopA = followTopic("thread:t1", a.value, () => vi.fn());
    const stopB = followTopic("thread:t2", b.value, () => vi.fn());
    await settle();
    stopA();
    await settle();
    expect(service.posts.filter((post) => post.path.endsWith("/unsubscribe"))).toHaveLength(1);
    expect(openHubStreams()).toBe(1);
    stopB();
    expect(openHubStreams()).toBe(0);
  });

  it("subscribes again from the start after a resync, and ends a follow the service closed", async () => {
    const service = standIn();
    const a = sink({ lastSeq: () => 40 });
    const stop = followTopic("thread:t1", a.value, () => vi.fn());
    await settle();
    service.push({ topic: "thread:t1", control: "resync" });
    await settle();
    const subscribes = service.posts.filter((post) => post.path.endsWith("/subscribe"));
    expect(subscribes.map((post) => post.body["last_seq"])).toEqual([40, 0]);
    service.push({ topic: "thread:t1", control: "closed", reason: "not_found" });
    await settle();
    expect(a.closed).toEqual(["not_found"]);
    expect(openHubStreams()).toBe(0);
    stop();
  });

  it("marks every follow down when the stream drops and subscribes them again on the next one", async () => {
    vi.useFakeTimers();
    try {
      const service = standIn();
      const a = sink({ lastSeq: () => 3 });
      const stop = followTopic("thread:t1", a.value, () => vi.fn());
      await vi.advanceTimersByTimeAsync(0);
      service.end();
      await vi.advanceTimersByTimeAsync(0);
      expect(a.statuses).toContain("down");
      await vi.advanceTimersByTimeAsync(600);
      expect(service.gets()).toBe(2);
      expect(service.posts.filter((post) => post.path.endsWith("/subscribe"))).toHaveLength(2);
      stop();
    } finally {
      vi.useRealTimers();
    }
  });

  it("shares one subscription between two follows of a topic and subscribes again from the lower seq for a late one", async () => {
    const service = standIn();
    const first = sink({ lastSeq: () => 9 });
    const second = sink({ lastSeq: () => 4 });
    const stopFirst = followTopic("thread:t1", first.value, () => vi.fn());
    await settle();
    const stopSecond = followTopic("thread:t1", second.value, () => vi.fn());
    await settle();
    expect(service.posts.map((post) => [post.path.split("/").pop(), post.body["last_seq"]])).toEqual([
      ["subscribe", 9],
      ["unsubscribe", undefined],
      ["subscribe", 4],
    ]);
    service.push({ topic: "thread:t1", seq: 5, event: { n: 5 } });
    await settle();
    expect(first.got.flat()).toEqual([{ n: 5 }]);
    expect(second.got.flat()).toEqual([{ n: 5 }]);
    stopFirst();
    await settle();
    expect(service.posts.filter((post) => post.path.endsWith("/unsubscribe"))).toHaveLength(2 - 1);
    stopSecond();
    expect(openHubStreams()).toBe(0);
  });

  it("runs the follow's own old stream when the service has no shared one", async () => {
    standIn({ stream: 404 });
    const stopLegacy = vi.fn();
    const legacy = vi.fn(() => stopLegacy);
    const stop = followTopic("shell", sink().value, legacy);
    await settle();
    expect(legacy).toHaveBeenCalledTimes(1);
    expect(openHubStreams()).toBe(0);
    // Later follows skip the probe.
    const second = vi.fn(() => vi.fn());
    followTopic("environment", sink().value, second);
    expect(second).toHaveBeenCalledTimes(1);
    stop();
    expect(stopLegacy).toHaveBeenCalledTimes(1);
  });

  it("a follow stopped before the service answers never starts", async () => {
    standIn({ stream: 404 });
    const legacy = vi.fn(() => vi.fn());
    followTopic("shell", sink().value, legacy)();
    await settle();
    expect(legacy).not.toHaveBeenCalled();
  });
});
