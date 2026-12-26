import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiFailure, api } from "../../../api/client";
import type { LiveTalkerStatus, LiveVoiceStreamHandlers } from "../../../api/types";
import {
  isDesktopLiveCaptureAvailable, setDesktopLiveCaptureMuted,
  setDesktopLiveCaptureSpeaking, startDesktopLiveCapture, stopDesktopLiveCapture,
} from "../api/voiceBridgeDesktop";
import { useLiveVoiceCallStore } from "../state/liveVoiceCallStore";
import { useVoiceStore } from "../state/voiceStore";

type InvokeFn = (command: string, args?: Record<string, unknown>) => unknown;
const setBridge = (invoke?: InvokeFn) => {
  const w = window as unknown as { __TAURI_INTERNALS__?: { invoke: InvokeFn } };
  if (invoke) w.__TAURI_INTERNALS__ = { invoke };
  else delete w.__TAURI_INTERNALS__;
};
const liveStatus = (patch: Partial<LiveTalkerStatus>): LiveTalkerStatus => ({
  active: true, session_id: "desk-1", provider: "local_hybrid", thread_id: "t-desk", locale: "en-US",
  tools: ["delegate_task"], screen_frames_enabled: false, key_configured: true, muted: false,
  last_announcement: null, error: null, ...patch,
});

