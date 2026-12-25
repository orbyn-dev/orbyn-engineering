import { act, render, renderHook, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { api } from "../../api/client";
import { resetStreamHub, withoutSharedStream } from "../../api/streamHub";
import type { UsageReport, UsageScanProgress } from "../../api/types";
import { MOTION } from "../../lib/motion";
import { UsagePage } from "./UsagePage";
import { USAGE_SCAN_POLL_MS, useUsageScan } from "./useUsageScan";

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((yes) => { resolve = yes; });
  return { promise, resolve };
}

const report = (tokens: number, history_path: string | null = "~/.claude/projects"): UsageReport => ({
  host_id: "local", scanned_at: new Date().toISOString(),
  engines: [{ engine: "claude", status: "scanned", files_scanned: 388, files_skipped: 3, history_path,
    models: [{ model: "local-model", input_tokens: tokens, output_tokens: 0, cache_read_tokens: 0, cache_write_tokens: 0,
      estimated_cost: null, cost_split: null, tiers: [{ tier: "standard", tokens, estimated_cost: null }], unpriced_tokens: tokens, days: [] }],
    days: [] }],
});

const progress = (done: number, total: number, running = true): UsageScanProgress => ({
  running, engines: [{ engine: "claude", files_done: done, files_total: total }],
});

const encoder = new TextEncoder();

/** A stand-in for the window stream: GET /api/stream sends a hello and accepts pushed usage-scan frames. */
function streamService(options: { subscribe?: number } = {}) {
  const topics: string[] = [];
  let push: (event: unknown) => void = () => undefined;
  let end: () => void = () => undefined;
  vi.stubGlobal("fetch", async (input: string, init?: RequestInit) => {
    if (init?.method === "POST") {
      if (input.endsWith("/subscribe")) {
        const body = JSON.parse(String(init.body)) as { topic: string };
        topics.push(body.topic);
        if (options.subscribe) {
          return new Response(JSON.stringify({ code: "invalid_input", message: "That topic is not valid." }), {
            status: options.subscribe,
            headers: { "content-type": "application/json" },
          });
        }
      }
      return new Response(null, { status: 204 });
    }
    if (input === "/api/stream") {
      const body = new ReadableStream<Uint8Array>({
        start(controller) {
          let closed = false;
          const send = (event: unknown) => controller.enqueue(encoder.encode(`data: ${JSON.stringify(event)}\n\n`));
          push = (event) => send({ topic: "usage-scan", seq: null, event });
          end = () => { closed = true; controller.close(); };
          init?.signal?.addEventListener("abort", () => { if (!closed) controller.error(new DOMException("Aborted", "AbortError")); });
          send({ stream_id: "st1", version: 1 });
        },
      });
      return new Response(body, { status: 200 });
    }
    throw new Error(`unexpected ${input}`);
  });
  return { topics, push: (event: unknown) => push(event), end: () => end() };
}

const settle = () => act(async () => { await vi.advanceTimersByTimeAsync(0); });
const tick = () => act(async () => { await vi.advanceTimersByTimeAsync(USAGE_SCAN_POLL_MS); });

beforeEach(() => {
  withoutSharedStream();
  vi.useFakeTimers({ shouldAdvanceTime: true });
  vi.restoreAllMocks();
  vi.spyOn(api, "usage").mockResolvedValue(report(101));
  vi.spyOn(api, "usageScan").mockResolvedValue(progress(0, 0, false));
});
afterEach(() => { vi.useRealTimers(); resetStreamHub(); });

