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
  /** The payloads that arrived in one network chunk, in order. */
  frames(payloads: unknown[]): void;
  status(status: HubStatus): void;
  /** The service ended this follow for good (`not_found`, `forbidden`). */
  closed(reason: string): void;
  /** The highest seq the caller holds; sent as `last_seq` on every (re)subscribe. */
  lastSeq?(): number;
}

const BACKOFF_MS = [500, 1000, 2000, 4000, 8000];

/** One topic on the stream, shared by every follow of it. */
interface Topic {
  topic: string;
  sinks: Set<HubSink>;
  /** The subscribe has been sent on the current stream. */
  sent: boolean;
  /** Replay from 0 on the next subscribe (after a resync). */
  fromStart: boolean;
}

type Support = "unknown" | "yes" | "no";

class Hub {
  private support: Support = "unknown";
  private readonly topics = new Map<string, Topic>();
  private controller: AbortController | null = null;
  private streamId: string | null = null;
  private timer: ReturnType<typeof setTimeout> | undefined;
  private attempt = 0;
  private waiting = new Set<() => void>();

  /** Resolves once the service has said whether it offers the stream. A transient failure retries and leaves callers waiting. */
  private async probe(): Promise<void> {
    this.ensureConnected();
    await new Promise<void>((resolve) => this.waiting.add(resolve));
  }

  private settle(support: "yes" | "no") {
    this.support = support;
    const waiting = [...this.waiting];
    this.waiting.clear();
    waiting.forEach((resolve) => resolve());
  }

  follow(topicName: string, sink: HubSink, legacy: () => () => void): () => void {
    let stopped = false;
    let stop: (() => void) | null = null;
    const start = () => {
      if (stopped) return;
      if (this.support === "no") {
        stop = legacy();
        return;
      }
      let topic = this.topics.get(topicName);
      if (!topic) {
        topic = { topic: topicName, sinks: new Set(), sent: false, fromStart: false };
        this.topics.set(topicName, topic);
      }
      const joined = topic;
      const late = joined.sent && sink.lastSeq !== undefined;
      joined.sinks.add(sink);
      sink.status("connecting");
      this.ensureConnected();
      if (late && this.streamId !== null) {
        // A second follow of a live topic may hold less than the first: subscribe again from the lowest seq (a log ingests by seq).
        void this.resubscribe(joined);
      } else if (joined.sent) {
        sink.status("live");
      } else if (this.streamId !== null) {
        void this.subscribe(joined);
      }
      stop = () => this.leave(joined, sink);
    };
    if (this.support === "unknown") {
      void this.probe().then(() => {
        start();
        if (this.topics.size === 0) this.close();
      });
    } else {
      start();
    }
    return () => {
      stopped = true;
      stop?.();
      stop = null;
    };
  }

  private leave(topic: Topic, sink: HubSink) {
    topic.sinks.delete(sink);
    if (topic.sinks.size > 0 || this.topics.get(topic.topic) !== topic) return;
    this.topics.delete(topic.topic);
    if (topic.sent && this.streamId !== null) void this.post(`/api/stream/${encodeURIComponent(this.streamId)}/unsubscribe`, { topic: topic.topic });
    if (this.topics.size === 0) this.close();
  }

  private close() {
    this.controller?.abort();
    this.controller = null;
    this.streamId = null;
    if (this.timer !== undefined) clearTimeout(this.timer);
    this.timer = undefined;
    this.attempt = 0;
  }

  private ensureConnected() {
    if (this.controller || this.timer !== undefined || this.support === "no") return;
    void this.connect();
  }

  private async post(path: string, body: unknown): Promise<boolean> {
    try {
      const response = await fetch(serviceUrl(path), {
        method: "POST",
        credentials: "same-origin",
        headers: { ...authHeaders(), "Content-Type": "application/json" },
        body: JSON.stringify(body),
      });
      return response.ok;
    } catch {
      return false;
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

  private async subscribe(topic: Topic) {
    const id = this.streamId;
    if (id === null || topic.sent) return;
    topic.sent = true;
    const lastSeq = this.fromSeq(topic);
    topic.fromStart = false;
    const ok = await this.post(`/api/stream/${encodeURIComponent(id)}/subscribe`, { topic: topic.topic, last_seq: lastSeq });
    if (this.streamId !== id || this.topics.get(topic.topic) !== topic) return;
    // A refused subscribe (the stream is gone, 404) is a broken stream: connect again, which subscribes everything anew.
    if (!ok) this.drop();
    else topic.sinks.forEach((sink) => sink.status("live"));
  }

  private async resubscribe(topic: Topic) {
    const id = this.streamId;
    if (id === null) return;
    topic.sent = false;
    await this.post(`/api/stream/${encodeURIComponent(id)}/unsubscribe`, { topic: topic.topic });
    if (this.streamId === id && this.topics.get(topic.topic) === topic) await this.subscribe(topic);
  }

  /** The current stream is unusable: close it and reconnect with backoff. */
  private drop() {
    this.controller?.abort();
    this.controller = null;
    this.streamId = null;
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
    const batches = new Map<string, unknown[]>();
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
        this.attempt = 0;
        this.topics.forEach((topic) => void this.subscribe(topic));
        continue;
      }
      const topic = typeof record["topic"] === "string" ? this.topics.get(record["topic"]) : undefined;
      if (!topic) continue;
      const control = record["control"];
      if (control === "resync") {
        // The replay point is gone: subscribe again from the start.
        topic.fromStart = true;
        void this.resubscribe(topic);
      } else if (control === "closed") {
        this.topics.delete(topic.topic);
        const reason = typeof record["reason"] === "string" ? record["reason"] : "closed";
        topic.sinks.forEach((sink) => sink.closed(reason));
        if (this.topics.size === 0) this.close();
      } else if ("event" in record) {
        const list = batches.get(topic.topic) ?? [];
        list.push(record["event"]);
        batches.set(topic.topic, list);
      }
    }
    for (const [name, payloads] of batches) {
      const topic = this.topics.get(name);
      if (!topic || controller.signal.aborted) continue;
      topic.sinks.forEach((sink) => {
        sink.status("live");
        sink.frames(payloads);
      });
    }
  }

  /** For tests: forget every follow, close the stream and the answer about the service. */
  reset() {
    this.close();
    this.topics.clear();
    this.support = "unknown";
    this.waiting.clear();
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

export const resetStreamHub = () => hub.reset();
export const withoutSharedStream = () => hub.noStream();
export const openHubStreams = (): number => hub.streams;
