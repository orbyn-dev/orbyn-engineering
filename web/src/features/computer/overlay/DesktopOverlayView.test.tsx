import { act, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { App } from "../../../app/App";
import { installMockFetch } from "../../../test-support";
import { DesktopOverlayView } from "./DesktopOverlayView";
import { OVERLAY_STATE_COMMAND } from "./overlayBridge";
import {
  OVERLAY_COMMAND_EVENT,
  OVERLAY_MODE_EVENT,
  PRE_CLICK_RIPPLE_DURATION_MS,
  applyOverlayCommand,
  computeLabelPlacement,
  createEmptyOverlayState,
  hasActiveAnnotations,
  parseOverlayCommand,
  parseOverlayCommandEvent,
  parseOverlayModePayload,
  pruneExpiredRipples,
  type DesktopOverlayCommand,
} from "./overlayModel";

type TauriEventCallback = (event: unknown) => void;

interface MockTauriEnv {
  emit: (eventName: string, payload: unknown) => void;
  unlistenCalls: Array<{ event: string; eventId: number }>;
  cleanup: () => void;
}

function installMockTauriEvents(options?: { initialStateResponse?: unknown }): MockTauriEnv {
  let nextCallbackId = 1;
  let nextEventId = 100;
  const callbacks = new Map<number, TauriEventCallback>();
  const listeners = new Map<string, Map<number, number>>();
  const unlistenCalls: Array<{ event: string; eventId: number }> = [];

  const internals = {
    transformCallback: (cb: TauriEventCallback) => {
      const id = nextCallbackId++;
      callbacks.set(id, cb);
      return id;
    },
    invoke: async (command: string, args?: Record<string, unknown>) => {
      if (command === OVERLAY_STATE_COMMAND) {
        return options?.initialStateResponse ?? null;
      }
      if (command === "plugin:event|listen" && args) {
        const eventName = String(args.event);
        const handlerId = Number(args.handler);
        const eventId = nextEventId++;
        if (!listeners.has(eventName)) {
          listeners.set(eventName, new Map());
        }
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
      return undefined;
    },
  };

  (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = internals;

  return {
    emit: (eventName, payload) => {
      const eventListeners = listeners.get(eventName);
      if (!eventListeners) return;
      for (const handlerId of eventListeners.values()) {
        callbacks.get(handlerId)?.({ event: eventName, payload });
      }
    },
    unlistenCalls,
    cleanup: () => {
      delete (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
    },
  };
}

describe("overlayModel", () => {
  it("applies mark, arrow, landmarks, pre_click_ripple, and clear commands purely", () => {
    let state = createEmptyOverlayState("guide_only");
    expect(hasActiveAnnotations(state)).toBe(false);

    state = applyOverlayCommand(
      state,
      { kind: "mark", rect: { x: 100, y: 120, width: 80, height: 32 }, label: "  Submit  " },
      1000,
    );
    expect(state.marks).toHaveLength(1);
    expect(state.marks[0]?.label).toBe("Submit");
    expect(hasActiveAnnotations(state)).toBe(true);

    state = applyOverlayCommand(
      state,
      { kind: "arrow", from: { x: 20, y: 30 }, to: { x: 140, y: 120 }, label: "Click here" },
      1010,
    );
    expect(state.arrows).toHaveLength(1);
    expect(state.arrows[0]?.label).toBe("Click here");

    state = applyOverlayCommand(
      state,
      {
        kind: "landmarks",
        items: [
          { id: 1, rect: { x: 10, y: 20, width: 50, height: 24 }, label: "File" },
          { id: 2, rect: { x: 70, y: 20, width: 50, height: 24 }, label: null },
        ],
      },
      1020,
    );
    expect(state.landmarks).toHaveLength(2);

    state = applyOverlayCommand(
      state,
      { kind: "pre_click_ripple", x: 140, y: 136 },
      1050,
    );
    expect(state.ripples).toHaveLength(1);

    const pruned = pruneExpiredRipples(state, 1050 + PRE_CLICK_RIPPLE_DURATION_MS);
    expect(pruned.ripples).toHaveLength(0);

    const cleared = applyOverlayCommand(state, { kind: "clear" }, 1100);
    expect(cleared.marks).toHaveLength(0);
    expect(cleared.arrows).toHaveLength(0);
    expect(cleared.landmarks).toHaveLength(0);
    expect(cleared.ripples).toHaveLength(0);
    expect(cleared.mode).toBe("guide_only");
    expect(hasActiveAnnotations(cleared)).toBe(false);
  });

  it("clamps mark label placement within viewport bounds", () => {
    const viewport = { width: 800, height: 600 };

    const normal = computeLabelPlacement({ x: 200, y: 200, width: 100, height: 40 }, viewport, "Save");
    expect(normal.placement).toBe("above");
    expect(normal.y).toBeGreaterThanOrEqual(8);

    const nearTop = computeLabelPlacement({ x: 120, y: 4, width: 100, height: 32 }, viewport, "Menu");
    expect(nearTop.placement).toBe("below");
    expect(nearTop.y).toBeGreaterThan(36);

    const nearRight = computeLabelPlacement(
      { x: 780, y: 200, width: 40, height: 30 },
      viewport,
      "Long right-edge button label",
    );
    expect(nearRight.x).toBeLessThan(780);
    expect(nearRight.x).toBeGreaterThanOrEqual(8);
  });

  it("parses valid commands and rejects malformed payloads", () => {
    expect(parseOverlayCommand({ kind: "clear" })).toEqual({ kind: "clear", mode: undefined });
    expect(parseOverlayCommand({ kind: "mark", rect: { x: 1, y: 2, width: 3, height: 4 }, label: "OK" }))
      .toEqual({ kind: "mark", rect: { x: 1, y: 2, width: 3, height: 4 }, label: "OK", mode: undefined });
    expect(parseOverlayCommand({ kind: "mark", rect: { x: "bad" } })).toBeNull();
    expect(parseOverlayCommand({ kind: "unknown" })).toBeNull();
    expect(parseOverlayCommand(null)).toBeNull();

    expect(parseOverlayModePayload({ mode: "guide_only" })).toBe("guide_only");
    expect(parseOverlayModePayload({ mode: "controlled" })).toBe("controlled");
    expect(parseOverlayModePayload({ mode: "invalid" })).toBeUndefined();

    expect(
      parseOverlayCommandEvent({
        mode: "guide_only",
        command: { kind: "mark", rect: { x: 10, y: 20, width: 30, height: 40 }, label: "Step 1" },
      }),
    ).toEqual({
      mode: "guide_only",
      command: { kind: "mark", rect: { x: 10, y: 20, width: 30, height: 40 }, label: "Step 1", mode: undefined },
    });
    expect(parseOverlayCommandEvent({ mode: "guide_only", command: { kind: "bogus" } })).toBeNull();
  });
});

describe("DesktopOverlayView", () => {
  afterEach(() => {
    vi.useRealTimers();
    delete (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
  });

  it("renders safely without Tauri internals and shows no mode pill when empty", () => {
    render(<DesktopOverlayView mode="guide_only" />);
    const canvas = screen.getByTestId("desktop-overlay-canvas");
    expect(canvas).toBeInTheDocument();
    expect(screen.queryByTestId("overlay-mode-pill")).not.toBeInTheDocument();
  });

  it("renders marks, arrows, landmarks, and the active mode pill from commands", () => {
    const commands: DesktopOverlayCommand[] = [
      { kind: "mark", rect: { x: 120, y: 180, width: 160, height: 40 }, label: "Primary action" },
      { kind: "arrow", from: { x: 40, y: 60 }, to: { x: 120, y: 180 }, label: "Move here" },
      {
        kind: "landmarks",
        items: [
          { id: 1, rect: { x: 32, y: 40, width: 88, height: 28 }, label: "Search" },
          { id: 2, rect: { x: 32, y: 88, width: 88, height: 28 } },
        ],
      },
    ];

    render(<DesktopOverlayView commands={commands} mode="controlled" disableTauriBridge />);

    const modePill = screen.getByTestId("overlay-mode-pill");
    expect(modePill).toHaveAttribute("data-mode", "controlled");
    expect(modePill).toHaveTextContent("Controlled");

    expect(screen.getByTestId("overlay-mark")).toBeInTheDocument();
    expect(screen.getByTestId("overlay-mark-label")).toHaveTextContent("Primary action");
    expect(screen.getByTestId("overlay-arrows-svg")).toBeInTheDocument();
    expect(screen.getByTestId("overlay-arrow-label")).toHaveTextContent("Move here");
    expect(screen.getAllByTestId("overlay-landmark")).toHaveLength(2);
    expect(screen.getAllByTestId("overlay-landmark-badge")[0]).toHaveTextContent("1 Search");
    expect(screen.getAllByTestId("overlay-landmark-badge")[0]).toHaveAttribute("aria-label", "1: Search");
    expect(screen.getAllByTestId("overlay-landmark-badge")[1]).toHaveTextContent("2");
    expect(screen.getAllByTestId("overlay-landmark-badge")[1]).toHaveAttribute("aria-label", "Landmark 2");
  });

  it("replaces previous landmarks and renders arrows without a label", () => {
    const commands: DesktopOverlayCommand[] = [
      {
        kind: "landmarks",
        items: [
          { id: 1, rect: { x: 10, y: 10, width: 40, height: 20 }, label: "Old" },
          { id: 2, rect: { x: 60, y: 10, width: 40, height: 20 }, label: "Old 2" },
        ],
      },
      {
        kind: "landmarks",
        items: [{ id: 7, rect: { x: 20, y: 50, width: 80, height: 30 }, label: "Fresh" }],
      },
      { kind: "arrow", from: { x: 10, y: 20 }, to: { x: 90, y: 100 } },
    ];

    render(<DesktopOverlayView commands={commands} disableTauriBridge />);

    const landmarks = screen.getAllByTestId("overlay-landmark");
    expect(landmarks).toHaveLength(1);
    expect(landmarks[0]).toHaveAttribute("data-landmark-id", "7");
    expect(screen.getByTestId("overlay-landmark-badge")).toHaveTextContent("7 Fresh");
    expect(screen.getByTestId("overlay-arrows-svg")).toBeInTheDocument();
    expect(screen.getByTestId("overlay-arrow")).toBeInTheDocument();
    expect(screen.queryByTestId("overlay-arrow-label")).not.toBeInTheDocument();
  });

  it("auto-cleans pre_click_ripple after 350ms", () => {
    vi.useFakeTimers();

    render(
      <DesktopOverlayView
        commands={[{ kind: "pre_click_ripple", x: 320, y: 240 }]}
        mode="controlled"
        disableTauriBridge
      />,
    );

    expect(screen.getByTestId("overlay-ripple")).toBeInTheDocument();
    expect(screen.getByTestId("overlay-mode-pill")).toBeInTheDocument();

    act(() => {
      vi.advanceTimersByTime(PRE_CLICK_RIPPLE_DURATION_MS - 1);
    });
    expect(screen.getByTestId("overlay-ripple")).toBeInTheDocument();

    act(() => {
      vi.advanceTimersByTime(1);
    });
    expect(screen.queryByTestId("overlay-ripple")).not.toBeInTheDocument();
    expect(screen.queryByTestId("overlay-mode-pill")).not.toBeInTheDocument();
  });

  it("listens to Tauri computer:overlay_command and computer:overlay_mode events and unlistens on unmount", async () => {
    const tauri = installMockTauriEvents();
    const { unmount } = render(<DesktopOverlayView />);

    // Flush promise microtasks for plugin:event|listen registration
    await act(async () => {
      await Promise.resolve();
    });

    act(() => {
      tauri.emit(OVERLAY_MODE_EVENT, { mode: "guide_only" });
      tauri.emit(OVERLAY_COMMAND_EVENT, {
        kind: "mark",
        rect: { x: 240, y: 160, width: 120, height: 36 },
        label: "Confirm",
      });
    });

    expect(screen.getByTestId("overlay-mode-pill")).toHaveTextContent("Guide only");
    expect(screen.getByTestId("overlay-mark-label")).toHaveTextContent("Confirm");

    act(() => {
      tauri.emit(OVERLAY_COMMAND_EVENT, { kind: "clear" });
    });

    expect(screen.queryByTestId("overlay-mark")).not.toBeInTheDocument();
    expect(screen.queryByTestId("overlay-mode-pill")).not.toBeInTheDocument();

    unmount();

    await act(async () => {
      await Promise.resolve();
    });

    expect(tauri.unlistenCalls.map((call) => call.event).sort()).toEqual([
      OVERLAY_COMMAND_EVENT,
      OVERLAY_MODE_EVENT,
    ]);
    tauri.cleanup();
  });

  it("handles wrapped Rust OverlayCommandEvent payloads, malformed payloads, and snapshot hydration", async () => {
    const tauri = installMockTauriEvents({
      initialStateResponse: {
        mode: "controlled",
        commands: [
          { kind: "mark", rect: { x: 12, y: 24, width: 64, height: 28 }, label: "Hydrated" },
        ],
      },
    });
    const { unmount } = render(<DesktopOverlayView />);

    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(screen.getByTestId("overlay-mode-pill")).toHaveTextContent("Controlled");
    expect(screen.getByTestId("overlay-mark-label")).toHaveTextContent("Hydrated");

    act(() => {
      tauri.emit(OVERLAY_COMMAND_EVENT, {
        mode: "guide_only",
        command: {
          kind: "mark",
          rect: { x: 200, y: 140, width: 110, height: 34 },
          label: "Wrapped Rust mark",
        },
      });
    });

    expect(screen.getByTestId("overlay-mode-pill")).toHaveAttribute("data-mode", "guide_only");
    expect(screen.getByTestId("overlay-mode-pill")).toHaveTextContent("Guide only");
    expect(screen.getAllByTestId("overlay-mark")).toHaveLength(2);
    expect(screen.getAllByTestId("overlay-mark-label")[1]).toHaveTextContent("Wrapped Rust mark");

    // Malformed payloads are ignored safely without crashing or clearing valid marks.
    act(() => {
      tauri.emit(OVERLAY_COMMAND_EVENT, null);
      tauri.emit(OVERLAY_COMMAND_EVENT, "corrupt");
      tauri.emit(OVERLAY_COMMAND_EVENT, { mode: "guide_only", command: { kind: "mark", rect: "bad" } });
      tauri.emit(OVERLAY_COMMAND_EVENT, { kind: "unknown_kind" });
    });

    expect(screen.getAllByTestId("overlay-mark")).toHaveLength(2);

    unmount();
    tauri.cleanup();
  });

  it("cancels pending pre_click_ripple timers on clear and unmount before 350ms expiry", async () => {
    vi.useFakeTimers();
    const clearTimeoutSpy = vi.spyOn(window, "clearTimeout");
    const tauri = installMockTauriEvents();
    const { unmount } = render(<DesktopOverlayView />);

    await act(async () => {
      await Promise.resolve();
    });

    act(() => {
      tauri.emit(OVERLAY_COMMAND_EVENT, {
        mode: "controlled",
        command: { kind: "pre_click_ripple", x: 180, y: 220 },
      });
    });
    expect(screen.getByTestId("overlay-ripple")).toBeInTheDocument();

    // Clear before expiry cancels the pending 350ms timer immediately.
    act(() => {
      vi.advanceTimersByTime(100);
      tauri.emit(OVERLAY_COMMAND_EVENT, {
        mode: "controlled",
        command: { kind: "clear" },
      });
    });
    expect(screen.queryByTestId("overlay-ripple")).not.toBeInTheDocument();
    expect(clearTimeoutSpy).toHaveBeenCalled();

    // Emit another ripple and unmount before expiry — timer must be cleared cleanly.
    clearTimeoutSpy.mockClear();
    act(() => {
      tauri.emit(OVERLAY_COMMAND_EVENT, {
        mode: "controlled",
        command: { kind: "pre_click_ripple", x: 260, y: 300 },
      });
    });
    expect(screen.getByTestId("overlay-ripple")).toBeInTheDocument();

    unmount();
    expect(clearTimeoutSpy).toHaveBeenCalled();

    // Advancing timers past 350ms after unmount does not throw.
    act(() => {
      vi.advanceTimersByTime(PRE_CLICK_RIPPLE_DURATION_MS + 50);
    });

    clearTimeoutSpy.mockRestore();
    tauri.cleanup();
  });

  it("renders guide-only circles and answer cards and clears them cleanly", async () => {
    const tauri = installMockTauriEvents();
    const { unmount } = render(<DesktopOverlayView mode="guide_only" />);

    await act(async () => {
      await Promise.resolve();
    });

    act(() => {
      tauri.emit(OVERLAY_COMMAND_EVENT, {
        mode: "guide_only",
        command: { kind: "circle", x: 240, y: 180, radius: 30, label: "Click Settings" },
      });
      tauri.emit(OVERLAY_COMMAND_EVENT, {
        mode: "guide_only",
        command: {
          kind: "answer_card",
          x: 360,
          y: 220,
          title: "Next step",
          body: "Open General settings and enable permissions.",
        },
      });
    });

    expect(screen.getByTestId("overlay-circle")).toBeInTheDocument();
    expect(screen.getByTestId("overlay-circle-label")).toHaveTextContent("Click Settings");
    expect(screen.getByTestId("overlay-answer-card")).toBeInTheDocument();
    expect(screen.getByTestId("overlay-answer-title")).toHaveTextContent("Next step");
    expect(screen.getByTestId("overlay-answer-body")).toHaveTextContent(
      "Open General settings and enable permissions.",
    );

    act(() => {
      tauri.emit(OVERLAY_COMMAND_EVENT, { mode: "guide_only", command: { kind: "clear" } });
    });

    expect(screen.queryByTestId("overlay-circle")).not.toBeInTheDocument();
    expect(screen.queryByTestId("overlay-answer-card")).not.toBeInTheDocument();
    unmount();
    tauri.cleanup();
  });

  it("renders DesktopOverlayView directly on #/computer-overlay without Shell chrome", async () => {
    installMockFetch();
    const prevHash = window.location.hash;
    window.location.hash = "#/computer-overlay";
    try {
      render(<App />);
      expect(await screen.findByTestId("desktop-overlay-canvas")).toBeInTheDocument();
      expect(screen.queryByRole("navigation", { name: "Workspace" })).toBeNull();
    } finally {
      window.location.hash = prevHash;
    }
  });
});
