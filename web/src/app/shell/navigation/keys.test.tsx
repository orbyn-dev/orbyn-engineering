import { act, cleanup, render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../../api/client";
import { startDataRefresh } from "../../../lib/dataRefresh";
import { runHandlers } from "../../../product/shell/shortcuts";
import { useUi } from "../../../product/state/ui";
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

  it("suppresses Keybindings reloaded toast for silent in-app reloads while keeping external AWAKE and file-issue toasts (UX-274)", async () => {
    useUi.setState({ toasts: [] });
    const ruleA: Keymap = { path: "keybindings.json", rules: [{ key: "mod+b", command: "sidebar.toggle", when: null, remove: false }], issues: [], conflicts: [] };
    const ruleB: Keymap = { path: "keybindings.json", rules: [{ key: "mod+k", command: "sidebar.toggle", when: null, remove: false }], issues: [], conflicts: [] };
    const ruleC: Keymap = { path: "keybindings.json", rules: [{ key: "mod+j", command: "sidebar.toggle", when: null, remove: false }], issues: [], conflicts: [] };
    const ruleBroken: Keymap = { path: "keybindings.json", rules: [], issues: ["Line 1: invalid rule"], conflicts: [] };

    vi.spyOn(api, "keybindings")
      .mockResolvedValueOnce(ruleA)
      .mockResolvedValueOnce(ruleB)
      .mockResolvedValueOnce(ruleC)
      .mockResolvedValueOnce(ruleBroken);

    render(<KeyConsumer />);
    await act(async () => { await Promise.resolve(); });
    expect(useUi.getState().toasts).toEqual([]);

    // Silent in-app reload updates rules without pushing "Keybindings reloaded" or firing external reload event.
    const reloadedEvents: unknown[] = [];
    const onReloaded = (event: Event) => reloadedEvents.push((event as CustomEvent).detail);
    window.addEventListener("orbyn:keymap-reloaded", onReloaded);
    try {
      await act(async () => { runHandlers("keybindings.reload", "silent"); await Promise.resolve(); });
      expect(useUi.getState().toasts).toEqual([]);
      expect(reloadedEvents).toEqual([]);

      // Subsequent external AWAKE reload announces "Keybindings reloaded" and notifies mounted settings tables (UX-563).
      const stopRefresh = startDataRefresh();
      try {
        await act(async () => { window.dispatchEvent(new Event("focus")); await vi.advanceTimersByTimeAsync(250); });
        expect(useUi.getState().toasts.map((toast) => toast.text)).toEqual(["Keybindings reloaded"]);
        expect(reloadedEvents).toEqual([ruleC]);
      } finally { stopRefresh(); }
    } finally {
      window.removeEventListener("orbyn:keymap-reloaded", onReloaded);
    }

    // File issues still announce even on a silent reload.
    useUi.setState({ toasts: [] });
    await act(async () => { runHandlers("keybindings.reload", "silent"); await Promise.resolve(); });
    expect(useUi.getState().toasts.map((toast) => toast.text)).toEqual(["The keybindings file has a problem. Line 1: invalid rule"]);
  });
});
