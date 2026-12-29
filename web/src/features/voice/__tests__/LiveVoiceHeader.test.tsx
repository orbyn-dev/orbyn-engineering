import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../../api/client";
import { useDictationStore } from "../state/dictationStore";
import { useLiveVoiceCallStore } from "../state/liveVoiceCallStore";
import { useLiveVoiceUiStore } from "../state/liveVoiceUiStore";
import { useVoiceStore } from "../state/voiceStore";
import { LivePillCoordinator } from "../ui/LivePillCoordinator";
import { LiveVoiceHeader } from "../ui/LiveVoiceHeader";
import { VoiceRuntime } from "../ui/VoiceRuntime";

describe("LiveVoiceHeader", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    useVoiceStore.getState().reset();
    useLiveVoiceUiStore.getState().reset();
    useLiveVoiceCallStore.getState().reset();
    useDictationStore.getState().reset();
    delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
  });

  afterEach(() => {
    cleanup();
    vi.useRealTimers();
    useVoiceStore.getState().reset();
    useLiveVoiceUiStore.getState().reset();
    useLiveVoiceCallStore.getState().reset();
    useDictationStore.getState().reset();
    delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
    vi.restoreAllMocks();
  });

  it("stays hidden when voice is idle and renders docked Antigravity header when active", () => {
    useVoiceStore.setState({ voiceEnabled: true, modelReady: true, phase: "idle" });
    const { container } = render(<LiveVoiceHeader />);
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

  it("does not turn an inactive microphone error into a call on focus", async () => {
    vi.spyOn(api, "pluginsOverview").mockResolvedValue({ voice: { enabled: true } } as never);
    vi.spyOn(api, "subscribeVoiceStream").mockImplementation(() => () => undefined);
    const status = vi.spyOn(api, "voiceStatus").mockResolvedValue({
      ready: true, listening: false, model_installed: true, engine: "os_native",
    });
    render(<><VoiceRuntime threadId="t-denied" /><LiveVoiceHeader /></>);
    await act(async () => {});
    status.mockResolvedValue({
      ready: true, listening: false, model_installed: true, engine: "os_native", error: "Microphone denied",
    });
    await act(async () => { window.dispatchEvent(new Event("focus")); });
    expect(useVoiceStore.getState()).toMatchObject({ error: "Microphone denied", modelReady: true, voiceEnabled: true });
    expect(screen.queryByTestId("live-voice-header")).toBeNull();
    expect(screen.queryByRole("button", { name: /End/ })).toBeNull();
    act(() => useVoiceStore.setState({ phase: "listening", error: "Recording interrupted" }));
    expect(screen.getByRole("alert")).toHaveTextContent("Recording interrupted");
  });

  it("supports mic mute, speaker mute stopping and suppressing TTS, Send, collapse chevron, and red End button", async () => {
    const stopSpy = vi.spyOn(api, "voiceStop").mockResolvedValue({
      stopped: true,
      session_id: "vs-1",
      last_transcript: "Run the checks",
    });
    const stopTtsSpy = vi.spyOn(api, "voiceStopTts").mockResolvedValue({ stopped: true });
    const startRunSpy = vi.spyOn(api, "startRun").mockResolvedValue({
      id: "r-lvh-1",
      thread_id: "t-lvh",
      state: "running",
      prompt: "Run the checks",
      created_at: "2026-12-22T00:00:00Z",
    } as never);
    vi.spyOn(api, "subscribeVoiceStream").mockImplementation(() => () => undefined);
    vi.spyOn(api, "pluginsOverview").mockRejectedValue(new Error("skip bootstrap"));
    vi.spyOn(api, "voiceStatus").mockRejectedValue(new Error("skip bootstrap"));
    useVoiceStore.setState({
      voiceEnabled: true,
      modelReady: true,
      phase: "listening",
      activeSessionId: "vs-1",
      activeThreadId: "t-lvh",
      partialText: "Run the checks",
    });

    render(
      <>
        <VoiceRuntime threadId="t-lvh" />
        <LiveVoiceHeader threadId="t-lvh" />
      </>,
    );

    // Collapse chevron hides normal subtitle, but errors remain visible even while collapsed
    fireEvent.click(screen.getByRole("button", { name: "Collapse live voice details" }));
    expect(screen.queryByText("Run the checks")).toBeNull();
    act(() => {
      useVoiceStore.setState({ error: "Microphone permission denied" });
    });
    expect(screen.getByRole("alert")).toHaveTextContent("Microphone permission denied");
    act(() => {
      useVoiceStore.setState({ error: null });
    });
    fireEvent.click(screen.getByRole("button", { name: "Expand live voice details" }));
    expect(screen.getByText("Run the checks")).toBeVisible();

    // Speaker mute immediately calls voiceStopTts({ muted: true }) and suppresses speaking phase
    const speakerBtn = screen.getByRole("button", { name: "Mute speaker" });
    fireEvent.click(speakerBtn);
    expect(useLiveVoiceUiStore.getState().speakerMuted).toBe(true);
    expect(useVoiceStore.getState().isTtsSuppressed()).toBe(true);
    expect(stopTtsSpy).toHaveBeenCalledTimes(1);
    expect(stopTtsSpy).toHaveBeenLastCalledWith({ muted: true });
    expect(screen.getByRole("button", { name: "Unmute speaker" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    act(() => {
      useVoiceStore.getState().setPhase("speaking");
    });
    expect(useVoiceStore.getState().phase).toBe("idle");
    expect(stopTtsSpy).toHaveBeenCalledTimes(2);
    expect(stopTtsSpy).toHaveBeenLastCalledWith();

    // Speaker unmute calls voiceStopTts({ muted: false }) so future assistant replies speak again
    fireEvent.click(screen.getByRole("button", { name: "Unmute speaker" }));
    expect(useLiveVoiceUiStore.getState().speakerMuted).toBe(false);
    expect(stopTtsSpy).toHaveBeenCalledTimes(3);
    expect(stopTtsSpy).toHaveBeenLastCalledWith({ muted: false });

    // Idle Send delivers captured finalText cleanly even when activeSessionId is null
    act(() => {
      useVoiceStore.setState({
        phase: "idle",
        activeSessionId: null,
        partialText: "",
        finalText: "Send finalized dictation",
      });
    });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send" }));
      for (let i = 0; i < 6; i += 1) await Promise.resolve();
    });
    expect(stopSpy).not.toHaveBeenCalled();
    expect(startRunSpy).toHaveBeenCalledWith("t-lvh", "Send finalized dictation", []);

    // Stop & send delivers captured transcript cleanly from unified header
    act(() => {
      useVoiceStore.setState({ phase: "listening", activeSessionId: "vs-1", partialText: "Run the checks" });
    });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Stop & send" }));
      for (let i = 0; i < 6; i += 1) await Promise.resolve();
    });
    expect(stopSpy).toHaveBeenCalled();
    expect(startRunSpy).toHaveBeenCalledWith("t-lvh", "Run the checks", []);

    // Mic mute pauses capture
    act(() => {
      useVoiceStore.setState({ phase: "listening", activeSessionId: "vs-2" });
    });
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

  it("defers blur/focus auto-handoff solely to LivePillCoordinator and supports explicit pop-out", async () => {
    vi.spyOn(document, "hasFocus").mockReturnValue(true);
    useLiveVoiceUiStore.getState().reset();
    const invoke = vi.fn(async (cmd: string) =>
      cmd === "live_pill_show" ? { visible: true, mode: "voice", keyboard_focused: true } : null,
    );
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

    render(
      <>
        <LivePillCoordinator />
        <LiveVoiceHeader />
      </>,
    );
    expect(screen.getByTestId("live-voice-header")).toBeVisible();

    // Window blur -> single auto-handoff via LivePillCoordinator (nonactivating, no focus: true)
    act(() => {
      window.dispatchEvent(new Event("blur"));
    });
    expect(screen.queryByTestId("live-voice-header")).toBeNull();
    const showCallsAfterBlur = invoke.mock.calls.filter(([cmd]) => cmd === "live_pill_show");
    expect(showCallsAfterBlur).toHaveLength(1);
    expect(showCallsAfterBlur[0]).toEqual(["live_pill_show", { options: { mode: "voice" } }]);

    // Window focus -> docks back in-app and hides floating pill
    act(() => {
      window.dispatchEvent(new Event("focus"));
    });
    expect(screen.getByTestId("live-voice-header")).toBeVisible();
    expect(invoke).toHaveBeenCalledWith("live_pill_hide", undefined);

    // Explicit pop-out -> requests keyboard focus, hands off on confirmation, and stays popped out on focus
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Pop out to floating pill" }));
      await Promise.resolve();
    });
    expect(invoke).toHaveBeenCalledWith("live_pill_show", { options: { mode: "voice", focus: true } });
    expect(screen.queryByTestId("live-voice-header")).toBeNull();
    expect(useLiveVoiceUiStore.getState().handedOffToPill).toBe(true);
    expect(useLiveVoiceUiStore.getState().autoHandedOff).toBe(false);
    act(() => {
      window.dispatchEvent(new Event("blur"));
      window.dispatchEvent(new Event("focus"));
    });
    expect(screen.queryByTestId("live-voice-header")).toBeNull();
  });

  it("UX-489: keeps docked controls, alert, and focus on rejected/unavailable manual pop-out and handles duplicate, cancelled, and late replies", async () => {
    vi.spyOn(document, "hasFocus").mockReturnValue(true);
    let mode: "reject" | "null" | "deferred" = "reject";
    const resolvers: Array<(v: unknown) => void> = [];
    const invoke = vi.fn((cmd: string) => cmd !== "live_pill_show" ? Promise.resolve(null) : mode === "reject" ? Promise.reject(new Error("native show failed")) : mode === "null" ? Promise.resolve(null) : new Promise((r) => { resolvers.push(r); }));
    (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = { invoke, transformCallback: () => 1, unregisterCallback: () => undefined };
    useVoiceStore.setState({ voiceEnabled: true, modelReady: true, autoDeliver: true, phase: "listening" });
    render(<><LivePillCoordinator /><LiveVoiceHeader /></>);

    const popBtn = screen.getByRole("button", { name: "Pop out to floating pill" });
    popBtn.focus();
    await act(async () => { fireEvent.click(popBtn); await Promise.resolve(); });
    expect(invoke).toHaveBeenCalledWith("live_pill_show", { options: { mode: "voice", focus: true } });
    expect(screen.getByRole("button", { name: "End live voice" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Mute microphone" })).toBeVisible();
    expect(screen.getByRole("alert")).toHaveTextContent(/floating pill/i);
    expect(popBtn).toHaveFocus();
    act(() => { window.dispatchEvent(new Event("blur")); window.dispatchEvent(new Event("focus")); });
    expect(screen.getByRole("button", { name: "End live voice" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Mute microphone" })).toBeVisible();

    mode = "null";
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Pop out to floating pill" })); await Promise.resolve(); });
    expect(screen.getByRole("alert")).toHaveTextContent(/floating pill/i);
    expect(useLiveVoiceUiStore.getState().handedOffToPill).toBe(false);

    mode = "deferred";
    invoke.mockClear();
    fireEvent.click(screen.getByRole("button", { name: "Pop out to floating pill" }));
    fireEvent.click(screen.getByRole("button", { name: "Pop out to floating pill" }));
    act(() => { window.dispatchEvent(new Event("blur")); });
    expect(invoke.mock.calls.filter(([c]) => c === "live_pill_show")).toHaveLength(1);
    act(() => { window.dispatchEvent(new Event("focus")); });
    await act(async () => { resolvers.shift()?.({ visible: true, mode: "voice", keyboard_focused: true }); await Promise.resolve(); });
    expect(invoke).toHaveBeenCalledWith("live_pill_hide", undefined);
    expect(useLiveVoiceUiStore.getState().handedOffToPill).toBe(false);

    invoke.mockClear();
    fireEvent.click(screen.getByRole("button", { name: "Pop out to floating pill" }));
    act(() => { window.dispatchEvent(new Event("focus")); });
    fireEvent.click(screen.getByRole("button", { name: "Pop out to floating pill" }));
    const [resolveFirst, resolveSecond] = resolvers.splice(0, 2);
    await act(async () => { resolveSecond?.({ visible: true, mode: "voice", keyboard_focused: true }); await Promise.resolve(); });
    await act(async () => { resolveFirst?.({ visible: true, mode: "voice", keyboard_focused: true }); await Promise.resolve(); });
    expect(invoke).not.toHaveBeenCalledWith("live_pill_hide", undefined);
    expect(useLiveVoiceUiStore.getState().handedOffToPill).toBe(true);

    act(() => { useLiveVoiceUiStore.getState().dockInApp(); });
    invoke.mockClear();
    fireEvent.click(screen.getByRole("button", { name: "Pop out to floating pill" }));
    fireEvent.click(screen.getByRole("button", { name: "End live voice" }));
    await act(async () => { resolvers.shift()?.({ visible: true, mode: "voice", keyboard_focused: true }); await Promise.resolve(); });
    expect(useLiveVoiceUiStore.getState().handedOffToPill).toBe(false);
    expect(invoke.mock.calls.filter(([c]) => c === "live_pill_hide").length).toBeGreaterThanOrEqual(2);
  });

  it("never stacks while LiveVoiceCallOverlay or inline dictation is active, and clears stale errors on stopCall/stopDictation", async () => {
    vi.spyOn(api, "voiceLiveStop").mockResolvedValue({ stopped: true, session_id: "live-1" });
    vi.spyOn(api, "voiceStop").mockResolvedValue({ stopped: true, session_id: "vs-1", last_transcript: null });
    useVoiceStore.setState({ voiceEnabled: true, modelReady: true, autoDeliver: true, phase: "listening", error: "Microphone permission denied" });
    render(<LiveVoiceHeader threadId="t-stack" />);
    expect(screen.getByTestId("live-voice-header")).toBeVisible();

    act(() => useLiveVoiceCallStore.setState({ active: true, status: "listening", threadId: "t-stack" }));
    expect(screen.queryByTestId("live-voice-header")).toBeNull();
    await act(async () => { await useLiveVoiceCallStore.getState().stopCall(); });
    expect(useVoiceStore.getState()).toMatchObject({ error: null, phase: "idle", autoDeliver: true });
    expect(screen.queryByTestId("live-voice-header")).toBeNull();

    act(() => {
      useVoiceStore.setState({ phase: "listening", activeSessionId: "vs-err", autoDeliver: false, error: "Microphone access denied" });
      useDictationStore.setState({ active: true, mode: "toggle", threadId: "t-stack", interimText: "", usedVoiceStore: true });
    });
    expect(screen.queryByTestId("live-voice-header")).toBeNull();
    vi.spyOn(api, "voiceStop").mockRejectedValueOnce(new Error("cancel timeout"));
    await act(async () => { useDictationStore.getState().stopDictation(); for (let i = 0; i < 4; i += 1) await Promise.resolve(); });
    expect(useVoiceStore.getState()).toMatchObject({ error: null, autoDeliver: true, phase: "idle" });
    expect(screen.queryByTestId("live-voice-header")).toBeNull();
  });
});