it("usage-env-scanning, usage-scan: asks how far the scan is only while a refresh is pending, and says files done of files total", async () => {
  const refresh = deferred<UsageReport>();
  vi.spyOn(api, "refreshUsage").mockReturnValue(refresh.promise);
  render(<UsagePage />);
  await screen.findByRole("row", { name: /local-model/ });
  await settle();
  expect(api.usageScan).not.toHaveBeenCalled();
  vi.mocked(api.usageScan).mockResolvedValue(progress(212, 412));
  await userEvent.click(screen.getByRole("button", { name: "Scan again" }));
  await settle();
  const line = screen.getByRole("group", { name: "Scan status" });
  expect(line).toHaveTextContent("Scanning this computer … 212 of 412 files");
  expect(line).not.toHaveTextContent("unreadable");
  vi.mocked(api.usageScan).mockResolvedValue(progress(300, 412));
  await tick();
  expect(line).toHaveTextContent("300 of 412 files");
  expect(screen.getByRole("row", { name: /local-model/ })).toHaveTextContent("101");
  await act(async () => refresh.resolve(report(202)));
  expect(screen.getByRole("group", { name: "Scan status" })).toHaveTextContent("388 files read · 3 unreadable");
  const asked = vi.mocked(api.usageScan).mock.calls.length;
  await tick();
  await tick();
  expect(api.usageScan).toHaveBeenCalledTimes(asked);
});

it("usage-scan: keeps the scanned line when no scan is running or the files are not counted yet", async () => {
  const refresh = deferred<UsageReport>();
  vi.spyOn(api, "refreshUsage").mockReturnValue(refresh.promise);
  render(<UsagePage />);
  await screen.findByRole("row", { name: /local-model/ });
  await userEvent.click(screen.getByRole("button", { name: "Scan again" }));
  await settle();
  expect(screen.getByRole("group", { name: "Scan status" })).toHaveTextContent("Scanned this computer");
  vi.mocked(api.usageScan).mockResolvedValue(progress(0, 0));
  await tick();
  expect(screen.getByRole("group", { name: "Scan status" })).toHaveTextContent("Scanned this computer");
});

it("usage-scan: a progress read that fails leaves the line and the figures as they were", async () => {
  const refresh = deferred<UsageReport>();
  vi.spyOn(api, "refreshUsage").mockReturnValue(refresh.promise);
  vi.mocked(api.usageScan).mockRejectedValue(new Error("down"));
  render(<UsagePage />);
  await screen.findByRole("row", { name: /local-model/ });
  await userEvent.click(screen.getByRole("button", { name: "Scan again" }));
  await settle();
  await tick();
  expect(screen.getByRole("group", { name: "Scan status" })).toHaveTextContent("Scanned this computer");
  expect(screen.getByRole("row", { name: /local-model/ })).toHaveTextContent("101");
  expect(screen.getByRole("button", { name: "Scan again" })).toBeDisabled();
});

it("usage-scan: Details names the folder each engine's history is read from, and none for an engine without history", async () => {
  const data = report(5);
  data.engines.push({ engine: "codex", status: "no_history", files_scanned: 0, files_skipped: 0, history_path: null, models: [], days: [] });
  vi.mocked(api.usage).mockResolvedValue(data);
  render(<UsagePage />);
  await userEvent.click(await screen.findByRole("button", { name: "Details" }));
  const details = screen.getByRole("list", { name: "Scan details" });
  expect(details).toHaveTextContent("Claude: 3 files could not be read. Read from ~/.claude/projects.");
  expect(details).toHaveTextContent("Codex: no history on this computer.");
  expect(details).not.toHaveTextContent("Codex: no history on this computer. Read from");
});

