import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { followTopic, openHubStreams, resetStreamHub, resubscribeTopic, type HubSink } from "./streamHub";

const encoder = new TextEncoder();

/** A stand-in service: GET /api/stream is one open stream the test writes frames to; POSTs are recorded. */
function standIn(options: { stream?: number; subscribe?: (body: Record<string, unknown>) => Response | Promise<Response> } = {}) {
  const posts: { path: string; body: Record<string, unknown> }[] = [];
  let gets = 0;
  let push: (...frames: unknown[]) => void = () => undefined;
  let end: () => void = () => undefined;
  vi.stubGlobal(
    "fetch",
    async (input: string, init?: RequestInit) => {
      if (init?.method === "POST") {
        const body = JSON.parse(String(init.body)) as Record<string, unknown>;
        posts.push({ path: input, body });
        if (input.endsWith("/subscribe") && options.subscribe) return options.subscribe(body);
        return new Response(null, { status: 204 });
      }
      if (input === "/api/stream") {
        gets += 1;
        if (options.stream) return new Response("no", { status: options.stream });
        const body = new ReadableStream<Uint8Array>({
          start(controller) {
            push = (...frames) => controller.enqueue(encoder.encode(frames.map((frame) => `data: ${JSON.stringify(frame)}\n\n`).join("")));
            end = () => controller.close();
            init?.signal?.addEventListener("abort", () => controller.error(new DOMException("Aborted", "AbortError")));
            push({ stream_id: "st1" });
          },
        });
        return new Response(body, { status: 200 });
      }
      throw new Error(`unexpected ${input}`);
    },
  );
  return { posts, gets: () => gets, push: (...frames: unknown[]) => push(...frames), end: () => end() };
}

function sink(extra: Partial<HubSink> = {}) {
  const got: unknown[][] = [];
  const statuses: string[] = [];
  const closed: string[] = [];
  const resyncs: number[] = [];
  const value: HubSink = {
    resync: () => resyncs.push(1),
    frames: (payloads) => got.push(payloads),
    status: (status) => statuses.push(status),
    closed: (reason) => closed.push(reason),
    ...extra,
  };
  return { value, got, statuses, closed, resyncs };
}

const noopFallback = () => () => undefined;

function trackFallback() {
  let starts = 0;
  let stops = 0;
  const start = () => {
    starts += 1;
    return () => {
      stops += 1;
    };
  };
  return { start, starts: () => starts, stops: () => stops };
}

const settle = async () => {
  for (let at = 0; at < 20; at++) await Promise.resolve();
};

