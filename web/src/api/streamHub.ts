import { authHeaders } from "./client";
import { serviceUrl } from "./origin";
import { SseParser } from "./sseParser";

/**
 * One event stream per window (GET /api/stream), with every follow a subscription on it, so a window holds one of the
 * browser's 6 HTTP/1.1 connections per host for its events instead of one per follow. A service that does not offer the
 * route (404, 405 or 501) leaves each follow on its own old stream: `follow` runs the caller's `legacy` instead.
 *
 * Wire (output/harness-crew/design-sse-stream-cap-2026-12-02.md):
 * - the stream's first frame is `{"stream_id": "...", "version": 1}`; after it the hub POSTs `/api/stream/{id}/subscribe` for every
 *   topic with `{topic, last_seq}` and `/unsubscribe` with `{topic}`. Follows of one topic share one subscription;
 * - a frame is `{topic, seq, event}`, or `{topic, control: "resync"}` (the replay point is gone: subscribe again from 0), or
 *   `{topic, control: "closed", reason}` (the topic ends and does not come back). A stream the service closed (it lags past its
 *   queue) is reconnected and every topic subscribed again from the follows' own last seq.
 */

export type HubStatus = "connecting" | "live" | "down";

export interface HubSink {
  /** A service with a shared stream may predate this topic. Never infer this from a general refusal. */
  unsupportedTopic?(): void;
  /** A saturated stream pool cannot support extra standalone connections for every follow. */
  fallbackOnLimit?: boolean;
  /** The payloads that arrived in one network chunk, in order, with optional per-frame seq numbers. */
  frames(payloads: unknown[], seqs?: readonly (number | null)[]): void;
  status(status: HubStatus): void;
  /** The service ended this follow for good (`not_found`, `forbidden`, `refused`), or temporarily (`unavailable`), or the stream is not given (`unauthorized`, `forbidden`, `rate_limited`). */
  closed(reason: string): void;
  /** The replay point is gone (another log): forget what is held, the replay starts over from 0. */
  resync?(): void;
  /** The highest seq the caller holds; sent as `last_seq` on every (re)subscribe and used to skip frames already held. */
  lastSeq?(): number;
}

const BACKOFF_MS = [500, 1000, 2000, 4000, 8000];
/** One unanswered subscribe would hold every later one in the chain: it ends as a failed request and the stream is dropped. */
const POST_TIMEOUT_MS = 15_000;
/** How long the old streams stay in use after the service said it has no room for another shared stream. */
const LIMITED_MS = 30_000;
/** A stream that stayed up this long is healthy: the next drop starts the backoff over. */
const STABLE_MS = 10_000;

/** One topic on the stream, shared by every follow of it. */
interface Topic {
  topic: string;
  sinks: Set<HubSink>;
  /** The subscribe has been sent on the current stream. */
  sent: boolean;
  /** Latest subscription still waiting for its lane to dispatch it. */
  queued?: { id: string; lastSeq: number; epoch: string | null };
  /** Replay from 0 on the next subscribe (after a resync). */
  fromStart: boolean;
}

interface Item {
  seq: number | null;
  event: unknown;
}

interface Posted {
  ok: boolean;
  /** 0 when the request never got an answer. */
  status: number;
  message: string;
}

type Support = "unknown" | "yes" | "no";

/** Slow filesystem/VCS topics get their own per-topic lane so they never head-of-line block thread/crew topics. */
const SLOW_TOPIC = /^(?:vcs[-_]|explorer:)/;

class Hub {
  private support: Support = "unknown";
  private readonly topics = new Map<string, Topic>();
  private controller: AbortController | null = null;
  private streamId: string | null = null;
  /** The daemon/store epoch this client's held state belongs to. */
  private epoch: string | null = null;
  /** The epoch advertised by the current stream's `hello` frame. */
  private streamEpoch: string | null = null;
  private timer: ReturnType<typeof setTimeout> | undefined;
  private stable: ReturnType<typeof setTimeout> | undefined;
  private limited: ReturnType<typeof setTimeout> | undefined;
  private attempt = 0;
  /** Why the service will not give this window a stream (401/403), until a follow starts again with none held. */
  private failed: string | null = null;
  private readonly waiting = new Set<() => void>();
  /** Subscribe/unsubscribe chains by lane, so each topic stays ordered without slow VCS topics blocking thread topics. */
  private readonly chains = new Map<string, Promise<void>>();

  private settle(support: Support) {
    if (support !== "unknown") this.support = support;
    const waiting = [...this.waiting];
    this.waiting.clear();
    waiting.forEach((resolve) => resolve());
  }

