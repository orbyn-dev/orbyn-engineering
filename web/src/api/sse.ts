import { serviceUrl } from "./origin";
import { ApiFailure, authHeaders } from "./client";
import type { WireThreadEvent } from "./types";
import { followTopic } from "./streamHub";

import { SseParser } from "./sseParser";

export { SseParser };

export type StreamStatus = "connecting" | "live" | "reconnecting" | "failed";

export interface StreamHandlers {
  /** Called once per network chunk so replay renders in batches. */
  onEvents(events: WireThreadEvent[]): void;
  onStatus(status: StreamStatus, failure?: ApiFailure): void;
  /** The highest seq this client holds, read on every (re)connect. */
  lastSeq(): number;
  /** The service's log is another one than the client holds (shared stream only): forget the held log, the replay starts over. */
  onResync?(): void;
}

const BACKOFF_MS = [500, 1000, 2000, 4000, 8000];

/**
 * Follows a thread's event log. Uses fetch rather than EventSource so the token
 * stays out of the URL and `Last-Event-ID` can carry the client's own position
 * across every kind of reconnect. Returns a stop function.
 */
export function followThread(threadId: string, handlers: StreamHandlers): () => void {
  let stopped = false;
  let attempt = 0;
  let reconnecting = false;
  let retryTimer: ReturnType<typeof setTimeout> | undefined;
  let stopTopic: (() => void) | undefined;

  const connect = () => {
    if (retryTimer !== undefined) {
      clearTimeout(retryTimer);
      retryTimer = undefined;
    }
    if (stopped || stopTopic) return;
    stopTopic = followTopic(
      `thread:${threadId}`,
      {
        frames: (events) => {
          if (!stopped) handlers.onEvents(events as WireThreadEvent[]);
        },
        status: (status) => {
          if (stopped) return;
          if (status === "live") {
            attempt = 0;
            reconnecting = false;
            handlers.onStatus("live");
            return;
          }
          if (status === "down") {
            reconnecting = true;
            handlers.onStatus("reconnecting");
            return;
          }
          if (!reconnecting) handlers.onStatus("connecting");
        },
        closed: (reason) => {
          stopTopic = undefined;
          if (stopped) return;
          if (reason === "unavailable") {
            reconnecting = true;
            handlers.onStatus("reconnecting");
            const delay = BACKOFF_MS[Math.min(attempt, BACKOFF_MS.length - 1)] ?? 8000;
            attempt += 1;
            retryTimer = setTimeout(() => {
              retryTimer = undefined;
              connect();
            }, delay);
            return;
          }
          const status = reason === "unauthorized" ? 401 : reason === "forbidden" ? 403 : reason === "rate_limited" ? 429 : 404;
          handlers.onStatus("failed", new ApiFailure(`http_${status}`, "This thread can't be read.", status));
        },
        resync: handlers.onResync,
        lastSeq: handlers.lastSeq,
      },
      () => followThreadOnItsOwn(threadId, handlers),
    );
  };

  connect();
  return () => {
    stopped = true;
    if (retryTimer !== undefined) {
      clearTimeout(retryTimer);
      retryTimer = undefined;
    }
    stopTopic?.();
    stopTopic = undefined;
  };
}

/** A thread's own stream, for a service that has no shared stream. */
function followThreadOnItsOwn(threadId: string, handlers: StreamHandlers): () => void {
  const controller = new AbortController();
  let attempt = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;

  const retry = () => {
    handlers.onStatus("reconnecting");
    const delay = BACKOFF_MS[Math.min(attempt, BACKOFF_MS.length - 1)] ?? 8000;
    attempt += 1;
    timer = setTimeout(() => void connect(), delay);
  };

  const connect = async () => {
    const seq = handlers.lastSeq();
    try {
      const response = await fetch(serviceUrl(`/api/threads/${encodeURIComponent(threadId)}/events`), {
        signal: controller.signal,
        credentials: "same-origin",
        headers: {
          ...authHeaders(),
          Accept: "text/event-stream",
          ...(seq > 0 ? { "Last-Event-ID": String(seq) } : {}),
        },
      });
      if (response.status === 401 || response.status === 403 || response.status === 404) {
        handlers.onStatus(
          "failed",
          new ApiFailure(`http_${response.status}`, "This thread can't be read.", response.status),
        );
        return;
      }
      if (!response.ok || !response.body) {
        retry();
        return;
      }
      handlers.onStatus("live");
      attempt = 0;
      const parser = new SseParser();
      const reader = response.body.pipeThrough(new TextDecoderStream()).getReader();
      for (;;) {
        const { value, done } = await reader.read();
        if (done) break;
        const events: WireThreadEvent[] = [];
        for (const data of parser.push(value)) {
          try {
            events.push(JSON.parse(data) as WireThreadEvent);
          } catch {
            // A frame that is not JSON (a comment-like keep-alive) carries nothing.
          }
        }
        if (events.length > 0) handlers.onEvents(events);
      }
      if (!controller.signal.aborted) retry();
    } catch {
      if (!controller.signal.aborted) retry();
    }
  };

  handlers.onStatus("connecting");
  void connect();
  return () => {
    controller.abort();
    if (timer !== undefined) clearTimeout(timer);
  };
}
