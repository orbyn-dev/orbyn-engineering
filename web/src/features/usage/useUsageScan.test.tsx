import { act, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { resetStreamHub } from "../../api/streamHub";
import { api } from "./api";
import { USAGE_SCAN_POLL_MS, useUsageScan } from "./useUsageScan";

const encoder = new TextEncoder();
const progress = (done: number, total: number, running = true) => ({
  running,
  engines: [{ engine: "claude", files_done: done, files_total: total }],
});

/** A stand-in for the window stream: GET /api/stream sends a hello and accepts pushed topic frames. */
function streamService() {
  const topics: string[] = [];
  let push: (event: unknown) => void = () => undefined;
  vi.stubGlobal("fetch", async (input: string, init?: RequestInit) => {
    if (init?.method === "POST") {
      if (input.endsWith("/subscribe")) {
        const body = JSON.parse(String(init.body)) as { topic: string };
        topics.push(body.topic);
      }
      return new Response(null, { status: 204 });
    }
    if (input === "/api/stream") {
      const body = new ReadableStream<Uint8Array>({
        start(controller) {
          const send = (event: unknown) => controller.enqueue(encoder.encode(`data: ${JSON.stringify(event)}\n\n`));
          push = (event) => send({ topic: "usage-scan", seq: null, event });
          init?.signal?.addEventListener("abort", () => controller.error(new DOMException("Aborted", "AbortError")));
          send({ stream_id: "st1", version: 1 });
        },
      });
      return new Response(body, { status: 200 });
    }
    throw new Error(`unexpected ${input}`);
  });
  return { topics, push: (event: unknown) => push(event) };
}

beforeEach(() => {
  resetStreamHub();
  vi.restoreAllMocks();
});
afterEach(() => {
  resetStreamHub();
  vi.restoreAllMocks();
});

it("usage-scan: follows the pushed progress and stops polling once the window stream is live", async () => {
  const service = streamService();
  const usageScan = vi.spyOn(api, "usageScan").mockResolvedValue(progress(0, 0, false));
  const { result, unmount } = renderHook(() => useUsageScan(true));
  await waitFor(() => expect(service.topics).toContain("usage-scan"));
  await act(async () => { service.push(progress(212, 412)); });
  await waitFor(() => expect(result.current).toEqual({ done: 212, total: 412 }));

  const calls = usageScan.mock.calls.length;
  await act(async () => { await new Promise((resolve) => setTimeout(resolve, USAGE_SCAN_POLL_MS + 100)); });
  expect(usageScan).toHaveBeenCalledTimes(calls);

  await act(async () => { service.push(progress(300, 412)); });
  await waitFor(() => expect(result.current).toEqual({ done: 300, total: 412 }));
  await act(async () => { service.push(progress(412, 412, false)); });
  await waitFor(() => expect(result.current).toBeNull());
  expect(api.usageScan).toHaveBeenCalledTimes(calls);
  unmount();
});