  follow(topicName: string, sink: HubSink, legacy: () => () => void): () => void {
    let stopped = false;
    let stop: (() => void) | null = null;
    let waiter: (() => void) | null = null;
    if (this.topics.size === 0 && this.waiting.size === 0) this.failed = null;
    const start = () => {
      if (stopped) return;
      if (this.support === "no") {
        if (this.limited !== undefined && sink.fallbackOnLimit === false) {
          sink.closed("rate_limited");
          return;
        }
        stop = legacy();
        return;
      }
      if (this.failed !== null) {
        sink.closed(this.failed);
        return;
      }
      let topic = this.topics.get(topicName);
      if (!topic) {
        topic = { topic: topicName, sinks: new Set(), sent: false, fromStart: false };
        this.topics.set(topicName, topic);
      }
      const joined = topic;
      const late = joined.sent;
      joined.sinks.add(sink);
      sink.status("connecting");
      this.ensureConnected();
      if (late && this.streamId !== null) {
        // A follow joining a live topic may hold less than the first: the topic restarts from the lowest seq, and each follow skips what it holds.
        joined.sent = false;
        this.subscribe(joined);
      } else if (joined.sent) {
        sink.status("live");
      } else if (this.streamId !== null) {
        this.subscribe(joined);
      }
      stop = () => this.leave(joined, sink);
    };
    if (this.support === "unknown") {
      waiter = () => {
        waiter = null;
        start();
      };
      this.waiting.add(waiter);
      this.ensureConnected();
    } else {
      start();
    }
    return () => {
      stopped = true;
      if (waiter) {
        this.waiting.delete(waiter);
        waiter = null;
        if (this.topics.size === 0 && this.waiting.size === 0) this.close();
      }
      stop?.();
      stop = null;
    };
  }

  private leave(topic: Topic, sink: HubSink) {
    topic.sinks.delete(sink);
    if (topic.sinks.size > 0 || this.topics.get(topic.topic) !== topic) return;
    this.topics.delete(topic.topic);
    const id = this.streamId;
    if (topic.sent && id !== null) {
      this.enqueue(topic.topic, async () => {
        if (this.streamId === id) await this.post(`/api/stream/${encodeURIComponent(id)}/unsubscribe`, { topic: topic.topic });
      });
    }
    if (this.topics.size === 0 && this.waiting.size === 0) this.close();
  }

  private close() {
    this.controller?.abort();
    this.controller = null;
    this.streamId = null;
    if (this.timer !== undefined) clearTimeout(this.timer);
    this.timer = undefined;
    if (this.stable !== undefined) clearTimeout(this.stable);
    this.stable = undefined;
    this.attempt = 0;
  }

  private ensureConnected() {
    if (this.controller || this.timer !== undefined || this.support === "no") return;
    void this.connect();
  }

  private laneOf(topicName: string): string {
    return SLOW_TOPIC.test(topicName) ? topicName : "fast";
  }

  private enqueue(topicName: string, task: () => Promise<void>) {
    const lane = this.laneOf(topicName);
    const prev = this.chains.get(lane) ?? Promise.resolve();
    // A task that throws (a follow's own handler) must not leave every later subscribe behind it.
    const next = prev.then(task).catch(() => undefined).finally(() => {
      if (this.chains.get(lane) === next) this.chains.delete(lane);
    });
    this.chains.set(lane, next);
  }

  private async post(path: string, body: unknown): Promise<Posted> {
    try {
      const response = await fetch(serviceUrl(path), {
        method: "POST",
        credentials: "same-origin",
        signal: AbortSignal.timeout(POST_TIMEOUT_MS),
        headers: { ...authHeaders(), "Content-Type": "application/json" },
        body: JSON.stringify(body),
      });
      if (response.ok) return { ok: true, status: response.status, message: "" };
      const text = await response.text().catch(() => "");
      let message = text;
      try {
        const parsed = JSON.parse(text) as { message?: unknown; error?: { message?: unknown } };
        message = String(parsed.message ?? parsed.error?.message ?? text);
      } catch {
        // The body is not JSON: its text is the message.
      }
      return { ok: false, status: response.status, message };
    } catch {
      return { ok: false, status: 0, message: "" };
    }
  }

  /** The lowest seq any follow of the topic holds, 0 when one holds none or the topic replays from the start. */
  private fromSeq(topic: Topic): number {
    if (topic.fromStart) return 0;
    let low: number | null = null;
    for (const sink of topic.sinks) {
      const seq = sink.lastSeq?.() ?? 0;
      low = low === null ? seq : Math.min(low, seq);
    }
    return low ?? 0;
  }

