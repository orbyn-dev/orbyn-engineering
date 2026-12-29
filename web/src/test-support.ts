/** Serves the mock API through a stubbed fetch, including a live SSE stream. */
import { fireEvent } from "@testing-library/react";
import { vi } from "vitest";
import type { Thread } from "./api/types";
import { withoutSharedStream } from "./api/streamHub";
import { createMockApi, type MockApi } from "../mock/api";

export function installMockFetch(options: { stepMs?: number } = {}): MockApi {
  const mock = createMockApi({ stepMs: options.stepMs ?? 0 });
  const encoder = new TextEncoder();
  // The mock offers no shared stream, so every follow runs on its own old one.
  withoutSharedStream();

  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: string, init?: RequestInit) => {
      const method = init?.method ?? "GET";
      if (
        input.startsWith("/api/engines/update-events") ||
        input.startsWith("/api/environment/events") ||
        input.startsWith("/api/shell/events")
      ) {
        // The mock pushes neither engine updates, environment themes nor shell events, so the stream stays open and quiet.
        // The shell stream must not fall through to the mock's `/api/shell` status: a 200 that ends at once is a stream that
        // keeps dropping, and once its retry backoff passes 2 s the page hears "everything changed" and reads every
        // folder again, a second read of a folder a slow test had already read.
        const body = new ReadableStream<Uint8Array>({
          start(controller) {
            init?.signal?.addEventListener("abort", () =>
              controller.error(new DOMException("Aborted", "AbortError")),
            );
          },
        });
        return new Response(body, { status: 200 });
      }
      if (method === "GET" && /^\/api\/voice\/live\/stream(?:$|\?)/.test(input)) {
        let stop = () => {};
        const body = new ReadableStream<Uint8Array>({
          start(controller) {
            controller.enqueue(
              encoder.encode(`event: status\ndata: ${JSON.stringify(mock.plugins.liveSnapshot())}\n\n`),
            );
            stop = mock.plugins.subscribeLiveVoice((frame) => {
              controller.enqueue(
                encoder.encode(`event: ${frame.event}\ndata: ${JSON.stringify(frame.data)}\n\n`),
              );
            });
            init?.signal?.addEventListener("abort", () => {
              stop();
              controller.error(new DOMException("Aborted", "AbortError"));
            });
          },
          cancel: () => stop(),
        });
        return new Response(body, {
          status: 200,
          headers: { "Content-Type": "text/event-stream" },
        });
      }
      if (method === "GET" && /^\/api\/voice\/stream(?:$|\?)/.test(input)) {
        let stop = () => {};
        const body = new ReadableStream<Uint8Array>({
          start(controller) {
            controller.enqueue(
              encoder.encode(`event: status\ndata: ${JSON.stringify(mock.plugins.voiceSnapshot())}\n\n`),
            );
            stop = mock.plugins.subscribeVoice((frame) => {
              controller.enqueue(
                encoder.encode(`event: ${frame.event}\ndata: ${JSON.stringify(frame.data)}\n\n`),
              );
            });
            init?.signal?.addEventListener("abort", () => {
              stop();
              controller.error(new DOMException("Aborted", "AbortError"));
            });
          },
          cancel: () => stop(),
        });
        return new Response(body, {
          status: 200,
          headers: { "Content-Type": "text/event-stream" },
        });
      }
      const events = /^\/api\/threads\/([^/?]+)\/events/.exec(input);
      if (events) {
        const id = decodeURIComponent(events[1] ?? "");
        const header = new Headers(init?.headers).get("Last-Event-ID");
        const status = mock.handle("GET", "/api/info");
        if (status.status >= 400) {
          return new Response(JSON.stringify(status.body), { status: status.status });
        }
        let stop = () => {};
        const body = new ReadableStream<Uint8Array>({
          start(controller) {
            const send = (event: { seq: number }) =>
              controller.enqueue(encoder.encode(`id: ${event.seq}\ndata: ${JSON.stringify(event)}\n\n`));
            for (const event of mock.events(id, Number(header ?? 0))) send(event);
            stop = mock.subscribe(id, send);
            init?.signal?.addEventListener("abort", () => {
              stop();
              controller.error(new DOMException("Aborted", "AbortError"));
            });
          },
          cancel: () => stop(),
        });
        return new Response(body, { status: 200 });
      }
      const body = typeof init?.body === "string" ? (JSON.parse(init.body) as unknown) : undefined;
      const result = mock.handle(method, input, body, new Headers(init?.headers).get("x-orbyn-confirm") ?? undefined);
      return new Response(result.body === undefined ? null : JSON.stringify(result.body), {
        status: result.status,
      });
    }),
  );
  return mock;
}

/**
 * Makes `matchMedia` answer the width queries as a window this wide would, and sets
 * `innerWidth`. The test setup restores the plain stub after each test.
 */
export function setViewportWidth(width: number) {
  Object.defineProperty(window, "innerWidth", { configurable: true, writable: true, value: width });
  vi.stubGlobal("matchMedia", (query: string) => {
    const max = /\(max-width:\s*(\d+)px\)/.exec(query);
    const min = /\(min-width:\s*(\d+)px\)/.exec(query);
    const matches = max ? width <= Number(max[1]) : min ? width >= Number(min[1]) : false;
    return {
      matches,
      media: query,
      onchange: null,
      addEventListener: () => undefined,
      removeEventListener: () => undefined,
      addListener: () => undefined,
      removeListener: () => undefined,
      dispatchEvent: () => false,
    };
  });
}

/** Windows reports Ctrl+Alt alongside AltGraph when typing a layout-specific character. */
export function fireAltGr(key: string, code: string): KeyboardEvent {
  const event = new KeyboardEvent("keydown", { key, code, ctrlKey: true, altKey: true, cancelable: true });
  vi.spyOn(event, "getModifierState").mockImplementation(name => name === "AltGraph");
  fireEvent(window, event);
  return event;
}

export type TauriInvoke = (command: string, args?: Record<string, unknown>) => unknown;

/** Installs or clears `window.__TAURI_INTERNALS__` for desktop bridge tests. */
export function withTauriBridge(invoke?: TauriInvoke) {
  const win = window as unknown as { __TAURI_INTERNALS__?: { invoke: TauriInvoke } };
  if (invoke) win.__TAURI_INTERNALS__ = { invoke };
  else delete win.__TAURI_INTERNALS__;
}

/** Builds a complete `ThreadLifecycle` fixture with optional overrides. */
export function makeLifecycle(
  patch: Partial<NonNullable<Thread["lifecycle"]>> = {},
): NonNullable<Thread["lifecycle"]> {
  return {
    pinned_at: null,
    archived_at: null,
    settled_at: null,
    snoozed_until: null,
    unread: false,
    auto_settle: null,
    position: 0,
    parent_thread_id: null,
    relation: null,
    permission_mode: "supervised",
    ...patch,
  };
}