describe("Desktop Live Voice Capture Bridge & Store Wiring (#4660)", () => {
  beforeEach(() => { setBridge(); window.localStorage.clear(); useVoiceStore.getState().reset(); useLiveVoiceCallStore.getState().reset(); });
  afterEach(() => { useLiveVoiceCallStore.getState().reset(); useVoiceStore.getState().reset(); setBridge(); vi.restoreAllMocks(); });

  it("no-ops cleanly in browser-only mode and omits external_audio", async () => {
    expect(isDesktopLiveCaptureAvailable()).toBe(false);
    expect(await startDesktopLiveCapture({ sessionId: "s-1", provider: "local_hybrid" })).toBe(false);
    expect(await setDesktopLiveCaptureMuted(true)).toBe(false);
    expect(await setDesktopLiveCaptureSpeaking(true)).toBe(false);
    expect(await stopDesktopLiveCapture()).toBe(false);
    const startSpy = vi.spyOn(api, "voiceLiveStart").mockResolvedValue(liveStatus({ session_id: "web-1", thread_id: "t-1" }));
    vi.spyOn(api, "subscribeVoiceLiveStream").mockImplementation(() => () => undefined);
    vi.spyOn(api, "voiceLiveStop").mockResolvedValue({ stopped: true, session_id: "web-1" });
    expect(await useLiveVoiceCallStore.getState().startCall({ threadId: "t-1" })).toBe(true);
    expect(startSpy.mock.calls[0]?.[0]).not.toHaveProperty("external_audio");
    await useLiveVoiceCallStore.getState().stopCall();
  });

  it("starts with external_audio:true on desktop, syncs speaking/mute without stale reverts, and tears down cleanly", async () => {
    const invokeSpy = vi.fn<InvokeFn>().mockResolvedValue({ active: true });
    setBridge(invokeSpy);
    const configSpy = vi.spyOn(api, "voiceConfig").mockResolvedValue({
      enabled: true, engine: "os_native", hotkey: "Option+Space", floating_pill: true, tts_replies: true,
      include_active_window_default: false, mode: "continuous", live_provider: "local_hybrid",
      locale: "vi-VN", turn_end_silence_ms: 680, tts_rate: 1.15, voice_name: "sage",
    });
    const startSpy = vi.spyOn(api, "voiceLiveStart").mockResolvedValue(liveStatus({ locale: "vi-VN" }));
    const muteSpy = vi.spyOn(api, "voiceLiveMute").mockImplementation(async ({ muted }) => ({ ok: true, muted }));
    const interruptSpy = vi.spyOn(api, "voiceLiveInterrupt").mockResolvedValue({ ok: true });
    const stopSpy = vi.spyOn(api, "voiceLiveStop").mockResolvedValue({ stopped: true, session_id: "desk-1" });
    const handlersRef: { current: LiveVoiceStreamHandlers | null } = { current: null };
    vi.spyOn(api, "subscribeVoiceLiveStream").mockImplementation((h) => { handlersRef.current = h; return () => undefined; });

    expect(await useLiveVoiceCallStore.getState().startCall({ threadId: "t-desk" })).toBe(true);
    expect(configSpy).toHaveBeenCalledTimes(1);
    expect(startSpy).toHaveBeenCalledWith(expect.objectContaining({ thread_id: "t-desk", external_audio: true }));
    expect(invokeSpy).toHaveBeenCalledWith("voice_live_capture_start", {
      options: { session_id: "desk-1", provider: "local_hybrid", engine: "os_native", locale: "vi-VN", turn_end_silence_ms: 680 },
    });

    // Speaking transitions sync voice_live_capture_set_speaking(true/false) cleanly without duplicate spam.
    invokeSpy.mockClear();
    handlersRef.current?.onEvent?.({ type: "assistant_text", text: "Hello ", is_final: false });
    handlersRef.current?.onEvent?.({ type: "assistant_text", text: "there.", is_final: false });
    expect(useLiveVoiceCallStore.getState().assistantCaption).toBe("Hello there.");
    expect(useLiveVoiceCallStore.getState().status).toBe("listening");
    expect(invokeSpy).not.toHaveBeenCalledWith("voice_live_capture_set_speaking", { speaking: true });
    handlersRef.current?.onEvent?.({ type: "speaking" });
    handlersRef.current?.onEvent?.({ type: "assistant_text", text: "Hello there.", is_final: true });
    expect(useLiveVoiceCallStore.getState().status).toBe("speaking");
    expect(invokeSpy.mock.calls.filter(([c]) => c === "voice_live_capture_set_speaking")).toEqual([
      ["voice_live_capture_set_speaking", { speaking: true }],
    ]);
    handlersRef.current?.onEvent?.({ type: "listening" });
    expect(invokeSpy).toHaveBeenLastCalledWith("voice_live_capture_set_speaking", { speaking: false });

    // Interrupt while speaking resets speaking=false immediately.
    handlersRef.current?.onEvent?.({ type: "assistant_text", text: "Second reply", is_final: false });
    handlersRef.current?.onEvent?.({ type: "speaking" });
    expect(await useLiveVoiceCallStore.getState().interrupt()).toBe(true);
    expect(interruptSpy).toHaveBeenCalledTimes(1);
    expect(invokeSpy).toHaveBeenLastCalledWith("voice_live_capture_set_speaking", { speaking: false });

    // Mute while speaking clears speaking=false and syncs mute; failure reverts only if sequence is still current.
    handlersRef.current?.onEvent?.({ type: "assistant_text", text: "Third reply", is_final: false });
    handlersRef.current?.onEvent?.({ type: "speaking" });
    expect(await useLiveVoiceCallStore.getState().toggleMute()).toBe(true);
    expect(muteSpy).toHaveBeenCalledWith({ muted: true });
    expect(invokeSpy).toHaveBeenCalledWith("voice_live_capture_set_speaking", { speaking: false });
    expect(invokeSpy).toHaveBeenCalledWith("voice_live_capture_set_muted", { muted: true });
    invokeSpy.mockClear();
    muteSpy.mockRejectedValueOnce(new ApiFailure("invalid_input", "Mute refused", 400));
    expect(await useLiveVoiceCallStore.getState().toggleMute()).toBe(false);
    expect(invokeSpy).toHaveBeenCalledWith("voice_live_capture_set_muted", { muted: true });
    expect(invokeSpy).toHaveBeenLastCalledWith("voice_live_capture_set_speaking", { speaking: false });

    // Unmuting during playback restores echo suppression until playback actually ends.
    invokeSpy.mockClear();
    expect(await useLiveVoiceCallStore.getState().toggleMute()).toBe(true);
    expect(useLiveVoiceCallStore.getState()).toMatchObject({ micMuted: false, status: "speaking" });
    expect(invokeSpy).toHaveBeenCalledWith("voice_live_capture_set_speaking", { speaking: true });
    expect(invokeSpy).not.toHaveBeenCalledWith("voice_live_capture_set_speaking", { speaking: false });
    handlersRef.current?.onEvent?.({ type: "listening" });
    expect(useLiveVoiceCallStore.getState().status).toBe("listening");
    expect(invokeSpy).toHaveBeenLastCalledWith("voice_live_capture_set_speaking", { speaking: false });
    expect(await useLiveVoiceCallStore.getState().toggleMute()).toBe(true);

    // Stale mute failure after stopCall must NOT send a stale mute revert.
    let rejectStale!: (err: unknown) => void;
    muteSpy.mockImplementationOnce(() => new Promise((_, rej) => { rejectStale = rej; }));
    const staleMute = useLiveVoiceCallStore.getState().toggleMute();
    invokeSpy.mockClear();
    await useLiveVoiceCallStore.getState().stopCall();
    expect(stopSpy).toHaveBeenCalledTimes(1);
    expect(invokeSpy).toHaveBeenCalledWith("voice_live_capture_stop", undefined);
    invokeSpy.mockClear();
    rejectStale(new ApiFailure("invalid_input", "stale", 400));
    expect(await staleMute).toBe(false);
    expect(invokeSpy).not.toHaveBeenCalledWith("voice_live_capture_set_muted", expect.anything());

    // SSE closed & status active:false tear down desktop capture cleanly.
    expect(await useLiveVoiceCallStore.getState().startCall({ threadId: "t-desk" })).toBe(true);
    invokeSpy.mockClear();
    handlersRef.current?.onEvent?.({ type: "closed" });
    expect(useLiveVoiceCallStore.getState().active).toBe(false);
    expect(invokeSpy).toHaveBeenCalledWith("voice_live_capture_stop", undefined);

    expect(await useLiveVoiceCallStore.getState().startCall({ threadId: "t-desk" })).toBe(true);
    invokeSpy.mockClear();
    handlersRef.current?.onEvent?.({ type: "status", status: liveStatus({ active: false, session_id: null, thread_id: null }) });
    expect(useLiveVoiceCallStore.getState().active).toBe(false);
    expect(invokeSpy).toHaveBeenCalledWith("voice_live_capture_stop", undefined);
  });

  it("rolls back daemon session on desktop mic failure and cleans up capture when daemon start returns inactive/error", async () => {
    const invokeSpy = vi.fn<InvokeFn>().mockImplementation((cmd) =>
      cmd === "voice_live_capture_start" ? Promise.reject("Live microphone unavailable: macOS Microphone permission denied") : Promise.resolve({ stopped: true }),
    );
    setBridge(invokeSpy);
    useVoiceStore.setState({ voiceEngine: "builtin_sherpa", voiceLocale: "en-US", turnEndSilenceMs: 550 });
    const startSpy = vi.spyOn(api, "voiceLiveStart").mockResolvedValue(liveStatus({ session_id: "desk-denied", provider: "openai_realtime", thread_id: "t-denied" }));
    const stopSpy = vi.spyOn(api, "voiceLiveStop").mockResolvedValue({ stopped: true, session_id: "desk-denied" });

    expect(await useLiveVoiceCallStore.getState().startCall({ threadId: "t-denied" })).toBe(false);
    expect(stopSpy).toHaveBeenCalledTimes(1);
    expect(invokeSpy).toHaveBeenCalledWith("voice_live_capture_stop", undefined);
    expect(useLiveVoiceCallStore.getState()).toMatchObject({
      active: true, status: "error", sessionId: null, error: "Live microphone unavailable: macOS Microphone permission denied",
    });

    invokeSpy.mockClear();
    startSpy.mockResolvedValueOnce(liveStatus({ active: false, session_id: null, error: "Provider key missing" }));
    expect(await useLiveVoiceCallStore.getState().startCall({ threadId: "t-denied" })).toBe(false);
    expect(invokeSpy).toHaveBeenCalledWith("voice_live_capture_stop", undefined);
  });
});
