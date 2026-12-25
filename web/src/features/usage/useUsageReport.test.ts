import { act, renderHook, waitFor } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { api } from "../../api/client";
import type { UsageReport } from "../../api/types";
import { forgetKept } from "../../lib/keptData";
import type { UsageDays } from "./usageModel";
import { useUsageReport } from "./useUsageReport";
import { useUsageRequests } from "./useUsageRequests";

it("refuses callbacks retained by an old period or a closed page", async () => {
  const report: UsageReport = { host_id: "local", scanned_at: "now", engines: [] };
  const get = vi.spyOn(api, "usage").mockResolvedValue(report);
  const post = vi.spyOn(api, "refreshUsage").mockResolvedValue(report);
  try {
    const hook = renderHook(({ days }: { days: UsageDays }) => useUsageReport(days), { initialProps: { days: 30 as UsageDays } });
    await waitFor(() => expect(hook.result.current.pending).toBe(false));
    const old = hook.result.current;
    hook.rerender({ days: 7 });
    await waitFor(() => expect(hook.result.current.pending).toBe(false));
    hook.rerender({ days: 30 });
    await waitFor(() => expect(hook.result.current.pending).toBe(false));
    await act(async () => { await old.reload(); await old.refresh(); });
    expect(get).toHaveBeenCalledTimes(3);
    expect(get.mock.calls.map(([days]) => days)).toEqual([30, 7, 30]);
    expect(post).not.toHaveBeenCalled();
    const current = hook.result.current;
    hook.unmount();
    await current.reload();
    await current.refresh();
    expect(get).toHaveBeenCalledTimes(3);
    expect(post).not.toHaveBeenCalled();
  } finally {
    vi.restoreAllMocks();
  }
});

it("scopes usage reads, refreshes, and kept reports by device", async () => {
  forgetKept();
  const allReport: UsageReport = { host_id: "mock", scanned_at: "now", engines: [], selected_device: "all" };
  const linuxReport: UsageReport = { host_id: "linux-ws", scanned_at: "now", engines: [], selected_device: "linux-ws" };
  const get = vi.spyOn(api, "usage").mockImplementation(async (_days, _signal, device) =>
    device === "linux-ws" ? linuxReport : allReport,
  );
  const post = vi.spyOn(api, "refreshUsage").mockResolvedValue(linuxReport);
  try {
    const hook = renderHook(
      ({ days, device }: { days: UsageDays; device: string }) => useUsageReport(days, device),
      { initialProps: { days: 30 as UsageDays, device: "all" } },
    );
    await waitFor(() => expect(hook.result.current.pending).toBe(false));
    expect(hook.result.current.data).toEqual(allReport);
    expect(get.mock.calls[0]?.[2]).toBeUndefined();

    const allHandle = hook.result.current;
    hook.rerender({ days: 30, device: "linux-ws" });
    expect(hook.result.current.data).toBeNull();
    await waitFor(() => expect(hook.result.current.pending).toBe(false));
    expect(hook.result.current.data).toEqual(linuxReport);
    expect(get.mock.calls[1]?.[2]).toBe("linux-ws");

    await act(async () => {
      await allHandle.reload();
      await hook.result.current.refresh();
    });
    expect(get).toHaveBeenCalledTimes(2);
    expect(post).toHaveBeenCalledTimes(1);
    expect(post).toHaveBeenCalledWith(30, "linux-ws");
  } finally {
    vi.restoreAllMocks();
  }
});

it("useUsageRequests does not leak previous days error or loadingMore while the new period loads", async () => {
  const req = vi.spyOn(api, "usageRequests").mockRejectedValueOnce(new Error("7d failed"));
  try {
    const hook = renderHook(
      ({ active, days, usagePending }: { active: boolean; days: UsageDays; usagePending: boolean }) =>
        useUsageRequests(active, days, usagePending),
      { initialProps: { active: true, days: 7 as UsageDays, usagePending: false } },
    );
    await waitFor(() => expect(hook.result.current.error).not.toBeNull());
    // Period changes while usage report is still pending -> requests effect returns early.
    hook.rerender({ active: true, days: 30, usagePending: true });
    expect(hook.result.current.error).toBeNull();
    expect(hook.result.current.loadingMore).toBe(false);
    expect(req).toHaveBeenCalledTimes(1);
  } finally {
    vi.restoreAllMocks();
  }
});
