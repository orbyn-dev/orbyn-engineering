import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { LivePillView } from "./LivePillView";
import {
  formatElapsedTimer,
  formatShortcutBadge,
  isLivePillRoute,
  parseInitialModeFromHash,
  pillDimensionsForMode,
  resolveEffectivePillMode,
  INITIAL_LIVE_PILL_SNAPSHOT,
} from "./livePillModel";

describe("livePillModel helpers", () => {
  it("formats elapsed timer cleanly", () => {
    expect(formatElapsedTimer(0)).toBe("0:00");
    expect(formatElapsedTimer(4)).toBe("0:04");
    expect(formatElapsedTimer(65)).toBe("1:05");
    expect(formatElapsedTimer(-3)).toBe("0:00");
  });

  it("formats shortcut badges for macOS and non-macOS", () => {
    expect(formatShortcutBadge("Option+Shift+Space", true)).toBe("⌥⇧Space");
    expect(formatShortcutBadge("Command+K", true)).toBe("⌘K");
    expect(formatShortcutBadge("Alt+Shift+Space", false)).toBe("Alt+Shift+Space");
  });

  it("prioritizes approval/takeover over voice over ready", () => {
    expect(resolveEffectivePillMode(INITIAL_LIVE_PILL_SNAPSHOT)).toBe("ready");
    expect(
      resolveEffectivePillMode({
        ...INITIAL_LIVE_PILL_SNAPSHOT,
        voicePhase: "listening",
      }),
    ).toBe("voice");
    expect(
      resolveEffectivePillMode({
        ...INITIAL_LIVE_PILL_SNAPSHOT,
        voicePhase: "listening",
        pendingApproval: { id: "a1", appName: "Terminal", actionSummary: "Click Run" },
      }),
    ).toBe("approval");
    expect(
      resolveEffectivePillMode({
        ...INITIAL_LIVE_PILL_SNAPSHOT,
        computerPaused: true,
      }),
    ).toBe("approval");
  });

  it("parses #/live-pill route and optional mode hint", () => {
    expect(isLivePillRoute("#/live-pill")).toBe(true);
    expect(isLivePillRoute("#/live-pill?mode=voice")).toBe(true);
    expect(isLivePillRoute("#/computer-overlay")).toBe(false);
    expect(parseInitialModeFromHash("#/live-pill?mode=approval")).toBe("approval");
    expect(parseInitialModeFromHash("#/live-pill?mode=invalid")).toBeNull();
    expect(pillDimensionsForMode("ready")).toEqual({ width: 348, height: 56 });
    expect(pillDimensionsForMode("voice")).toEqual({ width: 432, height: 64 });
    expect(pillDimensionsForMode("approval")).toEqual({ width: 456, height: 152 });
  });
});

