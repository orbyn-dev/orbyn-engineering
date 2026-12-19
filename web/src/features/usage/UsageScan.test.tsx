import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { api } from "../../api/client";
import { resetStreamHub, withoutSharedStream } from "../../api/streamHub";
import type { UsageReport, UsageScanProgress } from "../../api/types";
import { MOTION } from "../../lib/motion";
import { UsagePage } from "./UsagePage";
import { USAGE_SCAN_POLL_MS } from "./useUsageScan";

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
