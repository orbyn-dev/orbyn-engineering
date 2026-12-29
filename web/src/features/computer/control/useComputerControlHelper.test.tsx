import { act, cleanup, fireEvent, render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { listenBridgeEvent } from "../../../api/bridge";
import { api } from "../../../api/client";
import { resetPluginsStore } from "../../plugins";
import { installMockTauri } from "../tests/test-support";
import { ComputerControlBar } from "./ComputerControlBar";
import {
  DOUBLE_ESC_WINDOW_MS,
  isComputerSafetyHelperOwned,
  setComputerSafetyHelperOwned,
} from "./computerSafety";
import { useComputerControlStore } from "./useComputerControl";

describe("useComputerControl cold-launch helper safety bootstrap", () => {
  beforeEach(() => {
    setComputerSafetyHelperOwned(false);
    resetPluginsStore();
    useComputerControlStore.getState().reset();
  });

  afterEach(() => {
    cleanup();
    setComputerSafetyHelperOwned(false);
    resetPluginsStore();
    useComputerControlStore.getState().reset();
    vi.useRealTimers();
    vi.restoreAllMocks();
    delete (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
  });

  it("bootstraps helper ownership on cold mount without pre-seeding usePluginsStore and disarms any already-armed Tauri monitor on false->true transition", async () => {
    const tauri = installMockTauri();
    type Perm = Awaited<ReturnType<typeof api.computerPermissions>>;
    let resolvePerms!: (perms: Perm) => void;

    vi.spyOn(api, "computerConfig").mockResolvedValue({
      enabled: true,
      mode: "controlled",
      pointer_pause: true,
      double_esc_abort: true,
    });
    vi.spyOn(api, "computerPermissions").mockImplementation(
      () =>
        new Promise<Perm>((resolve) => {
          resolvePerms = resolve;
        }),
    );

    render(<ComputerControlBar />);
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });

    // Suppose active operation starts before cold-mount permissions probe resolves:
    // Tauri monitor arms transiently, then must immediately disarm when helper_installed=true arrives!
    act(() => {
      useComputerControlStore.getState().setActiveApp({ appName: "Safari", appId: "com.apple.Safari" });
    });
    expect(tauri.invokeCalls.map((c) => c.command)).toContain("computer_safety_start");

    await act(async () => {
      resolvePerms({
        platform: "macos",
        accessibility: true,
        screen_recording: true,
        microphone: false,
        helper_installed: true,
        helper_running: true,
      });
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(isComputerSafetyHelperOwned()).toBe(true);
    expect(tauri.invokeCalls.map((c) => c.command)).toContain("computer_safety_stop");

    // Subsequent operation or safety toggle changes must NOT arm or configure Tauri safety.
    const startsBefore = tauri.invokeCalls.filter((c) => c.command === "computer_safety_start").length;
    const configuresBefore = tauri.invokeCalls.filter((c) => c.command === "computer_safety_configure").length;
    act(() => {
      useComputerControlStore.getState().setActiveApp({ appName: "Finder", appId: "com.apple.finder" });
      useComputerControlStore.getState().syncConfig({
        enabled: true,
        mode: "controlled",
        pointer_pause: false,
        double_esc_abort: true,
      });
    });
    expect(tauri.invokeCalls.filter((c) => c.command === "computer_safety_start")).toHaveLength(startsBefore);
    expect(tauri.invokeCalls.filter((c) => c.command === "computer_safety_configure")).toHaveLength(
      configuresBefore,
    );
    tauri.cleanup();
  });

  it("rearms pointer pause once with current settings when the helper releases active control", () => {
    const tauri = installMockTauri();
    const store = useComputerControlStore.getState();
    setComputerSafetyHelperOwned(true);
    const config = { enabled: true, mode: "controlled" as const, pointer_pause: false, double_esc_abort: true };
    store.syncConfig(config);
    store.setActiveApp({ appName: "Finder" });
    store.syncConfig({ ...config, pointer_pause: true, double_esc_abort: false });
    const starts = () => tauri.invokeCalls.filter((call) => call.command === "computer_safety_start");
    expect(starts()).toHaveLength(0);
    setComputerSafetyHelperOwned(false);
    expect(starts().map((call) => call.args)).toEqual([{ pointerPause: true, doubleEscAbort: false }]);
    setComputerSafetyHelperOwned(false);
    store.setActiveApp({ appName: "Finder" });
    expect(starts()).toHaveLength(1);
    setComputerSafetyHelperOwned(true);
    expect(tauri.invokeCalls.filter((call) => call.command === "computer_safety_stop")).toHaveLength(1);
    tauri.cleanup();
  });

  it.each(["off", "idle", "paused", "guide_only"])("leaves the monitor off on %s handoff", (mode) => {
    const tauri = installMockTauri();
    const store = useComputerControlStore.getState();
    setComputerSafetyHelperOwned(true);
    store.syncConfig({
      enabled: mode !== "off", mode: mode === "guide_only" || mode === "off" ? mode : "controlled",
      pointer_pause: true, double_esc_abort: true,
    });
    if (mode !== "idle") store.setActiveApp({ appName: "Finder" });
    if (mode === "paused") useComputerControlStore.setState({ pausedByHuman: true });
    setComputerSafetyHelperOwned(false);
    expect(tauri.invokeCalls.map((call) => call.command)).not.toContain("computer_safety_start");
    tauri.cleanup();
  });

  it.each([true, false])("keeps a newer helper status (%s) over a late launch probe", async (owned) => {
    const tauri = installMockTauri();
    type Perm = Awaited<ReturnType<typeof api.computerPermissions>>;
    let resolve!: (value: Perm) => void;
    vi.spyOn(api, "computerPermissions").mockReturnValue(new Promise<Perm>((done) => { resolve = done; }));
    vi.spyOn(api, "computerConfig").mockResolvedValue({
      enabled: true, mode: "controlled", pointer_pause: true, double_esc_abort: true,
    });
    render(<ComputerControlBar />);
    await act(async () => { await Promise.resolve(); });
    act(() => {
      setComputerSafetyHelperOwned(owned);
      useComputerControlStore.getState().setActiveApp({ appName: "Finder" });
    });
    const previous = tauri.invokeCalls.length;
    await act(async () => {
      resolve({
        platform: "macos", accessibility: true, screen_recording: true, microphone: false,
        helper_installed: !owned, helper_running: !owned,
      });
    });
    expect(isComputerSafetyHelperOwned()).toBe(owned);
    expect(tauri.invokeCalls.slice(previous).filter((c) => c.command.startsWith("computer_safety_"))).toEqual([]);
    tauri.cleanup();
  });

  it.each([true, false])("follows a helper change to %s while resuming", async (owned) => {
    const tauri = installMockTauri();
    const store = useComputerControlStore.getState();
    const config = { enabled: true, mode: "controlled" as const, pointer_pause: true, double_esc_abort: true };
    store.syncConfig(config);
    const save = vi.spyOn(api, "updateComputerConfig").mockImplementation(async (cfg) => cfg);
    await store.pause();
    setComputerSafetyHelperOwned(!owned);
    save.mockImplementationOnce(async (cfg) => {
      setComputerSafetyHelperOwned(owned);
      return cfg;
    });
    const previous = tauri.invokeCalls.length;
    await store.resume();
    expect(useComputerControlStore.getState().operating).toBe(true);
    expect(tauri.invokeCalls.slice(previous).map((c) => c.command)).toEqual(
      owned ? ["computer_safety_start", "computer_safety_stop"] : ["computer_safety_start"],
    );
    tauri.cleanup();
  });

  it("does not treat clearing plugin data as a helper release and stops the monitor on control reset", () => {
    const tauri = installMockTauri();
    const store = useComputerControlStore.getState();
    setComputerSafetyHelperOwned(true);
    store.syncConfig({ enabled: true, mode: "controlled", pointer_pause: true, double_esc_abort: true });
    store.setActiveApp({ appName: "Finder" });
    resetPluginsStore();
    expect(isComputerSafetyHelperOwned()).toBe(true);
    setComputerSafetyHelperOwned(false);
    store.reset();
    expect(tauri.invokeCalls.map((c) => c.command)).toEqual(["computer_safety_start", "computer_safety_stop"]);
    tauri.cleanup();
  });

  it("rolls back resume when the desktop monitor cannot take over from the helper", async () => {
    const tauri = installMockTauri({ onInvoke(command) {
      if (command === "computer_safety_start") throw new Error("Monitor unavailable");
    } });
    const store = useComputerControlStore.getState();
    store.syncConfig({ enabled: true, mode: "controlled", pointer_pause: true, double_esc_abort: true });
    const save = vi.spyOn(api, "updateComputerConfig").mockImplementation(async (cfg) => cfg);
    await store.pause();
    setComputerSafetyHelperOwned(true);
    save.mockImplementationOnce(async (cfg) => {
      setComputerSafetyHelperOwned(false);
      return cfg;
    });
    await store.resume();
    expect(save.mock.calls.map(([cfg]) => cfg.mode)).toEqual(["off", "controlled", "off"]);
    expect(useComputerControlStore.getState()).toMatchObject({
      operating: false, pausedByHuman: true, config: { enabled: false }, error: expect.stringMatching(/\S/),
    });
    tauri.cleanup();
  });

  it("keeps Tauri safety active on cold mount when daemon reports helper_installed=false", async () => {
    const tauri = installMockTauri();
    vi.spyOn(api, "computerConfig").mockResolvedValue({
      enabled: true,
      mode: "controlled",
      pointer_pause: true,
      double_esc_abort: true,
    });
    vi.spyOn(api, "computerPermissions").mockResolvedValue({
      platform: "windows",
      accessibility: true,
      screen_recording: true,
      microphone: true,
      helper_installed: false,
    });

    render(<ComputerControlBar />);
    await act(async () => {
      for (let i = 0; i < 4; i += 1) await Promise.resolve();
    });

    expect(isComputerSafetyHelperOwned()).toBe(false);
    act(() => {
      useComputerControlStore.getState().setActiveApp({ appName: "Notepad", appId: "notepad" });
    });
    expect(tauri.invokeCalls.map((c) => c.command)).toContain("computer_safety_start");
    tauri.cleanup();
  });

  it("triggers double-Esc panic abort within the unified 1000ms window and ignores presses past 1000ms", async () => {
    vi.useFakeTimers();
    expect(DOUBLE_ESC_WINDOW_MS).toBe(1000);
    const updateConfig = vi.spyOn(api, "updateComputerConfig").mockResolvedValue({
      enabled: false,
      mode: "off",
      pointer_pause: true,
      double_esc_abort: true,
    });

    useComputerControlStore.getState().syncConfig({
      enabled: true,
      mode: "controlled",
      pointer_pause: true,
      double_esc_abort: true,
    });
    render(<ComputerControlBar disableConfigSync disableTauriBridge />);

    // 1050ms apart: outside 1000ms window -> must not abort.
    fireEvent.keyDown(window, { key: "Escape" });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1050);
    });
    fireEvent.keyDown(window, { key: "Escape" });
    expect(updateConfig).not.toHaveBeenCalled();

    // 750ms later (within unified 1000ms window, previously missed by 600ms) -> triggers panic abort.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(750);
    });
    await act(async () => {
      fireEvent.keyDown(window, { key: "Escape" });
      for (let i = 0; i < 6; i += 1) await Promise.resolve();
    });
    expect(updateConfig).toHaveBeenCalledTimes(1);
  });

  it("listenBridgeEvent catches synchronous invoke throws and unregisters callbackId", async () => {
    const unregisterCallback = vi.fn();
    (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {
      transformCallback: () => 42,
      unregisterCallback,
      invoke: () => { throw new Error("bridge unavailable"); },
    };
    const cleanup = listenBridgeEvent("computer:paused_by_human", () => undefined);
    expect(typeof cleanup).toBe("function");
    await vi.waitFor(() => expect(unregisterCallback).toHaveBeenCalledWith(42));
    cleanup();
  });
});
