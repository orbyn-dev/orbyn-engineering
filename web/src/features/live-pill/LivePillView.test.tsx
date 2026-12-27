import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../api/client";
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

function installMockTauriBridge(opts?: {
  onInvoke?: (command: string, args?: Record<string, unknown>) => unknown;
}) {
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
    if (opts?.onInvoke) {
      const custom = opts.onInvoke(command, args);
      if (custom !== undefined) return custom;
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

  return { invoke, listeners };
}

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

    expect(screen.getByTestId("live-pill")).toHaveAttribute("data-mode", "ready");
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
    const stopTtsSpy = vi.spyOn(api, "voiceStopTts").mockResolvedValue({ stopped: true });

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
    expect(stopTtsSpy).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "Unmute speaker" }));
    expect(onToggleSpeaker).toHaveBeenCalledWith(false);
    expect(stopTtsSpy).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "End live voice" }));
    expect(onEndVoice).toHaveBeenCalledTimes(1);
    expect(screen.getByTestId("live-pill")).toHaveAttribute("data-mode", "ready");
  });

  it("keeps approval buttons busy until main sync clears pendingApproval or reports decisionError", async () => {
    const { invoke, listeners } = installMockTauriBridge();

    render(
      <LivePillView
        initialState={{
          mode: "approval",
          computerActive: true,
          computerAppName: "Terminal",
          pendingApproval: {
            id: "appr-4548",
            appName: "Terminal",
            appId: "terminal",
            bundleOrAumid: "com.apple.Terminal",
            actionSummary: "Click Run build in Terminal",
          },
        }}
      />,
    );

    await act(async () => {
      await Promise.resolve();
    });

    fireEvent.click(screen.getByRole("button", { name: "Allow once" }));

    // Routed through typed Rust command (never plugin:event|emit), and stays busy until main responds.
    expect(invoke).toHaveBeenCalledWith("live_pill_action", {
      action: {
        kind: "approval_decide",
        approvalId: "appr-4548",
        decision: "allow_once",
        appId: "terminal",
        bundleOrAumid: "com.apple.Terminal",
        displayName: "Terminal",
      },
    });
    expect(invoke).not.toHaveBeenCalledWith("plugin:event|emit", expect.anything());
    expect(screen.getByRole("button", { name: "Allow once" })).toBeDisabled();
    expect(screen.getByText("Click Run build in Terminal")).toBeVisible();

    // Main sync reports an error -> unlocks buttons and shows alert
    act(() => {
      listeners.get("live-pill://sync")?.({
        payload: { decisionError: "Approval failed. Try again." },
      });
    });
    expect(screen.getByRole("alert")).toHaveTextContent("Approval failed. Try again.");
    expect(screen.getByRole("button", { name: "Allow once" })).toBeEnabled();

    // Main sync clears pendingApproval -> leaves approval mode
    act(() => {
      listeners.get("live-pill://sync")?.({
        payload: { pendingApproval: null, decisionError: null, computerActive: false },
      });
    });
    expect(screen.getByTestId("live-pill")).toHaveAttribute("data-mode", "ready");
  });

  it("routes voice actions via live_pill_action without calling voice_start directly and ignores stale initial state", async () => {
    let resolveInitialState!: (val: unknown) => void;
    const initialStatePromise = new Promise((resolve) => {
      resolveInitialState = resolve;
    });

    const { invoke, listeners } = installMockTauriBridge({
      onInvoke: (command) => {
        if (command === "live_pill_state") return initialStatePromise;
        return undefined;
      },
    });

    render(<LivePillView />);

    // Live takeover event arrives BEFORE live_pill_state resolves.
    act(() => {
      listeners.get("computer:paused_by_human")?.({
        payload: { message: "Paused — pointer moved" },
      });
    });
    expect(screen.getByTestId("live-pill")).toHaveAttribute("data-mode", "approval");

    // Stale live_pill_state("ready") resolves late and must NOT overwrite the live approval mode.
    await act(async () => {
      resolveInitialState({ visible: true, mode: "ready" });
      await Promise.resolve();
    });
    expect(screen.getByTestId("live-pill")).toHaveAttribute("data-mode", "approval");

    fireEvent.mouseDown(screen.getByRole("button", { name: "Move floating pill" }), { button: 0 });
    expect(invoke).toHaveBeenCalledWith("plugin:window|start_dragging", undefined);

    const panicStopBtn = screen.getByRole("button", { name: "Esc×2 Stop — stop computer use" });
    expect(panicStopBtn).toHaveTextContent("Esc×2 Stop");
    fireEvent.click(panicStopBtn);
    expect(invoke).toHaveBeenCalledWith("computer_safety_panic_stop", undefined);
    expect(invoke).toHaveBeenCalledWith("live_pill_action", {
      action: { kind: "computer_panic_stop" },
    });

    // Clicking mic in ready mode routes via live_pill_action (never direct voice_start)
    fireEvent.click(screen.getByRole("button", { name: "Start Live Voice" }));
    expect(invoke).toHaveBeenCalledWith("live_pill_action", {
      action: { kind: "voice_start" },
    });
    expect(invoke).not.toHaveBeenCalledWith("voice_start", expect.anything());

    // Speaker mute routes via live_pill_action to main (never direct api.voiceStopTts from pill)
    const stopTtsSpy = vi.spyOn(api, "voiceStopTts").mockResolvedValue({ stopped: true });
    fireEvent.click(screen.getByRole("button", { name: "Mute speaker" }));
    expect(invoke).toHaveBeenCalledWith("live_pill_action", {
      action: { kind: "speaker_toggle_mute", muted: true },
    });
    expect(stopTtsSpy).not.toHaveBeenCalled();
  });

  it("sets voicePhase to listening when initial invokeLivePillState returns mode voice", async () => {
    installMockTauriBridge({
      onInvoke: (command) => {
        if (command === "live_pill_state") return Promise.resolve({ visible: true, mode: "voice" });
        return undefined;
      },
    });
    render(<LivePillView />);
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(screen.getByTestId("live-pill")).toHaveAttribute("data-mode", "voice");
    expect(screen.getByTestId("live-pill-orb")).toHaveAttribute("data-active", "true");
  });

  it("clears busy approval state and surfaces an error when live_pill_action IPC rejects", async () => {
    const errorSpy = vi.spyOn(console, "error").mockImplementation(() => undefined);
    installMockTauriBridge({
      onInvoke: (command) => {
        if (command === "live_pill_action") return Promise.reject(new Error("ipc disconnected"));
        return undefined;
      },
    });
    render(
      <LivePillView
        initialState={{
          mode: "approval",
          computerActive: true,
          pendingApproval: { id: "ap-fail-1", appName: "Figma", actionSummary: "Click Export" },
        }}
      />,
    );

    const allowOnce = screen.getByRole("button", { name: "Allow once" });
    fireEvent.click(allowOnce);
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(screen.getByText("Couldn't send decision to Orbyn. Try again.")).toBeInTheDocument();
    expect(allowOnce).toBeEnabled();
    expect(errorSpy).toHaveBeenCalledWith('[live-pill] IPC command "live_pill_action" failed:', expect.any(Error));
    errorSpy.mockRestore();
  });

  it("shows a visible alert and keeps computer control active when panic-stop IPC rejects", async () => {
    const errorSpy = vi.spyOn(console, "error").mockImplementation(() => undefined);
    installMockTauriBridge({
      onInvoke: (command) => {
        if (command === "computer_safety_panic_stop") return Promise.reject(new Error("panic ipc failed"));
        return undefined;
      },
    });
    render(
      <LivePillView
        initialState={{
          mode: "approval",
          computerActive: true,
          computerAppName: "Figma",
        }}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: "Esc×2 Stop — stop computer use" }));
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });

    const alert = screen.getByRole("alert");
    expect(alert).toBeVisible();
    expect(alert).toHaveTextContent("Couldn't send panic stop. Try pressing Esc twice.");
    expect(screen.getByTestId("live-pill")).toHaveAttribute("data-mode", "approval");
    expect(screen.getByRole("button", { name: "Esc×2 Stop — stop computer use" })).toBeInTheDocument();
    errorSpy.mockRestore();
  });

  it("ignores stale approval_decide rejections after a newer pendingApproval arrives", async () => {
    const errorSpy = vi.spyOn(console, "error").mockImplementation(() => undefined);
    let rejectFirst!: (reason: unknown) => void;
    const { listeners } = installMockTauriBridge({
      onInvoke: (command) => {
        if (command === "live_pill_action") {
          return new Promise((_resolve, reject) => { rejectFirst = reject; });
        }
        return undefined;
      },
    });
    render(
      <LivePillView
        initialState={{
          mode: "approval",
          computerActive: true,
          pendingApproval: { id: "ap-old", appName: "Figma", actionSummary: "Click Export" },
        }}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: "Allow once" }));

    act(() => {
      listeners.get("live-pill://sync")?.({
        payload: {
          pendingApproval: { id: "ap-new", appName: "Safari", actionSummary: "Submit form" },
        },
      });
    });

    await act(async () => {
      rejectFirst(new Error("stale ipc failure"));
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByText("Submit form")).toBeInTheDocument();
    errorSpy.mockRestore();
  });

  it("releases keyboard focus on Escape without dismissing the pill", () => {
    const { invoke } = installMockTauriBridge();
    render(<LivePillView initialState={{ mode: "ready" }} />);
    fireEvent.keyDown(window, { key: "Escape" });
    expect(invoke).toHaveBeenCalledWith("live_pill_action", {
      action: { kind: "release_focus" },
    });
  });
});