  private subscribe(topic: Topic, catchUp = false) {
    const id = this.streamId;
    if (id === null || topic.sent) return;
    topic.sent = true;
    const fromStart = topic.fromStart;
    const lastSeq = this.fromSeq(topic);
    topic.fromStart = false;
    const epoch = fromStart || lastSeq === 0 ? this.streamEpoch : this.epoch;
    // An immediate catch-up after mounting may already have this exact replay queued.
    if (catchUp && topic.queued?.id === id && topic.queued.lastSeq === lastSeq && topic.queued.epoch === epoch) return;
    const queued = { id, lastSeq, epoch };
    topic.queued = queued;
    this.enqueue(topic.topic, async () => {
      if (this.streamId !== id || this.topics.get(topic.topic) !== topic) return;
      if (topic.queued === queued) delete topic.queued;
      const body = epoch ? { topic: topic.topic, last_seq: lastSeq, epoch } : { topic: topic.topic, last_seq: lastSeq };
      const answer = await this.post(`/api/stream/${encodeURIComponent(id)}/subscribe`, body);
      if (this.streamId !== id || this.topics.get(topic.topic) !== topic) return;
      this.answered(topic, answer);
    });
  }

  /** Re-sends subscribe from each sink's current lastSeq to catch up on any missed frames. */
  resubscribe(topicName: string) {
    if (this.streamId === null) return;
    const topic = this.topics.get(topicName);
    if (!topic) return;
    topic.sent = false;
    this.subscribe(topic, true);
  }

  /** A refused subscribe ends that topic only; the stream is dropped only when it is the stream that is gone or unreachable. */
  private answered(topic: Topic, answer: Posted) {
    if (answer.ok) {
      topic.sinks.forEach((sink) => sink.status("live"));
      return;
    }
    // 410 says the stream ended; a service from before that answered 404 for it as for a thread that is gone, and only the body told them apart.
    const streamGone = answer.status === 410 || (answer.status === 404 && /\bstream\b/i.test(answer.message));
    if (answer.status === 0 || streamGone) {
      this.drop();
      return;
    }
    const reason =
      answer.status >= 500
        ? "unavailable"
        : answer.status === 404
          ? "not_found"
          : answer.status === 403
            ? "forbidden"
            : answer.status === 401
              ? "unauthorized"
              : "refused";
    this.topics.delete(topic.topic);
    const unsupported = answer.status === 400 && answer.message === "That topic is not valid.";
    topic.sinks.forEach((sink) => {
      if (unsupported && sink.unsupportedTopic) sink.unsupportedTopic();
      else sink.closed(reason);
    });
    if (this.topics.size === 0 && this.waiting.size === 0) this.close();
  }

  /** The current stream is unusable: close it and reconnect with backoff. */
  private drop() {
    this.controller?.abort();
    this.controller = null;
    this.streamId = null;
    if (this.stable !== undefined) clearTimeout(this.stable);
    this.stable = undefined;
    this.topics.forEach((topic) => {
      topic.sent = false;
      topic.sinks.forEach((sink) => sink.status("down"));
    });
    // Follows, or callers still waiting to learn whether the service has the stream, are the reason to try again.
    if ((this.topics.size === 0 && this.waiting.size === 0) || this.timer !== undefined) return;
    const delay = BACKOFF_MS[Math.min(this.attempt, BACKOFF_MS.length - 1)] ?? 8000;
    this.attempt += 1;
    this.timer = setTimeout(() => {
      this.timer = undefined;
      void this.connect();
    }, delay);
  }

  /** The service will not give this window a stream: every follow ends, and nothing retries until a follow starts again. */
  private refuse(reason: string) {
    this.controller = null;
    this.streamId = null;
    this.failed = reason;
    const topics = [...this.topics.values()];
    this.topics.clear();
    this.close();
    topics.forEach((topic) => topic.sinks.forEach((sink) => sink.closed(reason)));
    this.settle("unknown");
  }

  /**
   * The service has no room for another shared stream (429): the follows still waiting for the answer run on their own old
   * streams, those already on the hub end, and a later follow asks again after a while.
   */
  private noRoom() {
    this.controller = null;
    const held = [...this.topics.values()];
    this.topics.clear();
    this.close();
    if (this.limited !== undefined) clearTimeout(this.limited);
    this.limited = setTimeout(() => {
      this.limited = undefined;
      this.support = "unknown";
    }, LIMITED_MS);
    this.settle("no");
    held.forEach((topic) => topic.sinks.forEach((sink) => sink.closed("rate_limited")));
  }