it("usage-env-scanning: dims figures only after the 400 ms wait while keeping old figures, and ignores replies for an older period", async () => {
  try {
    const refresh = deferred<UsageReport>();
    vi.spyOn(api, "refreshUsage").mockReturnValue(refresh.promise);
    const { container } = render(<UsagePage />);
    await screen.findByRole("row", { name: /local-model/ });
    const history = container.querySelector<HTMLElement>(".usage-history")!;
    expect(history).not.toHaveAttribute("data-refreshing");

    await userEvent.click(screen.getByRole("button", { name: "Scan again" }));
    await settle();
    // Note: UsagePage dims via useWaited() using MOTION.wait (400 ms), rather than the 150 ms stated in the frame prose.
    await act(async () => { await vi.advanceTimersByTimeAsync(150); });
    expect(history).not.toHaveAttribute("data-refreshing");
    await act(async () => { await vi.advanceTimersByTimeAsync(MOTION.wait); });
    expect(history).toHaveAttribute("data-refreshing", "true");
    expect(screen.getByRole("row", { name: /local-model/ })).toHaveTextContent("101");

    await act(async () => refresh.resolve(report(202)));
    expect(history).not.toHaveAttribute("data-refreshing");
    expect(screen.getByRole("row", { name: /local-model/ })).toHaveTextContent("202");

    const staleRefresh = deferred<UsageReport>();
    vi.mocked(api.refreshUsage).mockReturnValueOnce(staleRefresh.promise);
    await userEvent.click(screen.getByRole("button", { name: "Scan again" }));
    vi.mocked(api.usage).mockResolvedValueOnce(report(77));
    await userEvent.click(screen.getByRole("radio", { name: "7 days" }));
    await waitFor(() => expect(screen.getByRole("row", { name: /local-model/ })).toHaveTextContent("77"));

    await act(async () => staleRefresh.resolve(report(999)));
    expect(screen.getByRole("row", { name: /local-model/ })).toHaveTextContent("77");
  } finally {
    localStorage.removeItem("orbyn.usage.v1");
  }
});

it("usage-scan: follows the pushed progress and stops polling once the window stream is live", async () => {
  resetStreamHub();
  const service = streamService();
  const { result, unmount } = renderHook(() => useUsageScan(true));
  await waitFor(() => expect(service.topics).toContain("usage-scan"));
  await act(async () => { service.push(progress(212, 412)); });
  await waitFor(() => expect(result.current).toEqual({ done: 212, total: 412 }));
  await settle();

  const calls = vi.mocked(api.usageScan).mock.calls.length;
  await act(async () => { await vi.advanceTimersByTimeAsync(USAGE_SCAN_POLL_MS + 100); });
  expect(api.usageScan).toHaveBeenCalledTimes(calls);

  await act(async () => { service.push(progress(300, 412)); });
  await waitFor(() => expect(result.current).toEqual({ done: 300, total: 412 }));
  await act(async () => { service.push(progress(412, 412, false)); });
  await waitFor(() => expect(result.current).toBeNull());
  expect(api.usageScan).toHaveBeenCalledTimes(calls);
  unmount();
});

it("usage-scan: falls back to the timed read when the service refuses the stream topic", async () => {
  resetStreamHub();
  streamService({ subscribe: 400 });
  vi.mocked(api.usageScan).mockResolvedValue(progress(1, 10));
  const { result, unmount } = renderHook(() => useUsageScan(true));
  await settle();
  expect(result.current).toEqual({ done: 1, total: 10 });
  expect(api.usageScan).toHaveBeenCalledTimes(1);

  vi.mocked(api.usageScan).mockResolvedValue(progress(2, 10));
  await tick();
  expect(result.current).toEqual({ done: 2, total: 10 });
  expect(api.usageScan).toHaveBeenCalledTimes(2);
  unmount();
});

it("usage-scan: resumes the timed read when the window stream drops", async () => {
  resetStreamHub();
  const service = streamService();
  vi.mocked(api.usageScan).mockResolvedValue(progress(3, 10));
  const { result, unmount } = renderHook(() => useUsageScan(true));
  await waitFor(() => expect(service.topics).toContain("usage-scan"));
  await act(async () => { service.push(progress(5, 10)); });
  await waitFor(() => expect(result.current).toEqual({ done: 5, total: 10 }));
  await settle();

  const before = vi.mocked(api.usageScan).mock.calls.length;
  vi.mocked(api.usageScan).mockResolvedValue(progress(6, 10));
  await act(async () => { service.end(); });
  await waitFor(() => expect(vi.mocked(api.usageScan).mock.calls.length).toBeGreaterThan(before));
  await waitFor(() => expect(result.current).toEqual({ done: 6, total: 10 }));
  unmount();
});
