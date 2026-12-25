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
  /** Runs on reconnect before buffered live SSE deltas are drained, so persisted state reconciles first. */
  onReconnect?(): Promise<void> | void;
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
  let reconciling = false;
  let reconcileToken = 0;
  let buffered: WireThreadEvent[] = [];
  let retryTimer: ReturnType<typeof setTimeout> | undefined;
  let stopTopic: (() => void) | undefined;

  const clearRetryTimer = () => {
    if (retryTimer !== undefined) {
      clearTimeout(retryTimer);
      retryTimer = undefined;
    }
  };

  const startReconcile = () => {
    clearRetryTimer();
    if (!handlers.onReconnect) {
      reconnecting = false;
      handlers.onStatus("live");
      return;
    }
    reconnecting = false;
    if (reconciling) return;
    reconciling = true;
    const token = ++reconcileToken;
    void Promise.resolve()
      .then(() => handlers.onReconnect?.())
      .then(
        () => {
          if (stopped || token !== reconcileToken) return;
          reconciling = false;
          attempt = 0;
          const pending = buffered;
          buffered = [];
          if (pending.length > 0) {
            const reconciled = handlers.lastSeq();
            const fresh = pending
              .filter((event) => event.seq > reconciled)
              .sort((a, b) => a.seq - b.seq);
            if (fresh.length > 0) handlers.onEvents(fresh);
          }
          handlers.onStatus("live");
        },
        (error) => {
          if (stopped || token !== reconcileToken) return;
          reconciling = false;
          reconnecting = true;
          console.warn("[sse] reconnect reconciliation failed", error);
          handlers.onStatus("reconnecting");
          const delay = BACKOFF_MS[Math.min(attempt, BACKOFF_MS.length - 1)] ?? 8000;
          attempt += 1;
          retryTimer = setTimeout(() => {
            retryTimer = undefined;
            if (!stopped && reconnecting) startReconcile();
          }, delay);
        },
      );
  };

  const connect = () => {
    clearRetryTimer();
    if (stopped || stopTopic) return;
    stopTopic = followTopic(
      `thread:${threadId}`,
      {
        frames: (events) => {
          if (stopped) return;
          const list = events as WireThreadEvent[];
          if (reconnecting && handlers.onReconnect) {
            buffered.push(...list);
            if (retryTimer === undefined) startReconcile();
            return;
          }
          if (reconciling) {
            buffered.push(...list);
            return;
          }
          handlers.onEvents(list);
        },
        status: (status) => {
          if (stopped) return;
          if (status === "live") {
            if (reconnecting) {
              if (retryTimer === undefined) {
                attempt = 0;
                startReconcile();
              }
              return;
            }
            attempt = 0;
            if (!reconciling) handlers.onStatus("live");
            return;
          }
          if (status === "down") {
            clearRetryTimer();
            reconcileToken += 1;
            reconciling = false;
            buffered = [];
            reconnecting = true;
            handlers.onStatus("reconnecting");
            return;
          }
          if (!reconnecting && !reconciling) handlers.onStatus("connecting");
        },
        closed: (reason) => {
          stopTopic = undefined;
          if (stopped) return;
          clearRetryTimer();
          reconcileToken += 1;
          reconciling = false;
          buffered = [];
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
        resync: () => {
          if (stopped) return;
          buffered = [];
          handlers.onResync?.();
        },
        lastSeq: handlers.lastSeq,
      },
      () => followThreadOnItsOwn(threadId, handlers),
    );
  };

  connect();
  return () => {
    stopped = true;
    reconcileToken += 1;
    reconciling = false;
    buffered = [];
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
            const parsed: unknown = JSON.parse(data);
            if (typeof parsed === "object" && parsed !== null && "reason" in parsed && !("event" in parsed)) {
              handlers.onResync?.();
              continue;
            }
            events.push(parsed as WireThreadEvent);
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