  private async connect() {
    if (this.controller || this.support === "no") return;
    const controller = new AbortController();
    this.controller = controller;
    try {
      const response = await fetch(serviceUrl("/api/stream"), {
        signal: controller.signal,
        credentials: "same-origin",
        headers: { ...authHeaders(), Accept: "text/event-stream" },
      });
      if ([404, 405, 501].includes(response.status)) {
        this.controller = null;
        this.settle("no");
        return;
      }
      if (response.status === 401 || response.status === 403) {
        this.refuse(response.status === 401 ? "unauthorized" : "forbidden");
        return;
      }
      if (response.status === 429) {
        this.noRoom();
        return;
      }
      if (!response.ok || !response.body) throw new Error("no stream");
      const parser = new SseParser();
      const reader = response.body.pipeThrough(new TextDecoderStream()).getReader();
      for (;;) {
        const { value, done } = await reader.read();
        if (done) break;
        this.read(controller, parser.push(value));
      }
    } catch {
      // Retried below, unless this stream was stopped.
    }
    if (controller.signal.aborted || this.controller !== controller) return;
    this.drop();
  }

  private read(controller: AbortController, datas: string[]) {
    const batches = new Map<string, Item[]>();
    /** Hands a topic's frames to its follows, each skipping what it already holds. */
    const deliver = (name: string) => {
      const items = batches.get(name);
      batches.delete(name);
      const topic = this.topics.get(name);
      if (!items || !topic || controller.signal.aborted) return;
      topic.sinks.forEach((sink) => {
        const held = sink.lastSeq?.();
        const fresh = items.filter((item) => held === undefined || item.seq === null || item.seq > held);
        if (fresh.length === 0) return;
        sink.status("live");
        sink.frames(fresh.map((item) => item.event), fresh.map((item) => item.seq));
      });
    };
    for (const data of datas) {
      let frame: unknown;
      try {
        frame = JSON.parse(data);
      } catch {
        continue; // A keep-alive or a frame this version cannot read carries nothing.
      }
      if (typeof frame !== "object" || frame === null) continue;
      const record = frame as Record<string, unknown>;
      if (typeof record["stream_id"] === "string") {
        if (this.support === "unknown") this.settle("yes");
        this.streamId = record["stream_id"];
        const nextEpoch = typeof record["epoch"] === "string" ? record["epoch"] : null;
        this.streamEpoch = nextEpoch;
        if (this.epoch === null) this.epoch = nextEpoch;
        if (this.stable !== undefined) clearTimeout(this.stable);
        this.stable = setTimeout(() => {
          this.attempt = 0;
        }, STABLE_MS);
        this.topics.forEach((topic) => this.subscribe(topic));
        continue;
      }
      const topic = typeof record["topic"] === "string" ? this.topics.get(record["topic"]) : undefined;
      if (!topic) continue;
      const control = record["control"];
      if (control === "resync" || control === "closed") deliver(topic.topic);
      if (control === "resync") {
        // The replay point is gone: each follow forgets what it holds, and the topic starts again from 0.
        topic.fromStart = true;
        if (this.streamEpoch !== null) this.epoch = this.streamEpoch;
        topic.sinks.forEach((sink) => sink.resync?.());
        topic.sent = false;
        this.subscribe(topic);
      } else if (control === "closed") {
        this.topics.delete(topic.topic);
        const reason = typeof record["reason"] === "string" ? record["reason"] : "closed";
        topic.sinks.forEach((sink) => sink.closed(reason));
        if (this.topics.size === 0 && this.waiting.size === 0) this.close();
      } else if ("event" in record) {
        const list = batches.get(topic.topic) ?? [];
        list.push({ seq: typeof record["seq"] === "number" ? record["seq"] : null, event: record["event"] });
        batches.set(topic.topic, list);
      }
    }
    for (const name of [...batches.keys()]) deliver(name);
  }

  /** For tests: forget every follow, close the stream and the answer about the service. */
  reset() {
    this.close();
    this.topics.clear();
    this.support = "unknown";
    this.epoch = null;
    this.streamEpoch = null;
    this.failed = null;
    this.waiting.clear();
    this.chains.clear();
    if (this.limited !== undefined) clearTimeout(this.limited);
    this.limited = undefined;
  }

  /** For tests of a follow's own old stream: the service is taken as having no shared one. */
  noStream() {
    this.reset();
    this.support = "no";
  }

  /** For tests. */
  get streams(): number {
    return this.controller ? 1 : 0;
  }
}

const hub = new Hub();

/** Follows one topic on the window's single stream, or runs `legacy` (the follow's own old stream) when the service has none. */
export const followTopic = (topic: string, sink: HubSink, legacy: () => () => void): (() => void) => hub.follow(topic, sink, legacy);
/** Requests a catch-up replay from the topic's current lastSeq on the shared stream, if active. */
export const resubscribeTopic = (topic: string): void => hub.resubscribe(topic);

export const resetStreamHub = () => hub.reset();
export const withoutSharedStream = () => hub.noStream();
export const openHubStreams = (): number => hub.streams;
