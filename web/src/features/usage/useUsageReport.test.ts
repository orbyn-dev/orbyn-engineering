import { act, renderHook, waitFor } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { api } from "../../api/client";
import type { UsageReport, UsageRequestPage } from "../../api/types";
import { forgetKept } from "../../lib/keptData";
import type { UsageDays } from "./usageModel";
import { useUsageReport } from "./useUsageReport";
import { useUsageRequests } from "./useUsageRequests";

const page = (next_before: number | null): UsageRequestPage => ({ requests: [], coverage: [], total: 5, next_before });

it("never reuses a request cursor after switching periods, revisiting or closing Usage", async () => {
  const req = vi.spyOn(api, "usageRequests")
    .mockResolvedValueOnce(page(50))
    .mockResolvedValueOnce(page(40))
    .mockResolvedValueOnce(page(30))
    .mockResolvedValue(page(null));
  try {
    const hook = renderHook(({ days }: { days: UsageDays }) => useUsageRequests(true, days, false), {
      initialProps: { days: 7 as UsageDays },
    });
    await waitFor(() => expect(hook.result.current.data?.next_before).toBe(50));
    const old = hook.result.current.loadMore;
    hook.rerender({ days: 30 });
    await waitFor(() => expect(hook.result.current.data?.next_before).toBe(40));
    hook.rerender({ days: 7 });
    await waitFor(() => expect(hook.result.current.data?.next_before).toBe(30));
    await act(old);
    expect(hook.result.current.data?.next_before).toBe(30);
    const current = hook.result.current.loadMore;
    hook.unmount();
    await current();
    expect(req).toHaveBeenCalledTimes(3);
  } finally {
    vi.restoreAllMocks();
  }
});

it("retries a failed request page once and clears its error after success", async () => {
  const req = vi.spyOn(api, "usageRequests")
    .mockResolvedValueOnce(page(50))
    .mockRejectedValueOnce(new Error("offline"))
    .mockResolvedValue(page(null));
  try {
    const hook = renderHook(() => useUsageRequests(true, 30, false));
    await waitFor(() => expect(hook.result.current.data?.next_before).toBe(50));
    await act(hook.result.current.loadMore);
    expect(hook.result.current.error).not.toBeNull();
    expect(hook.result.current.errorSource).toBe("more");
    const retry = hook.result.current.loadMore;
    await act(async () => { await Promise.all([retry(), retry()]); });
    expect(req.mock.calls.map(([, before]) => before)).toEqual([undefined, 50, 50]);
    expect(hook.result.current.error).toBeNull();
    expect(hook.result.current.errorSource).toBeNull();
    expect(hook.result.current.data?.next_before).toBeNull();
  } finally {
    vi.restoreAllMocks();
  }
});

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
    expect(hook.result.current.errorSource).toBe("load");
    // Period changes while usage report is still pending -> requests effect returns early.
    hook.rerender({ active: true, days: 30, usagePending: true });
    expect(hook.result.current.error).toBeNull();
    expect(hook.result.current.errorSource).toBeNull();
    expect(hook.result.current.loadingMore).toBe(false);
    expect(req).toHaveBeenCalledTimes(1);
  } finally {
    vi.restoreAllMocks();
  }
});

it("useUsageRequests marks page-1 refresh failures as load errors while preserving data", async () => {
  const req = vi.spyOn(api, "usageRequests")
    .mockResolvedValueOnce(page(50))
    .mockRejectedValueOnce(new Error("refresh failed"))
    .mockResolvedValueOnce(page(25));
  try {
    const hook = renderHook(
      ({ usagePending }: { usagePending: boolean }) => useUsageRequests(true, 30, usagePending),
      { initialProps: { usagePending: false } },
    );
    await waitFor(() => expect(hook.result.current.data?.next_before).toBe(50));
    expect(hook.result.current.errorSource).toBeNull();

    hook.rerender({ usagePending: true });
    hook.rerender({ usagePending: false });
    await waitFor(() => expect(hook.result.current.error).not.toBeNull());
    expect(hook.result.current.errorSource).toBe("load");
    expect(hook.result.current.data?.next_before).toBe(50);

    hook.rerender({ usagePending: true });
    hook.rerender({ usagePending: false });
    await waitFor(() => expect(hook.result.current.data?.next_before).toBe(25));
    expect(hook.result.current.error).toBeNull();
    expect(hook.result.current.errorSource).toBeNull();
    expect(req).toHaveBeenCalledTimes(3);
  } finally {
    vi.restoreAllMocks();
  }
});
