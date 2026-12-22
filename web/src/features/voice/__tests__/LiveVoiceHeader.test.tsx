import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../../api/client";
import { useLiveVoiceUiStore } from "../state/liveVoiceUiStore";
import { useVoiceStore } from "../state/voiceStore";
import { LiveVoiceHeader } from "../ui/LiveVoiceHeader";

describe("LiveVoiceHeader", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    useVoiceStore.getState().reset();
    useLiveVoiceUiStore.getState().reset();
    delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
  });

  afterEach(() => {
    cleanup();
    vi.useRealTimers();
    useVoiceStore.getState().reset();
    useLiveVoiceUiStore.getState().reset();
    delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
    vi.restoreAllMocks();
  });

  it("stays hidden when voice is idle and renders docked Antigravity header when active", () => {
    useVoiceStore.setState({ voiceEnabled: true, modelReady: true, phase: "idle" });
    const { container } = render(<LiveVoiceHeader disableAutoHandoff />);
    expect(container.firstChild).toBeNull();

    act(() => {
      useVoiceStore.setState({ phase: "listening" });
    });

    expect(screen.getByTestId("live-voice-header")).toBeVisible();
    expect(screen.getByText("Orbyn Live")).toBeVisible();
    expect(screen.getByTestId("live-voice-timer")).toHaveTextContent("0:00");
    expect(screen.getByText("Listening. Ask anything.")).toBeVisible();

    act(() => {
      vi.advanceTimersByTime(4000);
    });
    expect(screen.getByTestId("live-voice-timer")).toHaveTextContent("0:04");
  });

  it("supports mic mute, speaker toggle, collapse chevron, and red End button", async () => {
    vi.spyOn(api, "voiceStop").mockResolvedValue({
      stopped: true,
      session_id: "vs-1",
      last_transcript: null,
    });
    useVoiceStore.setState({
      voiceEnabled: true,
      modelReady: true,
      phase: "listening",
      activeSessionId: "vs-1",
    });

    render(<LiveVoiceHeader disableAutoHandoff />);

    // Collapse chevron hides subtitle
    fireEvent.click(screen.getByRole("button", { name: "Collapse live voice details" }));
    expect(screen.queryByText("Listening. Ask anything.")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Expand live voice details" }));
    expect(screen.getByText("Listening. Ask anything.")).toBeVisible();

    // Speaker mute toggle
    const speakerBtn = screen.getByRole("button", { name: "Mute speaker" });
    fireEvent.click(speakerBtn);
    expect(useLiveVoiceUiStore.getState().speakerMuted).toBe(true);
    expect(screen.getByRole("button", { name: "Unmute speaker" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );

    // Mic mute pauses capture
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Mute microphone" }));
      await Promise.resolve();
    });
    expect(useLiveVoiceUiStore.getState().micMuted).toBe(true);
    expect(screen.getByText("Microphone muted")).toBeVisible();

    // Red End button stops and hides docked header
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "End live voice" }));
      await Promise.resolve();
    });
    expect(useVoiceStore.getState().phase).toBe("idle");
    expect(screen.queryByTestId("live-voice-header")).toBeNull();
  });

  it("hands off cleanly to the floating pill on pop-out and window blur/focus", () => {
    const invoke = vi.fn().mockResolvedValue(null);
    (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {
      invoke,
      transformCallback: () => 1,
      unregisterCallback: () => undefined,
    };

    useVoiceStore.setState({
      voiceEnabled: true,
      modelReady: true,
      phase: "listening",
    });

    render(<LiveVoiceHeader />);
    expect(screen.getByTestId("live-voice-header")).toBeVisible();

    // Window blur -> automatic handoff to floating pill
    act(() => {
      window.dispatchEvent(new Event("blur"));
    });
    expect(screen.queryByTestId("live-voice-header")).toBeNull();
    expect(invoke).toHaveBeenCalledWith("live_pill_show", { options: { mode: "voice" } });

    // Window focus -> docks back in-app and hides floating pill
    act(() => {
      window.dispatchEvent(new Event("focus"));
    });
    expect(screen.getByTestId("live-voice-header")).toBeVisible();
    expect(invoke).toHaveBeenCalledWith("live_pill_hide", undefined);

    // Explicit pop-out -> hands off and stays popped out even on focus
    fireEvent.click(screen.getByRole("button", { name: "Pop out to floating pill" }));
    expect(screen.queryByTestId("live-voice-header")).toBeNull();
    expect(useLiveVoiceUiStore.getState().handedOffToPill).toBe(true);
    expect(useLiveVoiceUiStore.getState().autoHandedOff).toBe(false);
  });
});
