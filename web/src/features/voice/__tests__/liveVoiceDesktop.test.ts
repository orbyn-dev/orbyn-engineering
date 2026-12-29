import { defaultVoiceConfig } from "../../../../mock/api/voicePlugin";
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
  beforeEach(() => {
    vi.spyOn(api, "voiceConfig").mockResolvedValue(defaultVoiceConfig());
    setBridge(); window.localStorage.clear(); useVoiceStore.getState().reset(); useLiveVoiceCallStore.getState().reset(); });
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
    expect(startSpy.mock.calls[0]?.[0]?.expected_routing_mode).toBe("fast_companion");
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

describe("Live voice redial ownership", () => {
  const call = useLiveVoiceCallStore.getState;
  beforeEach(() => {
    vi.spyOn(api, "voiceConfig").mockResolvedValue(defaultVoiceConfig());

    call().reset();
    useVoiceStore.getState().reset();
    useVoiceStore.setState({ voiceEngine: "os_native", turnEndSilenceMs: 550 });
    vi.spyOn(api, "subscribeVoiceLiveStream").mockImplementation(() => () => undefined);
    vi.spyOn(api, "voiceLiveStop").mockResolvedValue({ stopped: true, session_id: "A" });
  });
  afterEach(() => { call().reset(); setBridge(); vi.restoreAllMocks(); });

  it.each(["original", "other"])("waits for delayed service execution before replacing a call on the %s thread", async (threadId) => {
    let active: string | null = null;
    let execute!: () => void;
    vi.mocked(api.voiceLiveStop).mockImplementation(async () => {
      const previous = active;
      active = null;
      return { stopped: !!previous, session_id: previous };
    });
    const start = vi.spyOn(api, "voiceLiveStart")
      .mockImplementationOnce(() => new Promise((resolve) => {
        execute = () => { active = "A"; resolve(liveStatus({ session_id: active })); };
      }))
      .mockImplementationOnce(async () => {
        active = "B";
        return liveStatus({ session_id: active, thread_id: threadId });
      });
    const first = call().startCall({ threadId: "original" });
    await Promise.resolve();
    await call().stopCall();
    expect(call().active).toBe(false);
    const second = call().startCall({ threadId });
    expect(start).toHaveBeenCalledTimes(1);
    execute();
    expect(await first).toBe(false);
    expect(await second).toBe(true);
    expect(active).toBe("B");
    expect(call()).toMatchObject({ active: true, sessionId: "B", threadId, status: "listening" });
    vi.mocked(api.subscribeVoiceLiveStream).mock.calls[0]?.[0].onEvent?.({ type: "user_transcript", text: "Still here", is_final: true });
    expect(call().userCaption).toBe("Still here");
  });

  it.each(["success", "failure"])("settles a delayed desktop start (%s) before replacing capture", async (outcome) => {
    let capture: string | null = null;
    let finish!: () => void;
    let started!: () => void;
    const starting = new Promise<void>((resolve) => { started = resolve; });
    const invoke = vi.fn<InvokeFn>((cmd, args) => {
      if (cmd === "voice_live_capture_stop") capture = null;
      if (cmd !== "voice_live_capture_start") return true;
      const session = (args?.options as { session_id: string }).session_id;
      if (session === "B") { capture = session; return true; }
      return new Promise<void>((resolve, reject) => {
        finish = () => {
          if (outcome === "success") { capture = session; resolve(); }
          else reject(new Error("Old mic failed"));
        };
        started();
      });
    });
    setBridge(invoke);
    const start = vi.spyOn(api, "voiceLiveStart")
      .mockResolvedValueOnce(liveStatus({ session_id: "A" }))
      .mockResolvedValueOnce(liveStatus({ session_id: "B" }));
    const first = call().startCall();
    await starting;
    await call().stopCall();
    const second = call().startCall();
    await Promise.resolve();
    expect(start).toHaveBeenCalledTimes(1);
    finish();
    expect(await first).toBe(false);
    expect(await second).toBe(true);
    expect(capture).toBe("B");
    expect(call()).toMatchObject({ active: true, sessionId: "B", status: "listening" });
  });

  it.each(["current", "hung up"])("cleans up a %s start with a lost reply before redial can execute", async (owner) => {
    let active: string | null = null;
    let loseReply!: () => void;
    let release!: () => void;
    const start = vi.spyOn(api, "voiceLiveStart")
      .mockImplementationOnce(() => new Promise((_, reject) => {
        loseReply = () => { active = "A"; reject(new Error("Reply lost")); };
      }))
      .mockImplementationOnce(async () => {
        expect(active).toBeNull();
        active = "B";
        return liveStatus({ session_id: active });
      });
    const first = call().startCall();
    await Promise.resolve();
    if (owner === "hung up") await call().stopCall();
    vi.mocked(api.voiceLiveStop).mockImplementationOnce(() => new Promise((resolve) => {
      release = () => { active = null; resolve({ stopped: true, session_id: "A" }); };
    }));
    const queued = owner === "hung up" ? call().startCall() : null;
    loseReply();
    expect(await first).toBe(false);
    expect(active).toBe("A");
    expect(release).toBeDefined();
    if (!queued) expect(call()).toMatchObject({ status: "error", error: "Reply lost" });
    const second = queued ?? call().startCall();
    expect(start).toHaveBeenCalledTimes(1);
    release();
    expect(await second).toBe(true);
    expect(active).toBe("B");
    expect(call().sessionId).toBe("B");
  });

  it("releases a late start even when the next attempt fails", async () => {
    let reply!: (status: LiveTalkerStatus) => void;
    vi.spyOn(api, "voiceLiveStart")
      .mockImplementationOnce(() => new Promise((resolve) => { reply = resolve; }))
      .mockRejectedValueOnce(new Error("Replacement unavailable"));
    const first = call().startCall();
    await Promise.resolve();
    await call().stopCall();
    const second = call().startCall();
    reply(liveStatus({ session_id: "A" }));
    expect(await first).toBe(false);
    expect(await second).toBe(false);
    // Hangup, cleanup of the late A, and cleanup of B's uncertain start.
    expect(api.voiceLiveStop).toHaveBeenCalledTimes(3);
    expect(call()).toMatchObject({ status: "error", sessionId: null, error: "Replacement unavailable" });
  });

  it("bounds a stalled redial, then permits a fresh attempt when the old effect settles", async () => {
    vi.useFakeTimers();
    try {
      let reply!: (status: LiveTalkerStatus) => void;
      const start = vi.spyOn(api, "voiceLiveStart")
        .mockImplementationOnce(() => new Promise((resolve) => { reply = resolve; }))
        .mockResolvedValue(liveStatus({ session_id: "C" }));
      const first = call().startCall();
      await Promise.resolve();
      await call().stopCall();
      const second = call().startCall();
      await vi.advanceTimersByTimeAsync(30_000);
      expect(await second).toBe(false);
      expect(call().status).toBe("error");
      expect(start).toHaveBeenCalledTimes(1);
      reply(liveStatus({ session_id: "A" }));
      expect(await first).toBe(false);
      expect(await call().startCall()).toBe(true);
      expect(call().sessionId).toBe("C");
    } finally { vi.useRealTimers(); }
  });

  it("waits for an outstanding global stop before starting a replacement", async () => {
    let release!: () => void;
    vi.mocked(api.voiceLiveStop).mockImplementationOnce(() => new Promise((resolve) => {
      release = () => resolve({ stopped: true, session_id: "A" });
    }));
    vi.spyOn(api, "voiceLiveStart").mockResolvedValue(liveStatus({ session_id: "B" }));
    const stopping = call().stopCall();
    const second = call().startCall();
    expect(api.voiceLiveStart).not.toHaveBeenCalled();
    release();
    await stopping;
    expect(await second).toBe(true);
    expect(call().sessionId).toBe("B");
  });

  it.each(["closed", "inactive"])("ignores late cloud refresh and mute after %s", async (end) => {
    const cloud = liveStatus({ provider: "openai_realtime", session_id: "A" });
    vi.spyOn(api, "voiceLiveStart").mockResolvedValue(cloud);
    let reply!: (status: LiveTalkerStatus) => void;
    vi.spyOn(api, "voiceLiveStatus").mockImplementation(() => new Promise(resolve => { reply = resolve; }));
    vi.spyOn(api, "voiceLiveMute").mockResolvedValue({ ok: true, muted: true });
    expect(await call().startCall({ provider: cloud.provider })).toBe(true);
    const refresh = call().refreshLiveStatus();
    const mute = call().toggleMute();
    vi.mocked(api.subscribeVoiceLiveStream).mock.calls[0]?.[0]?.onEvent?.(end === "closed"
      ? { type: "closed" } : { type: "status", status: { ...cloud, active: false } });
    reply(cloud);
    expect(await Promise.all([refresh, mute])).toEqual([null, false]);
    expect(call()).toMatchObject({ active: false, sessionId: null, status: "idle", micMuted: false });
    expect(api.voiceLiveStop).not.toHaveBeenCalled();
  });

  it("releases local capture when refresh discovers a missed call close", async () => {
    const invoke = vi.fn<InvokeFn>(() => true);
    setBridge(invoke);
    vi.spyOn(api, "voiceLiveStart").mockResolvedValue(liveStatus({}));
    vi.spyOn(api, "voiceLiveStatus").mockResolvedValue(liveStatus({ active: false, session_id: null, thread_id: null }));
    expect(await call().startCall()).toBe(true);
    invoke.mockClear();
    await call().refreshLiveStatus();
    expect(call()).toMatchObject({ active: false, sessionId: null, threadId: null, status: "idle" });
    expect(invoke).toHaveBeenCalledWith("voice_live_capture_stop", undefined);
    expect(api.voiceLiveStop).not.toHaveBeenCalled();
  });

  it.each([true, false])("ignores delayed status (active %s) and old stream events after replacement", async (active) => {
    let reply!: (status: LiveTalkerStatus) => void;
    vi.spyOn(api, "voiceLiveStatus").mockImplementationOnce(() => new Promise((resolve) => { reply = resolve; }));
    vi.spyOn(api, "voiceLiveStart")
      .mockResolvedValueOnce(liveStatus({ session_id: "A" }))
      .mockResolvedValueOnce(liveStatus({ session_id: "B" }));
    await call().startCall();
    const refresh = call().refreshLiveStatus();
    const old = vi.mocked(api.subscribeVoiceLiveStream).mock.calls[0]?.[0];
    await call().stopCall();
    await call().startCall();
    old?.onEvent?.({ type: "closed" });
    reply(liveStatus({ active, session_id: active ? "A" : null }));
    await refresh;
    expect(call()).toMatchObject({ active: true, sessionId: "B", status: "listening" });
  });
});