describe("the window's single event stream", () => {
  beforeEach(() => resetStreamHub());
  afterEach(() => resetStreamHub());

  it("holds one stream for every follow and subscribes each by topic with its own last seq", async () => {
    const service = standIn();
    const a = sink({ lastSeq: () => 7 });
    const b = sink();
    const stopA = followTopic("thread:t1", a.value, noopFallback);
    const stopB = followTopic("shell", b.value, noopFallback);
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

  // QA streams.mjs invariants (its browser/proxy totals are timing bands, not fixed totals): 0 console/page
  // errors; 0 leaks (no scoped stream open after leaving the thread + warm window, none open at end); no
  // duplicate open path per step; stable allowed stream paths; SSE total 46-48, browser records 114-116.
  // This unit test pins the hub-side contract: one window stream, no duplicate open path, a shared topic
  // stays subscribed while another follow holds it, every stopped follow is unsubscribed, and the last
  // close leaves no stream or topic open.
  it("keeps stream invariants across mixed follows: one window stream, no duplicate open path, no leaked topic (QA streams.mjs invariants; 46-48 SSE / 114-116 browser are timing bands, not fixed totals)", async () => {
    const service = standIn();
    const a = sink({ lastSeq: () => 7 });
    const b = sink();
    const c = sink();
    const stopA = followTopic("thread:t1", a.value, noopFallback);
    const stopB = followTopic("shell", b.value, noopFallback);
    await settle();
    expect(service.gets()).toBe(1);
    expect(openHubStreams()).toBe(1);
    // A second follow on the same topic joins the window stream; it never opens another url path.
    const stopC = followTopic("thread:t1", c.value, noopFallback);
    await settle();
    expect(service.gets()).toBe(1);
    expect(openHubStreams()).toBe(1);
    const subscribes = service.posts.filter((post) => post.path.endsWith("/subscribe"));
    expect(new Set(subscribes.map((post) => String(post.body.topic)))).toEqual(new Set(["thread:t1", "shell"]));
    // Stopping one of two follows on a shared topic keeps the stream and the topic open; stopping the
    // last follow of that topic unsubscribes it while the sibling topic keeps the window stream alive.
    stopC();
    stopA();
    await settle();
    expect(openHubStreams()).toBe(1);
    const unsubscribes = service.posts.filter((post) => post.path.endsWith("/unsubscribe"));
    expect(unsubscribes.map((post) => String(post.body.topic))).toEqual(["thread:t1"]);
    // The last follow closes the single window stream; nothing is reopened and no topic leaks open.
    stopB();
    await settle();
    expect(openHubStreams()).toBe(0);
    expect(service.gets()).toBe(1);
    const before = service.posts.length;
    await settle();
    expect(service.posts).toHaveLength(before);
    expect(openHubStreams()).toBe(0);
  });

  it("hands each follow only its own frames, in one batch per chunk, and goes live", async () => {
    const service = standIn();
    const a = sink();
    const b = sink();
    const stopA = followTopic("thread:t1", a.value, noopFallback);
    const stopB = followTopic("thread:t2", b.value, noopFallback);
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
    const stopA = followTopic("thread:t1", a.value, noopFallback);
    const stopB = followTopic("thread:t2", b.value, noopFallback);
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
    const stop = followTopic("thread:t1", a.value, noopFallback);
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
      const stop = followTopic("thread:t1", a.value, noopFallback);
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

  it("shares one subscription between two follows, restarts it from the lowest seq for a late one, and each follow skips what it holds", async () => {
    const service = standIn();
    const first = sink({ lastSeq: () => 9 });
    const second = sink({ lastSeq: () => 4 });
    const third = sink();
    const stopFirst = followTopic("thread:t1", first.value, noopFallback);
    await settle();
    const stopSecond = followTopic("thread:t1", second.value, noopFallback);
    await settle();
    const stopThird = followTopic("thread:t1", third.value, noopFallback);
    await settle();
    expect(service.posts.map((post) => [post.path.split("/").pop(), post.body["last_seq"]])).toEqual([
      ["subscribe", 9],
      ["subscribe", 4],
      ["subscribe", 0],
    ]);
    service.push({ topic: "thread:t1", seq: 5, event: { n: 5 } }, { topic: "thread:t1", seq: 10, event: { n: 10 } });
    await settle();
    expect(first.got.flat()).toEqual([{ n: 10 }]);
    expect(second.got.flat()).toEqual([{ n: 5 }, { n: 10 }]);
    expect(third.got.flat()).toEqual([{ n: 5 }, { n: 10 }]);
    stopFirst();
    stopSecond();
    await settle();
    expect(service.posts.filter((post) => post.path.endsWith("/unsubscribe"))).toHaveLength(0);
    stopThird();
    expect(openHubStreams()).toBe(0);
  });

  it("runs the follow's own old stream when the service has no shared one", async () => {
    standIn({ stream: 404 });
    const legacy = trackFallback();
    const stop = followTopic("shell", sink().value, legacy.start);
    await settle();
    expect(legacy.starts()).toBe(1);
    expect(openHubStreams()).toBe(0);
    // Later follows skip the probe.
    const second = trackFallback();
    followTopic("environment", sink().value, second.start);
    expect(second.starts()).toBe(1);
    stop();
    expect(legacy.stops()).toBe(1);
  });

  it("a follow stopped before the service answers never starts", async () => {
    standIn({ stream: 404 });
    const legacy = trackFallback();
    followTopic("shell", sink().value, legacy.start)();
    await settle();
    expect(legacy.starts()).toBe(0);
  });

  it("ends every follow without retrying when the service refuses the stream (401), and a later follow tries once more", async () => {
    vi.useFakeTimers();
    try {
      const service = standIn({ stream: 401 });
      const a = sink();
      const b = sink();
      followTopic("thread:t1", a.value, noopFallback);
      followTopic("shell", b.value, noopFallback);
      await vi.advanceTimersByTimeAsync(60_000);
      expect(service.gets()).toBe(1);
      expect(a.closed).toEqual(["unauthorized"]);
      expect(b.closed).toEqual(["unauthorized"]);
      followTopic("thread:t2", sink().value, noopFallback);
      await vi.advanceTimersByTimeAsync(60_000);
      expect(service.gets()).toBe(2);
    } finally {
      vi.useRealTimers();
    }
  });

  it("runs the waiting follows on their own old streams when the service has no room for another stream (429), and asks again later", async () => {
    vi.useFakeTimers();
    try {
      const service = standIn({ stream: 429 });
      const legacy = trackFallback();
      followTopic("thread:t1", sink().value, legacy.start);
      await vi.advanceTimersByTimeAsync(0);
      expect(legacy.starts()).toBe(1);
      followTopic("shell", sink().value, legacy.start);
      expect(legacy.starts()).toBe(2);
      expect(service.gets()).toBe(1);
      await vi.advanceTimersByTimeAsync(31_000);
      followTopic("thread:t2", sink().value, legacy.start);
      await vi.advanceTimersByTimeAsync(0);
      expect(service.gets()).toBe(2);
    } finally {
      vi.useRealTimers();
    }
  });

  it("lets a follow opt out of standalone streams when the shared stream is saturated", async () => {
    standIn({ stream: 429 });
    const legacy = trackFallback();
    const a = sink({ fallbackOnLimit: false });
    const stop = followTopic("voice", a.value, legacy.start);
    await settle();
    expect(a.closed).toEqual(["rate_limited"]);
    expect(legacy.starts()).toBe(0);
    stop();
  });

  it.each([
    [400, "That topic is not valid.", true],
    [400, "Too many topics.", false],
    [429, "That topic is not valid.", false],
    [403, "Forbidden", false],
  ] as const)("distinguishes unsupported topics from a %i refusal (%s)", async (status, message, unsupported) => {
    standIn({ subscribe: () => new Response(JSON.stringify({ message }), { status }) });
    const unsupportedTopic = vi.fn();
    const a = sink({ unsupportedTopic });
    const stop = followTopic("voice", a.value, noopFallback);
    await settle();
    expect(unsupportedTopic).toHaveBeenCalledTimes(unsupported ? 1 : 0);
    expect(a.closed).toHaveLength(unsupported ? 0 : 1);
    stop();
  });

  it("ends only the follow whose subscribe was refused, and leaves the stream and the other follows alone", async () => {
    const service = standIn({
      subscribe: (body) =>
        body["topic"] === "thread:gone"
          ? new Response(JSON.stringify({ code: "not_found", message: "Thread not found." }), { status: 404 })
          : new Response(null, { status: 204 }),
    });
    const gone = sink();
    const kept = sink();
    followTopic("thread:gone", gone.value, noopFallback);
    followTopic("thread:kept", kept.value, noopFallback);
    await settle();
    expect(gone.closed).toEqual(["not_found"]);
    expect(kept.closed).toEqual([]);
    expect(kept.statuses).not.toContain("down");
    expect(service.gets()).toBe(1);
    expect(openHubStreams()).toBe(1);
  });

  it("connects again and subscribes everything anew when the refusal says the stream itself is gone (410, or 404 naming the stream)", async () => {
    vi.useFakeTimers();
    try {
      const refusals = [
        new Response(JSON.stringify({ code: "gone", message: "That stream has ended. Open the stream again." }), { status: 410 }),
        new Response(JSON.stringify({ message: "stream not found" }), { status: 404 }),
      ];
      const service = standIn({
        subscribe: () => {
          return refusals.shift() ?? new Response(null, { status: 204 });
        },
      });
      const a = sink();
      followTopic("thread:t1", a.value, noopFallback);
      await vi.advanceTimersByTimeAsync(0);
      expect(a.statuses).toContain("down");
      await vi.advanceTimersByTimeAsync(600);
      expect(service.gets()).toBe(2);
      await vi.advanceTimersByTimeAsync(1_100);
      expect(service.gets()).toBe(3);
      expect(a.closed).toEqual([]);
    } finally {
      vi.useRealTimers();
    }
  });

  it("tells the follow when the replay point is gone, before it subscribes again from 0", async () => {
    const service = standIn();
    const a = sink({ lastSeq: () => 40 });
    followTopic("thread:t1", a.value, noopFallback);
    await settle();
    service.push({ topic: "thread:t1", control: "resync" });
    await settle();
    expect(a.resyncs).toHaveLength(1);
    expect(service.posts.filter((post) => post.path.endsWith("/subscribe")).map((post) => post.body["last_seq"])).toEqual([40, 0]);
  });

  it("sends the unsubscribe of a follow stopped mid-subscribe only after that subscribe was answered", async () => {
    let release: (response: Response) => void = () => undefined;
    const service = standIn({
      subscribe: (body) => (body["topic"] === "thread:t1" ? new Promise<Response>((resolve) => (release = resolve)) : new Response(null, { status: 204 })),
    });
    const stop = followTopic("thread:t1", sink().value, noopFallback);
    const stopOther = followTopic("thread:t2", sink().value, noopFallback);
    await settle();
    const calls = () => service.posts.map((post) => `${post.path.split("/").pop()} ${String(post.body["topic"])}`);
    expect(calls()).toEqual(["subscribe thread:t1"]);
    stop();
    await settle();
    expect(calls()).toEqual(["subscribe thread:t1"]);
    release(new Response(null, { status: 204 }));
    await settle();
    expect(calls()).toEqual(["subscribe thread:t1", "subscribe thread:t2", "unsubscribe thread:t1"]);
    stopOther();
  });

  it("stops reconnecting once the only follow waiting for the answer is stopped", async () => {
    vi.useFakeTimers();
    try {
      const service = standIn({ stream: 500 });
      const stop = followTopic("thread:t1", sink().value, noopFallback);
      await vi.advanceTimersByTimeAsync(0);
      expect(service.gets()).toBe(1);
      stop();
      await vi.advanceTimersByTimeAsync(60_000);
      expect(service.gets()).toBe(1);
    } finally {
      vi.useRealTimers();
    }
  });

  it("hands over the events that came before a closing frame in the same chunk", async () => {
    const service = standIn();
    const a = sink();
    followTopic("thread:t1", a.value, noopFallback);
    await settle();
    service.push({ topic: "thread:t1", seq: 1, event: { n: 1 } }, { topic: "thread:t1", control: "closed", reason: "not_found" });
    await settle();
    expect(a.got.flat()).toEqual([{ n: 1 }]);
    expect(a.closed).toEqual(["not_found"]);
  });

  it("keeps subscribing the other follows when one follow's own handler throws", async () => {
    const service = standIn();
    const broken = sink({
      status: (status) => {
        if (status === "live") throw new Error("handler broke");
      },
    });
    followTopic("thread:t1", broken.value, noopFallback);
    followTopic("thread:t2", sink().value, noopFallback);
    await settle();
    followTopic("thread:t3", sink().value, noopFallback);
    await settle();
    expect(service.posts.map((post) => post.body["topic"])).toEqual(["thread:t1", "thread:t2", "thread:t3"]);
  });

  it("closes only the 503 topic as unavailable while keeping the shared stream and sibling topics live", async () => {
    const service = standIn({
      subscribe: (body) =>
        body["topic"] === "vcs-branch:p1"
          ? new Response(JSON.stringify({ code: "watch_unavailable", message: "Watch unavailable." }), { status: 503 })
          : new Response(null, { status: 204 }),
    });
    const unavailable = sink();
    const sibling = sink();
    const stopA = followTopic("vcs-branch:p1", unavailable.value, noopFallback);
    const stopB = followTopic("thread:t1", sibling.value, noopFallback);
    await settle();

    expect(unavailable.closed).toEqual(["unavailable"]);
    expect(unavailable.statuses).not.toContain("down");
    expect(sibling.closed).toEqual([]);
    expect(sibling.statuses).toContain("live");
    expect(sibling.statuses).not.toContain("down");
    expect(service.gets()).toBe(1);
    expect(openHubStreams()).toBe(1);

    stopA();
    stopB();
    expect(openHubStreams()).toBe(0);
  });

  it("does not head-of-line block thread subscriptions behind slow VCS or explorer subscribes", async () => {
    let releaseVcs: (response: Response) => void = () => undefined;
    const service = standIn({
      subscribe: (body) =>
        String(body["topic"]).startsWith("vcs-status:")
          ? new Promise<Response>((resolve) => (releaseVcs = resolve))
          : new Response(null, { status: 204 }),
    });
    const vcs = sink();
    const thread = sink({ lastSeq: () => 12 });
    const stopVcs = followTopic('vcs-status:[["p1","w1"]]', vcs.value, noopFallback);
    const stopThread = followTopic("thread:t1", thread.value, noopFallback);
    await settle();

    // Thread subscribed and went live immediately even while vcs-status is still pending.
    expect(thread.statuses).toContain("live");
    expect(vcs.statuses).not.toContain("live");
    expect(service.posts.map((post) => post.body["topic"])).toEqual([
      'vcs-status:[["p1","w1"]]',
      "thread:t1",
    ]);

    // Stopping vcs-status mid-subscribe still orders its unsubscribe after its own subscribe.
    stopVcs();
    await settle();
    expect(service.posts.filter((post) => post.path.endsWith("/unsubscribe"))).toHaveLength(0);

    releaseVcs(new Response(null, { status: 204 }));
    await settle();
    expect(
      service.posts
        .filter((post) => post.path.endsWith("/unsubscribe"))
        .map((post) => post.body["topic"]),
    ).toEqual(['vcs-status:[["p1","w1"]]']);

    stopThread();
    expect(openHubStreams()).toBe(0);
  });

  it("shares a queued thread subscription with immediate catch-up on a live hub", async () => {
    const service = standIn();
    const stopShell = followTopic("shell", sink().value, noopFallback);
    await settle();

    let cursor = 42;
    const stop = followTopic("thread:t1", sink({ lastSeq: () => cursor }).value, noopFallback);
    resubscribeTopic("thread:t1");
    await settle();
    const replays = () => service.posts.filter((post) => post.path.endsWith("/subscribe") && post.body["topic"] === "thread:t1");
    expect(replays().map((post) => post.body["last_seq"])).toEqual([42]);

    // After dispatch, a fresh request at the same cursor can still repair a missed frame.
    resubscribeTopic("thread:t1");
    await settle();
    expect(replays()).toHaveLength(2);

    // A cursor reset while the lane is queued still requires replay from zero.
    resubscribeTopic("thread:t1");
    cursor = 0;
    resubscribeTopic("thread:t1");
    await settle();
    expect(replays().at(-1)?.body["last_seq"]).toBe(0);
    stop();
    await settle();
    expect(service.posts.filter((post) => post.path.endsWith("/unsubscribe") && post.body["topic"] === "thread:t1")).toHaveLength(1);
    stopShell();
    expect(openHubStreams()).toBe(0);
  });

  it("resubscribeTopic replays a live topic from its updated lastSeq without dropping the stream", async () => {
    const service = standIn();
    let seq = 5;
    const thread = sink({ lastSeq: () => seq });
    const stop = followTopic("thread:t1", thread.value, noopFallback);
    await settle();
    seq = 42;
    resubscribeTopic("thread:t1");
    await settle();
    expect(service.gets()).toBe(1);
    expect(
      service.posts
        .filter((post) => post.path.endsWith("/subscribe"))
        .map((post) => [post.body["topic"], post.body["last_seq"]]),
    ).toEqual([
      ["thread:t1", 5],
      ["thread:t1", 42],
    ]);
    stop();
  });
});
