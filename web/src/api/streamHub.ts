import { authHeaders } from "./client";
import { serviceUrl } from "./origin";
import { SseParser } from "./sseParser";

/**
 * One event stream per window (GET /api/stream), with every follow a subscription on it, so a window holds one of the
 * browser's 6 HTTP/1.1 connections per host for its events instead of one per follow. A service that does not offer the
 * route (404, 405 or 501) leaves each follow on its own old stream: `follow` runs the caller's `legacy` instead.
 *
 * Wire (output/harness-crew/design-sse-stream-cap-2026-12-02.md):
 * - the stream's first frame is `{"stream_id": "..."}`; after it the hub POSTs `/api/stream/{id}/subscribe` for every follow
 *   with `{sub, topic, last_seq}` and `/unsubscribe` with `{sub}`;
 * - a frame for a follow is `{sub, seq?, event}`, or `{sub, control: "resync"}` (the replay point is gone: subscribe again
 *   from 0), or `{sub, control: "closed", reason}` (the follow ends and does not come back).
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

interface Sub {
  id: string;
  topic: string;
  sink: HubSink;
  /** The subscribe has been sent on the current stream. */
  sent: boolean;
  /** Replay from 0 on the next subscribe (after a resync). */
  fromStart: boolean;
}

type Support = "unknown" | "yes" | "no";

class Hub {
  private support: Support = "unknown";
  private readonly subs = new Map<string, Sub>();
  private controller: AbortController | null = null;
  private streamId: string | null = null;
  private timer: ReturnType<typeof setTimeout> | undefined;
  private attempt = 0;
  private counter = 0;
  private waiting = new Set<() => void>();

  /** Resolves once the service has said whether it offers the stream. A transient failure retries and leaves callers waiting. */
  private async probe(): Promise<void> {
    // The probe is the stream itself: connect() sets `support` from its first answer.
    this.ensureConnected();
    await new Promise<void>((resolve) => {
      const done = () => resolve();
      this.waiting.add(done);
    });
  }

  private settle(support: "yes" | "no") {
    this.support = support;
    const waiting = [...this.waiting];
    this.waiting.clear();
    waiting.forEach((resolve) => resolve());
  }

  follow(topic: string, sink: HubSink, legacy: () => () => void): () => void {
    let stopped = false;
    let stop: (() => void) | null = null;
    const start = () => {
      if (stopped) return;
      if (this.support === "no") {
        stop = legacy();
        return;
      }
      const sub: Sub = { id: `s${(this.counter += 1)}`, topic, sink, sent: false, fromStart: false };
      this.subs.set(sub.id, sub);
      sink.status("connecting");
      this.ensureConnected();
      if (this.streamId !== null) void this.subscribe(sub);
      stop = () => this.unsubscribe(sub);
    };
    if (this.support === "unknown") {
      void this.probe().then(() => {
        start();
        if (this.subs.size === 0) this.close();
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

  private unsubscribe(sub: Sub) {
    if (!this.subs.delete(sub.id)) return;
    if (sub.sent && this.streamId !== null) void this.post(`/api/stream/${encodeURIComponent(this.streamId)}/unsubscribe`, { sub: sub.id });
    if (this.subs.size === 0) this.close();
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

  private async subscribe(sub: Sub) {
    const id = this.streamId;
    if (id === null || sub.sent) return;
    sub.sent = true;
    const lastSeq = sub.fromStart ? 0 : (sub.sink.lastSeq?.() ?? 0);
    sub.fromStart = false;
    const ok = await this.post(`/api/stream/${encodeURIComponent(id)}/subscribe`, { sub: sub.id, topic: sub.topic, last_seq: lastSeq });
    if (this.streamId !== id || !this.subs.has(sub.id)) return;
    // A refused subscribe (the stream is gone, 404) is a broken stream: connect again, which subscribes everything anew.
    if (!ok) this.drop();
    else sub.sink.status("live");
  }

  /** The current stream is unusable: close it and reconnect with backoff. */
  private drop() {
    this.controller?.abort();
    this.controller = null;
    this.streamId = null;
    this.subs.forEach((sub) => {
      sub.sent = false;
      sub.sink.status("down");
    });
    // Follows, or callers still waiting to learn whether the service has the stream, are the reason to try again.
    if ((this.subs.size === 0 && this.waiting.size === 0) || this.timer !== undefined) return;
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
        // Everything waiting for the answer starts on the old streams; follows already subscribed cannot exist here.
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
        this.subs.forEach((sub) => void this.subscribe(sub));
        continue;
      }
      const sub = typeof record["sub"] === "string" ? this.subs.get(record["sub"]) : undefined;
      if (!sub) continue;
      const control = record["control"];
      if (control === "resync") {
        // The replay point is gone: subscribe again from the start. Unsubscribing first keeps the service to one follow per id.
        sub.fromStart = true;
        sub.sent = false;
        void this.post(`/api/stream/${encodeURIComponent(this.streamId ?? "")}/unsubscribe`, { sub: sub.id }).then(() => this.subscribe(sub));
      } else if (control === "closed") {
        this.subs.delete(sub.id);
        sub.sink.closed(typeof record["reason"] === "string" ? record["reason"] : "closed");
        if (this.subs.size === 0) this.close();
      } else if ("event" in record) {
        const list = batches.get(sub.id) ?? [];
        list.push(record["event"]);
        batches.set(sub.id, list);
      }
    }
    for (const [id, payloads] of batches) {
      const sub = this.subs.get(id);
      if (!sub) continue;
      if (controller.signal.aborted) return;
      sub.sink.status("live");
      sub.sink.frames(payloads);
    }
  }

  /** For tests: forget every follow, close the stream and the answer about the service. */
  reset() {
    this.close();
    this.subs.clear();
    this.support = "unknown";
    this.waiting.clear();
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
export const openHubStreams = (): number => hub.streams;
