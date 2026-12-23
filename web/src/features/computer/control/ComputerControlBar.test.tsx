import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../../api/client";
import { resetPluginsStore, usePluginsStore } from "../../plugins";
import { ComputerControlBar } from "./ComputerControlBar";
import {
  COMPUTER_ABORTED_EVENT,
  COMPUTER_CONTROL_EVENTS,
  COMPUTER_INTERRUPTED_EVENT,
  COMPUTER_PAUSED_EVENT,
  resetComputerControlStore,
  useComputerControlStore,
} from "./useComputerControl";

type TauriCallback = (event: unknown) => void;

interface MockTauriControlEnv {
  emit: (eventName: string, payload: unknown) => void;
  listenCalls: Array<{ event: string; target: unknown }>;
  unlistenCalls: Array<{ event: string; eventId: number }>;
  invokeCalls: Array<{ command: string; args?: Record<string, unknown> }>;
  cleanup: () => void;
}

function installMockTauriControl(): MockTauriControlEnv {
  let nextCallbackId = 1;
  let nextEventId = 200;
  const callbacks = new Map<number, TauriCallback>();
  const listeners = new Map<string, Map<number, number>>();
  const listenCalls: Array<{ event: string; target: unknown }> = [];
  const unlistenCalls: Array<{ event: string; eventId: number }> = [];
  const invokeCalls: Array<{ command: string; args?: Record<string, unknown> }> = [];

  const internals = {
    transformCallback: (cb: TauriCallback) => {
      const id = nextCallbackId++;
      callbacks.set(id, cb);
      return id;
    },
    unregisterCallback: (id: number) => {
      callbacks.delete(id);
    },
    invoke: async (command: string, args?: Record<string, unknown>) => {
      if (command === "plugin:event|listen" && args) {
        const eventName = String(args.event);
        const handlerId = Number(args.handler);
        const eventId = nextEventId++;
        listenCalls.push({ event: eventName, target: args.target });
        if (!listeners.has(eventName)) listeners.set(eventName, new Map());
        listeners.get(eventName)?.set(eventId, handlerId);
        return eventId;
      }
      if (command === "plugin:event|unlisten" && args) {
        const eventName = String(args.event);
        const eventId = Number(args.eventId);
        unlistenCalls.push({ event: eventName, eventId });
        listeners.get(eventName)?.delete(eventId);
        return undefined;
      }
      invokeCalls.push({ command, args });
      return { ok: true };
    },
  };

  (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = internals;

  return {
    emit: (eventName, payload) => {
      const entries = listeners.get(eventName);
      if (!entries) return;
      for (const handlerId of entries.values()) {
        callbacks.get(handlerId)?.({ event: eventName, payload });
      }
    },
    listenCalls,
    unlistenCalls,
    invokeCalls,
    cleanup: () => {
      delete (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
    },
  };
}

describe("ComputerControlBar", () => {
  beforeEach(() => {
    resetPluginsStore();
    resetComputerControlStore();
    vi.spyOn(api, "computerConfig").mockResolvedValue({
      enabled: false,
      mode: "off",
      pointer_pause: true,
      double_esc_abort: true,
    });
  });

  afterEach(() => {
    cleanup();
    resetPluginsStore();
    resetComputerControlStore();
    vi.restoreAllMocks();
    delete (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
  });

  it("stays hidden when disabled OR enabled-while-idle, and appears when actively operating or paused", async () => {
    let resolveCfg!: (cfg: {
      enabled: boolean;
      mode: "off";
      pointer_pause: boolean;
      double_esc_abort: boolean;
    }) => void;
    vi.spyOn(api, "computerConfig").mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          resolveCfg = resolve;
        }),
    );
    const { container } = render(<ComputerControlBar />);
    await act(async () => {
      resolveCfg({ enabled: false, mode: "off", pointer_pause: true, double_esc_abort: true });
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(screen.queryByTestId("computer-control-bar")).toBeNull();

    // Merely enabling Computer Use while idle must keep the control bar hidden.
    act(() => {
      useComputerControlStore.getState().syncConfig({
        enabled: true,
        mode: "controlled",
        pointer_pause: true,
        double_esc_abort: true,
      });
    });
    expect(screen.queryByTestId("computer-control-bar")).toBeNull();

    // Active target app makes the control bar appear cleanly.
    act(() => {
      useComputerControlStore.getState().setActiveApp({
        appId: "figma",
        appName: "Figma",
        previewThumbnailUrl:
          "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==",
      });
    });

    const bar = await screen.findByTestId("computer-control-bar");
    expect(bar).toHaveAttribute("data-mode", "controlled");
    expect(screen.getByText("Controlled")).toBeVisible();
    expect(screen.getByText("Operating: Figma")).toBeVisible();
    expect(screen.getByText("figma")).toBeVisible();
    expect(container.querySelector("img.cc-control-thumb")).toBeInTheDocument();

    // Returning to idle hides the control bar again even though plugin remains enabled.
    act(() => {
      useComputerControlStore.getState().setActiveApp({ appName: null, appId: null });
    });
    expect(screen.queryByTestId("computer-control-bar")).toBeNull();
  });

  it("subscribes to all 7 Tauri events with target Any, updates on paused_by_human/aborted, and unlistens on unmount", async () => {
    const tauri = installMockTauriControl();
    const update = vi.spyOn(api, "updateComputerConfig").mockImplementation(async (cfg) => cfg);
    const { unmount } = render(<ComputerControlBar />);

    await act(async () => {
      await Promise.resolve();
    });

    expect(tauri.listenCalls).toEqual(
      expect.arrayContaining([
        { event: COMPUTER_CONTROL_EVENTS.overlayMode, target: { kind: "Any" } },
        { event: COMPUTER_CONTROL_EVENTS.overlayCommand, target: { kind: "Any" } },
        { event: COMPUTER_PAUSED_EVENT, target: { kind: "Any" } },
        { event: COMPUTER_INTERRUPTED_EVENT, target: { kind: "Any" } },
        { event: COMPUTER_ABORTED_EVENT, target: { kind: "Any" } },
        { event: COMPUTER_CONTROL_EVENTS.previewThumbnail, target: { kind: "Any" } },
        { event: COMPUTER_CONTROL_EVENTS.tccUpdated, target: { kind: "Any" } },
      ]),
    );

    act(() => {
      useComputerControlStore.getState().syncConfig({
        enabled: true,
        mode: "guide_only",
        pointer_pause: true,
        double_esc_abort: true,
      });
      tauri.emit(COMPUTER_CONTROL_EVENTS.overlayMode, { mode: "controlled" });
      tauri.emit(COMPUTER_CONTROL_EVENTS.overlayCommand, {
        mode: "controlled",
        active_app_name: "Safari",
        app_id: "com.apple.Safari",
        command: { kind: "mark", rect: { x: 10, y: 20, width: 80, height: 32 }, label: "Submit" },
      });
    });

    expect(screen.getByText("Controlled")).toBeVisible();
    expect(screen.getByText("Operating: Safari")).toBeVisible();

    await act(async () => {
      tauri.emit(COMPUTER_PAUSED_EVENT, {
        message: "Pointer movement or key input paused agent control",
      });
    });

    expect(update).toHaveBeenCalledWith(expect.objectContaining({ enabled: false, mode: "off" }));
    const notice = screen.getByRole("status");
    expect(notice).toHaveTextContent("Paused — you took control");
    expect(notice).toHaveTextContent("Pointer movement or key input paused agent control");
    expect(screen.getByRole("button", { name: "Resume" })).toBeVisible();

    await act(async () => {
      tauri.emit(COMPUTER_ABORTED_EVENT, {});
    });

    expect(screen.queryByTestId("computer-control-bar")).toBeNull();

    unmount();
    await act(async () => {
      await Promise.resolve();
    });

    expect(tauri.unlistenCalls.map((call) => call.event).sort()).toEqual([
      COMPUTER_ABORTED_EVENT,
      COMPUTER_INTERRUPTED_EVENT,
      COMPUTER_CONTROL_EVENTS.overlayCommand,
      COMPUTER_CONTROL_EVENTS.overlayMode,
      COMPUTER_PAUSED_EVENT,
      COMPUTER_CONTROL_EVENTS.previewThumbnail,
      COMPUTER_CONTROL_EVENTS.tccUpdated,
    ]);
    tauri.cleanup();
  });

  it("handles Pause, Resume, and Stop (Escx2) interactive controls", async () => {
    const tauri = installMockTauriControl();
    const updateConfig = vi.spyOn(api, "updateComputerConfig").mockImplementation(async (cfg) => cfg);

    act(() => {
      useComputerControlStore.getState().syncConfig({
        enabled: true,
        mode: "controlled",
        pointer_pause: true,
        double_esc_abort: false,
      });
      useComputerControlStore.getState().setActiveApp({ appName: "Figma", appId: "figma" });
    });

    render(<ComputerControlBar />);
    await act(async () => {
      for (let i = 0; i < 6; i += 1) await Promise.resolve();
    });

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Pause" }));
      for (let i = 0; i < 8; i += 1) await Promise.resolve();
    });
    expect(screen.getByRole("status")).toHaveTextContent("Paused — you took control");
    expect(tauri.invokeCalls.map((c) => c.command)).toEqual(
      expect.arrayContaining(["computer_safety_stop", "computer_overlay_clear"]),
    );

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Resume" }));
      for (let i = 0; i < 8; i += 1) await Promise.resolve();
    });
    expect(screen.getByText("Operating: Figma")).toBeVisible();
    expect(tauri.invokeCalls.map((c) => c.command)).toContain("computer_safety_start");

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Stop (Esc×2)" }));
      for (let i = 0; i < 8; i += 1) await Promise.resolve();
    });
    expect(tauri.invokeCalls.map((c) => c.command)).toContain("computer_safety_panic_stop");
    expect(updateConfig.mock.calls.map(([cfg]) => cfg.mode)).toEqual(["off", "controlled", "off"]);
    expect(updateConfig).toHaveBeenLastCalledWith({
      enabled: false,
      mode: "off",
      pointer_pause: true,
      double_esc_abort: false,
    });
    expect(screen.queryByTestId("computer-control-bar")).toBeNull();
    tauri.cleanup();
  });

  it("never claims a failed pause or stop, and waits for the service before resuming", async () => {
    const state = useComputerControlStore.getState();
    const enabled = { enabled: true, mode: "guide_only", pointer_pause: true, double_esc_abort: true } as const;
    state.syncConfig(enabled);
    const save = vi.spyOn(api, "updateComputerConfig").mockRejectedValue(new Error("offline"));
    await state.pause();
    expect(useComputerControlStore.getState()).toMatchObject({ pausedByHuman: false, visible: true, error: expect.any(String) });
    const tauri = installMockTauriControl();
    const stopping = state.stopPanic();
    expect(tauri.invokeCalls.map((c) => c.command)).toContain("computer_safety_panic_stop");
    await stopping;
    expect(useComputerControlStore.getState()).toMatchObject({ config: enabled, visible: true, error: expect.any(String) });
    save.mockImplementationOnce(async (cfg) => cfg);
    await state.pause();
    save.mockRejectedValueOnce(new Error("lost reply")).mockImplementationOnce(async (cfg) => cfg);
    await state.resume();
    expect(useComputerControlStore.getState()).toMatchObject({ pausedByHuman: true, config: { enabled: false } });
    expect(save.mock.calls.slice(-2).map(([cfg]) => cfg.mode)).toEqual(["guide_only", "off"]);
    await state.resume();
    expect(useComputerControlStore.getState()).toMatchObject({
      pausedByHuman: false, visible: true, error: expect.stringContaining("unknown"),
    });
  });

  it("honours a physical takeover even when the resume write is still pending", async () => {
    const state = useComputerControlStore.getState();
    const enabled = { enabled: true, mode: "controlled", pointer_pause: true, double_esc_abort: true } as const;
    state.syncConfig(enabled);
    const save = vi.spyOn(api, "updateComputerConfig").mockImplementation(async (cfg) => cfg);
    await state.pause();
    let complete!: () => void;
    save.mockImplementationOnce(() => new Promise((resolve) => { complete = () => resolve(enabled); }));
    const resuming = state.resume();
    await state.pause("User input");
    complete();
    await resuming;
    expect(save.mock.calls.map(([cfg]) => cfg.mode)).toEqual(["off", "controlled", "off"]);
    expect(useComputerControlStore.getState()).toMatchObject({ pausedByHuman: true, config: { enabled: false } });
  });

  it("gives native abort priority over a pending resume and any queued pause", async () => {
    const tauri = installMockTauriControl();
    const state = useComputerControlStore.getState();
    const enabled = { enabled: true, mode: "controlled", pointer_pause: true, double_esc_abort: true } as const;
    state.syncConfig(enabled);
    const save = vi.spyOn(api, "updateComputerConfig").mockImplementation(async (cfg) => cfg);
    await state.pause();
    render(<ComputerControlBar disableConfigSync />);
    let complete!: () => void;
    save.mockImplementationOnce(() => new Promise((resolve) => { complete = () => resolve(enabled); }));
    await act(async () => {
      const resuming = state.resume();
      await Promise.resolve();
      tauri.emit(COMPUTER_ABORTED_EVENT, {});
      tauri.emit(COMPUTER_PAUSED_EVENT, {});
      complete();
      await resuming;
    });
    expect(save.mock.calls.map(([cfg]) => cfg.mode)).toEqual(["off", "controlled", "off"]);
    expect(useComputerControlStore.getState()).toMatchObject({
      pausedByHuman: false, visible: false, resumeMode: "off", config: { enabled: false },
    });
  });

  it("ignores a stale config read that resolves after an in-flight pause settles", async () => {
    type Config = Awaited<ReturnType<typeof api.computerConfig>>;
    const deferred = <T,>() => {
      let resolve!: (value: T) => void;
      const promise = new Promise<T>((done) => {
        resolve = done;
      });
      return { promise, resolve };
    };
    const enabled: Config = { enabled: true, mode: "controlled", pointer_pause: true, double_esc_abort: true };
    const disabled: Config = { enabled: false, mode: "off", pointer_pause: true, double_esc_abort: true };
    const staleFetch = deferred<Config>();
    const pauseWrite = deferred<Config>();
    vi.spyOn(api, "computerConfig")
      .mockResolvedValueOnce(enabled)
      .mockImplementationOnce(() => staleFetch.promise);
    vi.spyOn(api, "updateComputerConfig").mockImplementationOnce(() => pauseWrite.promise);
    render(<ComputerControlBar />);
    await act(async () => {
      for (let i = 0; i < 6; i += 1) await Promise.resolve();
    });
    expect(useComputerControlStore.getState().config.enabled).toBe(true);

    let pausing!: Promise<void>;
    await act(async () => {
      pausing = useComputerControlStore.getState().pause("Paused by user");
      await Promise.resolve();
      // A config/plugin update starts a GET while the pause write is in flight; it reads the old
      // enabled config and resolves only after the pause has settled.
      window.dispatchEvent(new CustomEvent("orbyn:plugins-updated"));
      await Promise.resolve();
      pauseWrite.resolve(disabled);
      await pausing;
      staleFetch.resolve(enabled);
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(useComputerControlStore.getState()).toMatchObject({
      pausedByHuman: true,
      resumeMode: "controlled",
      config: { enabled: false, mode: "off" },
    });
    expect(screen.getByRole("status")).toHaveTextContent("Paused — you took control");
    expect(screen.getByRole("button", { name: "Resume" })).toBeEnabled();
  });

  it("unregisters callbacks synchronously if unmounted before listen resolves and handles Escape×2 only while active", async () => {
    const unregisterCallback = vi.fn();
    let resolveListen!: (id: number) => void;
    (window as unknown as { __TAURI_INTERNALS__: unknown }).__TAURI_INTERNALS__ = {
      transformCallback: () => 41,
      unregisterCallback,
      invoke: vi.fn((command: string) => {
        if (command === "plugin:event|listen") {
          return new Promise<number>((resolve) => {
            resolveListen = resolve;
          });
        }
        return Promise.resolve(null);
      }),
    };

    const { unmount } = render(<ComputerControlBar disableConfigSync />);
    unmount();
    expect(unregisterCallback).toHaveBeenCalledTimes(7);
    await act(async () => {
      resolveListen(1);
      await Promise.resolve();
      await Promise.resolve();
    });

    delete (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;

    const updateConfig = vi.spyOn(api, "updateComputerConfig").mockResolvedValue({
      enabled: false,
      mode: "off",
      pointer_pause: true,
      double_esc_abort: true,
    });

    render(<ComputerControlBar disableConfigSync disableTauriBridge />);

    // Idle: double Escape does nothing.
    fireEvent.keyDown(window, { key: "Escape" });
    fireEvent.keyDown(window, { key: "Escape" });
    expect(updateConfig).not.toHaveBeenCalled();

    // Active with double_esc_abort=true: double Escape triggers panic stop.
    act(() => {
      useComputerControlStore.getState().syncConfig({
        enabled: true,
        mode: "controlled",
        pointer_pause: true,
        double_esc_abort: true,
      });
    });
    await act(async () => {
      fireEvent.keyDown(window, { key: "Escape" });
      fireEvent.keyDown(window, { key: "Escape" });
      for (let i = 0; i < 8; i += 1) await Promise.resolve();
    });
    expect(updateConfig).toHaveBeenCalledTimes(1);
  });

  it("auto-arms computer_safety_start when operating in Controlled mode and stops on idle or leaving Controlled", async () => {
    const tauri = installMockTauriControl();
    const store = useComputerControlStore.getState();

    // Guide-only does not arm physical input takeover hooks.
    store.syncConfig({
      enabled: true,
      mode: "guide_only",
      pointer_pause: true,
      double_esc_abort: true,
    });
    expect(tauri.invokeCalls.map((c) => c.command)).not.toContain("computer_safety_start");

    // Enabling Controlled mode while idle must NOT arm computer_safety_start.
    store.syncConfig({
      enabled: true,
      mode: "controlled",
      pointer_pause: false,
      double_esc_abort: true,
    });
    expect(tauri.invokeCalls.map((c) => c.command)).toEqual([]);

    // Starting active operation in Controlled mode auto-arms safety monitor with config flags.
    store.setActiveApp({ appName: "Terminal", appId: "com.apple.Terminal" });
    expect(tauri.invokeCalls).toContainEqual({
      command: "computer_safety_start",
      args: { pointerPause: false, doubleEscAbort: true },
    });

    // Updating safety toggles while armed invokes computer_safety_configure immediately.
    store.syncConfig({
      enabled: true,
      mode: "controlled",
      pointer_pause: true,
      double_esc_abort: false,
    });
    expect(tauri.invokeCalls).toContainEqual({
      command: "computer_safety_configure",
      args: { pointerPause: true, doubleEscAbort: false },
    });

    // Returning to idle via overlay clear disarms the safety monitor.
    store.applyOverlayCommand({ mode: "controlled", command: { kind: "clear" } });
    expect(tauri.invokeCalls.map((c) => c.command)).toContain("computer_safety_stop");

    // Turning Controlled mode off stops any active safety monitor.
    store.syncConfig({
      enabled: false,
      mode: "off",
      pointer_pause: false,
      double_esc_abort: true,
    });
    expect(tauri.invokeCalls.filter((c) => c.command === "computer_safety_stop").length).toBeGreaterThanOrEqual(2);
    tauri.cleanup();
  });

  it("ignores malformed overlay commands, refuses to arm safety when config is disabled, and resets safetyArmed on start rejection", async () => {
    const tauri = installMockTauriControl();
    const store = useComputerControlStore.getState();

    // Malformed overlay command payloads must not mark operating or show the control bar.
    store.applyOverlayCommand(null);
    store.applyOverlayCommand("malformed");
    store.applyOverlayCommand({ bogus: 123 });
    expect(useComputerControlStore.getState()).toMatchObject({ operating: false, visible: false });

    // Overlay hint claiming mode="controlled" while config.enabled is false must NOT arm safety hooks.
    store.syncConfig({ enabled: false, mode: "off", pointer_pause: true, double_esc_abort: true });
    store.applyOverlayCommand({
      mode: "controlled",
      active_app_name: "Safari",
      command: { kind: "mark", rect: { x: 1, y: 2, width: 10, height: 10 }, label: "Click" },
    });
    expect(tauri.invokeCalls.map((c) => c.command)).not.toContain("computer_safety_start");
    store.applyOverlayCommand({ mode: "off", command: { kind: "clear" } });

    // If computer_safety_start rejects, safetyArmed resets so a subsequent active start retries.
    let failFirst = true;
    const prevBridge = (window as unknown as { __TAURI_INTERNALS__: { invoke: (cmd: string, args?: Record<string, unknown>) => Promise<unknown> } }).__TAURI_INTERNALS__;
    const retryCalls: string[] = [];
    (window as unknown as { __TAURI_INTERNALS__: unknown }).__TAURI_INTERNALS__ = {
      ...prevBridge,
      invoke: async (command: string, args?: Record<string, unknown>) => {
        if (command === "computer_safety_start") {
          retryCalls.push(command);
          if (failFirst) {
            failFirst = false;
            throw new Error("bridge busy");
          }
        }
        return prevBridge.invoke(command, args);
      },
    };
    store.syncConfig({ enabled: true, mode: "controlled", pointer_pause: true, double_esc_abort: true });
    store.setActiveApp({ appName: "Terminal", appId: "com.apple.Terminal" });
    await Promise.resolve();
    await Promise.resolve();
    store.setActiveApp({ appName: "Finder", appId: "com.apple.finder" });
    await Promise.resolve();
    expect(retryCalls).toEqual(["computer_safety_start", "computer_safety_start"]);
    tauri.cleanup();
  });

  it("skips duplicate Tauri computer_safety_start and configure when Orbyn Computer Use.app helper is installed", async () => {
    const tauri = installMockTauriControl();
    vi.spyOn(api, "updateComputerConfig").mockImplementation(async (cfg) => cfg);
    usePluginsStore.getState().applyPermissionsUpdate({
      supported: true,
      platform: "macos",
      accessibility: true,
      screen_recording: true,
      microphone: true,
      all_granted: true,
      polling: false,
      panes: [],
      helper_installed: true,
      helper_running: true,
      helper_bundle_id: "com.orbyn.computer-use",
    });

    const store = useComputerControlStore.getState();
    store.syncConfig({
      enabled: true,
      mode: "controlled",
      pointer_pause: true,
      double_esc_abort: true,
    });
    store.setActiveApp({ appName: "Safari", appId: "com.apple.Safari" });
    store.syncConfig({
      enabled: true,
      mode: "controlled",
      pointer_pause: false,
      double_esc_abort: true,
    });
    await store.pause("User pause");
    await store.resume();

    expect(tauri.invokeCalls.map((c) => c.command)).not.toContain("computer_safety_start");
    expect(tauri.invokeCalls.map((c) => c.command)).not.toContain("computer_safety_configure");
    tauri.cleanup();
  });
});
