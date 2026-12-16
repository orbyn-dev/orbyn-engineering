import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../../api/client";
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
    resetComputerControlStore();
    vi.restoreAllMocks();
    delete (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
  });

  it("stays hidden when disabled and idle, and appears when config or activeAppName is active", async () => {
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

    act(() => {
      useComputerControlStore.getState().syncConfig({
        enabled: true,
        mode: "controlled",
        pointer_pause: true,
        double_esc_abort: true,
      });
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
  });

  it("subscribes to all 5 Tauri events with target Any, updates on paused_by_human/aborted, and unlistens on unmount", async () => {
    const tauri = installMockTauriControl();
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

    act(() => {
      tauri.emit(COMPUTER_PAUSED_EVENT, {
        message: "Pointer movement or key input paused agent control",
      });
    });

    const notice = screen.getByRole("status");
    expect(notice).toHaveTextContent("Paused — you took control");
    expect(notice).toHaveTextContent("Pointer movement or key input paused agent control");
    expect(screen.getByRole("button", { name: "Resume" })).toBeVisible();

    act(() => {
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
    ]);
    tauri.cleanup();
  });

  it("handles Pause, Resume, and Stop (Escx2) interactive controls", async () => {
    const tauri = installMockTauriControl();
    const updateConfig = vi.spyOn(api, "updateComputerConfig").mockResolvedValue({
      enabled: false,
      mode: "off",
      pointer_pause: true,
      double_esc_abort: false,
    });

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
    expect(updateConfig).toHaveBeenCalledExactlyOnceWith({
      enabled: false,
      mode: "off",
      pointer_pause: true,
      double_esc_abort: false,
    });
    expect(screen.queryByTestId("computer-control-bar")).toBeNull();
    tauri.cleanup();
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
    expect(unregisterCallback).toHaveBeenCalledTimes(5);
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
});
