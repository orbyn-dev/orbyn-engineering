import { act, cleanup, render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../../api/client";
import { startDataRefresh } from "../../../lib/dataRefresh";
import { runHandlers } from "../../../product/shell/shortcuts";
import { invalidateKeybindingsCache, useGlobalKeys } from "../keys";

function KeyConsumer() {
  useGlobalKeys({ name: "home" });
  return null;
}

type Keymap = Awaited<ReturnType<typeof api.keybindings>>;
const emptyMap = (path = "keybindings.json"): Keymap => ({ path, rules: [], issues: [], conflicts: [] });

describe("useGlobalKeys keybindings deduplication and AWAKE refresh", () => {
  beforeEach(() => { vi.useFakeTimers(); invalidateKeybindingsCache(); });
  afterEach(() => { cleanup(); invalidateKeybindingsCache(); vi.useRealTimers(); vi.restoreAllMocks(); });

  it("deduplicates concurrent mounts, refreshes on AWAKE, guards slow in-flight races, and skips pre-aborted calls", async () => {
    let resolveFirst!: (value: Keymap) => void;
    let resolveStale!: (value: Keymap) => void;
    const spy = vi.spyOn(api, "keybindings")
      .mockImplementationOnce(() => new Promise((resolve) => { resolveFirst = resolve; }))
      .mockResolvedValueOnce(emptyMap())
      .mockImplementationOnce(() => new Promise((resolve) => { resolveStale = resolve; }))
      .mockResolvedValueOnce(emptyMap("fresh.json"));

    const first = render(<KeyConsumer />);
    const second = render(<KeyConsumer />);
    expect(spy).toHaveBeenCalledTimes(1);
    await act(async () => { resolveFirst(emptyMap()); await Promise.resolve(); });

    // Immediate remount reuses short mount dedupe without another fetch.
    first.unmount();
    second.unmount();
    render(<KeyConsumer />);
    render(<KeyConsumer />);
    expect(spy).toHaveBeenCalledTimes(1);

    const stopRefresh = startDataRefresh();
    try {
      await act(async () => { window.dispatchEvent(new Event("focus")); await vi.advanceTimersByTimeAsync(250); });
      expect(spy).toHaveBeenCalledTimes(2);

      // Slow AWAKE request superseded by keybindings.reload cannot clobber the newer reload.
      await act(async () => { window.dispatchEvent(new Event("focus")); await vi.advanceTimersByTimeAsync(250); });
      expect(spy).toHaveBeenCalledTimes(3);
      await act(async () => { runHandlers("keybindings.reload"); await Promise.resolve(); });
      expect(spy).toHaveBeenCalledTimes(4);
      await act(async () => { resolveStale(emptyMap()); await Promise.resolve(); });
    } finally { stopRefresh(); }

    // Unmounting before AWAKE debounce completes aborts cleanly without invoking api.keybindings.
    cleanup();
    const stop2 = startDataRefresh();
    try {
      render(<KeyConsumer />);
      cleanup();
      await act(async () => { window.dispatchEvent(new Event("focus")); await vi.advanceTimersByTimeAsync(250); });
      expect(spy).toHaveBeenCalledTimes(4);
    } finally { stop2(); }
  });
});