describe("LivePillView", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
  });

  afterEach(() => {
    cleanup();
    vi.useRealTimers();
    delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
    vi.restoreAllMocks();
  });

  it("renders Skydive Ready state and transitions to Live Voice on mic click", () => {
    const onControlComputer = vi.fn();
    const onStartVoice = vi.fn();
    const onDismiss = vi.fn();

    render(
      <LivePillView
        disableBridge
        onControlComputer={onControlComputer}
        onStartVoice={onStartVoice}
        onDismiss={onDismiss}
      />,
    );

    const pill = screen.getByTestId("live-pill");
    expect(pill).toHaveAttribute("data-mode", "ready");
    expect(screen.getByRole("button", { name: "Control computer" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Start Live Voice" })).toBeVisible();

    fireEvent.click(screen.getByRole("button", { name: "Dismiss floating pill" }));
    expect(onDismiss).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByRole("button", { name: "Start Live Voice" }));
    expect(onStartVoice).toHaveBeenCalledTimes(1);
    expect(screen.getByTestId("live-pill")).toHaveAttribute("data-mode", "voice");
  });

  it("renders Live Voice Orb state with ticking timer, mute/speaker toggles, and End", () => {
    const onToggleMute = vi.fn();
    const onToggleSpeaker = vi.fn();
    const onEndVoice = vi.fn();

    render(
      <LivePillView
        disableBridge
        initialState={{
          mode: "voice",
          voicePhase: "listening",
          voiceElapsedSec: 4,
          voiceCaption: "Listening. Ask anything.",
          vadActive: true,
        }}
        onToggleMute={onToggleMute}
        onToggleSpeaker={onToggleSpeaker}
        onEndVoice={onEndVoice}
      />,
    );

    expect(screen.getByTestId("live-pill")).toHaveAttribute("data-mode", "voice");
    expect(screen.getByTestId("live-pill-orb")).toHaveAttribute("data-active", "true");
    expect(screen.getByTestId("live-pill-timer")).toHaveTextContent("0:04");
    expect(screen.getByText("Listening. Ask anything.")).toBeVisible();

    act(() => {
      vi.advanceTimersByTime(2000);
    });
    expect(screen.getByTestId("live-pill-timer")).toHaveTextContent("0:06");

    fireEvent.click(screen.getByRole("button", { name: "Mute microphone" }));
    expect(onToggleMute).toHaveBeenCalledWith(true);
    expect(screen.getByText("Microphone muted")).toBeVisible();

    fireEvent.click(screen.getByRole("button", { name: "Mute speaker" }));
    expect(onToggleSpeaker).toHaveBeenCalledWith(true);

    fireEvent.click(screen.getByRole("button", { name: "End live voice" }));
    expect(onEndVoice).toHaveBeenCalledTimes(1);
    expect(screen.getByTestId("live-pill")).toHaveAttribute("data-mode", "ready");
  });

  it("renders Floating Approval / Takeover state with Reject, Allow once, Always allow, and Esc×2 Stop", () => {
    const onDecideApproval = vi.fn();
    const onPanicStop = vi.fn();

    render(
      <LivePillView
        disableBridge
        initialState={{
          mode: "approval",
          computerActive: true,
          computerAppName: "Terminal",
          pendingApproval: {
            id: "appr-4548",
            appName: "Terminal",
            actionSummary: "Click Run build in Terminal",
          },
        }}
        onDecideApproval={onDecideApproval}
        onPanicStop={onPanicStop}
      />,
    );

    expect(screen.getByTestId("live-pill")).toHaveAttribute("data-mode", "approval");
    expect(screen.getByText("Terminal")).toBeVisible();
    expect(screen.getByText("Click Run build in Terminal")).toBeVisible();
    expect(screen.getByRole("button", { name: "Reject" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Allow once" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Always allow" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Stop computer use (Esc×2)" })).toBeVisible();

    fireEvent.click(screen.getByRole("button", { name: "Allow once" }));
    expect(onDecideApproval).toHaveBeenCalledWith("appr-4548", "allow_once");
  });

  it("invokes Tauri drag, bounds, and safety commands through __TAURI_INTERNALS__", async () => {
    const listeners = new Map<string, (event: unknown) => void>();
    const callbacks = new Map<number, (event: unknown) => void>();
    let nextCb = 1;

    const invoke = vi.fn((command: string, args?: Record<string, unknown>) => {
      if (command === "plugin:event|listen" && args) {
        const eventName = String(args.event);
        const handlerId = Number(args.handler);
        const cb = callbacks.get(handlerId);
        if (cb) listeners.set(eventName, cb);
        return Promise.resolve(handlerId);
      }
      if (command === "live_pill_state") {
        return Promise.resolve({ visible: true, mode: "ready" });
      }
      return Promise.resolve(null);
    });

    (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {
      invoke,
      transformCallback: (cb: (event: unknown) => void) => {
        const id = nextCb++;
        callbacks.set(id, cb);
        return id;
      },
      unregisterCallback: (id: number) => {
        callbacks.delete(id);
      },
    };

    render(<LivePillView />);

    await act(async () => {
      await Promise.resolve();
    });

    fireEvent.mouseDown(screen.getByRole("button", { name: "Move floating pill" }), { button: 0 });
    expect(invoke).toHaveBeenCalledWith("plugin:window|start_dragging", undefined);

    // Simulate human takeover event from Rust computer_safety
    act(() => {
      listeners.get("computer:paused_by_human")?.({
        payload: { message: "Paused — pointer moved" },
      });
    });

    expect(screen.getByTestId("live-pill")).toHaveAttribute("data-mode", "approval");
    expect(screen.getByText("Paused — pointer moved")).toBeVisible();

    fireEvent.click(screen.getByRole("button", { name: "Stop computer use (Esc×2)" }));
    expect(invoke).toHaveBeenCalledWith("computer_safety_panic_stop", undefined);
  });
});
