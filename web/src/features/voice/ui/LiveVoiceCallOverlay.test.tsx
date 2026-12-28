import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../../api/client";
import { useLiveVoiceCallStore, type LiveCallStatus } from "../state/liveVoiceCallStore";
import { useVoiceStore } from "../state/voiceStore";
import { LiveVoiceCallOverlay } from "./LiveVoiceCallOverlay";

function pressEsc() {
  document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", cancelable: true }));
}

describe("LiveVoiceCallOverlay honest captions, turn notices & smart Esc (#4892)", () => {
  beforeEach(() => {
    window.localStorage.clear();
    useVoiceStore.getState().reset();
    useLiveVoiceCallStore.getState().reset();
  });

  afterEach(() => {
    cleanup();
    vi.useRealTimers();
    useVoiceStore.getState().reset();
    useLiveVoiceCallStore.getState().reset();
    vi.restoreAllMocks();
  });

  it("renders waiting_for_more and working_in_background status copy plus calm non-fatal turnNotice pill", () => {
    useLiveVoiceCallStore.setState({
      active: true,
      status: "waiting_for_more",
      threadId: "t-live",
      startedAt: Date.now(),
      turnNotice: { kind: "merged", message: "Merged with your previous thought." },
      error: null,
    });

    render(<LiveVoiceCallOverlay threadId="t-live" />);
    const overlay = screen.getByTestId("live-voice-call-overlay");
    expect(overlay).toHaveAttribute("data-call-status", "waiting_for_more");
    expect(screen.getByText("Full-duplex · Listening…")).toBeVisible();

    const notice = screen.getByTestId("live-call-turn-notice");
    expect(notice).toHaveAttribute("role", "status");
    expect(notice).toHaveAttribute("data-notice-kind", "merged");
    expect(notice).toHaveTextContent("Merged with your previous thought.");
    expect(screen.queryByTestId("live-call-error")).toBeNull();

    act(() => {
      useLiveVoiceCallStore.setState({
        status: "working_in_background",
        turnNotice: { kind: "working_in_background", message: "Builder is running tests." },
      });
    });
    expect(screen.getByText("Full-duplex · Working in background")).toBeVisible();
    expect(screen.getByTestId("live-call-turn-notice")).toHaveTextContent("Builder is running tests.");
  });

  it("never renders 'Listening — interrupt anytime.' on error and wires Retry button to startCall({ threadId, provider })", async () => {
    const user = userEvent.setup();
    const startSpy = vi.spyOn(useLiveVoiceCallStore.getState(), "startCall").mockResolvedValue(true);

    useLiveVoiceCallStore.setState({
      active: true,
      status: "error",
      threadId: "t-retry",
      provider: "openai_realtime",
      userCaption: "Check CI status",
      assistantCaption: "",
      error: "Live connection dropped",
      startedAt: Date.now(),
    });

    render(<LiveVoiceCallOverlay threadId="t-retry" />);
    expect(screen.getByTestId("live-call-error")).toHaveTextContent("Live connection dropped");
    const assistant = screen.getByTestId("live-call-assistant-caption");
    expect(assistant).not.toHaveTextContent("Listening — interrupt anytime.");
    expect(assistant).toHaveTextContent("Voice connection paused — retry or end call.");

    const retryBtn = screen.getByRole("button", { name: "Retry live voice call" });
    await user.click(retryBtn);
    expect(startSpy).toHaveBeenCalledWith({ threadId: "t-retry", provider: "openai_realtime" });

    // Retry button hides once recovered to listening.
    act(() => {
      useLiveVoiceCallStore.setState({ status: "listening", error: null });
    });
    expect(screen.queryByRole("button", { name: "Retry live voice call" })).toBeNull();
  });

  it("uses smart Esc: single Esc interrupts speaking/thinking, double Esc within 1000ms stops call, and single Esc stops idle/error/muted calls", async () => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-12-25T12:00:00.000Z"));
    const interruptSpy = vi.spyOn(api, "voiceLiveInterrupt").mockResolvedValue({ ok: true });
    const stopSpy = vi.spyOn(api, "voiceLiveStop").mockResolvedValue({ stopped: true, session_id: "lv-esc" });

    useLiveVoiceCallStore.setState({
      active: true,
      sessionId: "lv-esc",
      status: "speaking",
      threadId: "t-esc",
      micMuted: false,
      startedAt: Date.now(),
    });
    render(<LiveVoiceCallOverlay threadId="t-esc" />);

    expect(screen.getByRole("button", { name: "Interrupt assistant" })).toHaveTextContent("Esc");
    expect(screen.getByRole("button", { name: "End call" })).toHaveTextContent("Esc×2");

    // 1. Single Esc while speaking -> interrupts, call stays active.
    act(() => pressEsc());
    expect(interruptSpy).toHaveBeenCalledTimes(1);
    expect(stopSpy).not.toHaveBeenCalled();
    expect(useLiveVoiceCallStore.getState()).toMatchObject({ active: true, status: "listening" });

    // 2. After > 1000 ms, thinking + single Esc -> interrupts again instead of stopping call.
    act(() => {
      vi.advanceTimersByTime(1100);
      useLiveVoiceCallStore.setState({ status: "thinking" });
    });
    expect(screen.getByRole("button", { name: "Interrupt assistant" })).toBeVisible();
    act(() => pressEsc());
    expect(interruptSpy).toHaveBeenCalledTimes(2);
    expect(stopSpy).not.toHaveBeenCalled();
    expect(useLiveVoiceCallStore.getState().active).toBe(true);

    // 3. Second Esc within 1000 ms -> stops the whole call even if status were still speaking.
    act(() => {
      vi.advanceTimersByTime(400);
      useLiveVoiceCallStore.setState({ status: "speaking" });
      pressEsc();
    });
    expect(stopSpy).toHaveBeenCalledTimes(1);
    expect(useLiveVoiceCallStore.getState().active).toBe(false);

    // 4. Single Esc immediately ends call for non-interruptible statuses and when muted.
    const nonInterruptible: Array<{ status: LiveCallStatus; micMuted?: boolean }> = [
      { status: "listening" },
      { status: "waiting_for_more" },
      { status: "working_in_background" },
      { status: "connecting" },
      { status: "error" },
      { status: "speaking", micMuted: true },
    ];
    for (const caseSpec of nonInterruptible) {
      stopSpy.mockClear();
      interruptSpy.mockClear();
      act(() => {
        vi.advanceTimersByTime(1500);
        useLiveVoiceCallStore.setState({
          active: true,
          sessionId: "lv-esc",
          status: caseSpec.status,
          micMuted: Boolean(caseSpec.micMuted),
          threadId: "t-esc",
          startedAt: Date.now(),
        });
      });
      expect(screen.getByRole("button", { name: "End call" })).toHaveTextContent("Esc");
      act(() => pressEsc());
      expect(interruptSpy).not.toHaveBeenCalled();
      expect(stopSpy).toHaveBeenCalledTimes(1);
      expect(useLiveVoiceCallStore.getState().active).toBe(false);
    }
    vi.useRealTimers();
    await waitFor(() => expect(useLiveVoiceCallStore.getState().active).toBe(false));
  });

  it("ignores held key auto-repeat on Escape and M and resets stale Esc timestamp on error/connecting", () => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-12-25T12:00:00.000Z"));
    const interruptSpy = vi.spyOn(api, "voiceLiveInterrupt").mockResolvedValue({ ok: true });
    const stopSpy = vi.spyOn(api, "voiceLiveStop").mockResolvedValue({ stopped: true, session_id: "lv-rep" });
    const muteSpy = vi.spyOn(api, "voiceLiveMute").mockResolvedValue({ ok: true, muted: true });

    useLiveVoiceCallStore.setState({
      active: true,
      sessionId: "lv-rep",
      status: "speaking",
      threadId: "t-rep",
      micMuted: false,
      startedAt: Date.now(),
    });
    render(<LiveVoiceCallOverlay threadId="t-rep" />);

    // First non-repeat Esc interrupts.
    act(() => pressEsc());
    expect(interruptSpy).toHaveBeenCalledTimes(1);
    expect(stopSpy).not.toHaveBeenCalled();

    // Held Esc auto-repeat within 1000 ms must NOT trigger a synthetic double-Esc hangup.
    act(() => {
      vi.advanceTimersByTime(150);
      document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", repeat: true, cancelable: true }));
    });
    expect(stopSpy).not.toHaveBeenCalled();
    expect(useLiveVoiceCallStore.getState().active).toBe(true);

    // Held M auto-repeat must NOT toggle mute.
    act(() => {
      document.dispatchEvent(new KeyboardEvent("keydown", { key: "m", repeat: true, cancelable: true }));
    });
    expect(muteSpy).not.toHaveBeenCalled();

    // Entering error/connecting clears lastInterruptEscAtRef so Retry -> speaking + single Esc interrupts cleanly.
    act(() => {
      vi.advanceTimersByTime(200);
      useLiveVoiceCallStore.setState({ status: "error", error: "Transient disconnect" });
    });
    act(() => {
      vi.advanceTimersByTime(100);
      useLiveVoiceCallStore.setState({ status: "connecting", error: null });
    });
    act(() => {
      vi.advanceTimersByTime(100);
      useLiveVoiceCallStore.setState({ status: "speaking", error: null });
    });
    act(() => pressEsc());
    expect(interruptSpy).toHaveBeenCalledTimes(2);
    expect(stopSpy).not.toHaveBeenCalled();
    expect(useLiveVoiceCallStore.getState().active).toBe(true);
  });

  it.each([
    { label: "thread", threadId: "t-voice", voiceId: "sage", before: "Sage" },
    { label: "draft", threadId: undefined, voiceId: "sage", before: "Sage" },
    { label: "missing-preset", threadId: "t-voice", voiceId: "missing-synthetic-id", before: "missing-synthetic-id" },
  ])("UX-490: includes selected voice in accessible name and returns focus on keyboard selection ($label)", async ({ threadId, voiceId, before }) => {
    const user = userEvent.setup();
    useLiveVoiceCallStore.setState({
      active: true, status: "listening", sessionId: "lv-label", threadId: threadId ?? null,
      catalogLoaded: true, pickerOpen: false, voiceId, micMuted: true,
    });
    render(<LiveVoiceCallOverlay threadId={threadId} projectId="p-voice" />);
    const trigger = screen.getByRole("button", { name: `Switch voice, current: ${before}` });
    expect(trigger).toBeVisible();
    trigger.focus();
    await user.keyboard("{Enter}");
    const atlas = screen.getByRole("button", { name: /^Atlas/ });
    atlas.focus();
    await user.keyboard("{Enter}");
    await waitFor(() => expect(useLiveVoiceCallStore.getState().voiceId).toBe("atlas"));
    await user.keyboard("{Escape}");
    await waitFor(() => expect(useLiveVoiceCallStore.getState().pickerOpen).toBe(false));
    const updated = screen.getByRole("button", { name: "Switch voice, current: Atlas" });
    expect(updated).toBe(trigger);
    expect(updated).toHaveFocus();
    expect(useLiveVoiceCallStore.getState().active).toBe(true);
  });
});
