import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../../api/client";
import * as hub from "../../../api/streamHub";
import { DRAFT_KEY } from "../../../product/state/draftStore";
import { useUi } from "../../../product/state/ui";
import { readVoiceStatus, resolveTargetThreadId, startVoiceSession } from "../api/voiceBridge";
import { botStateForVoicePhase, useVoiceStore } from "../state/voiceStore";

describe("useVoiceStore", () => {
  beforeEach(() => {
    useVoiceStore.getState().reset();
    vi.restoreAllMocks();
  });

  afterEach(() => {
    useVoiceStore.getState().reset();
    useUi.setState({ drafts: {}, lastThreadId: null });
    window.location.hash = "";
    vi.stubGlobal("__ORBYN_PREVIEWS__", true);
    vi.useRealTimers();
    delete (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
    vi.restoreAllMocks();
  });

  it("starts and stops voice cleanly even when computerUseEnabled is false", async () => {
    const startSpy = vi.spyOn(api, "voiceStart").mockResolvedValue({
      session_id: "vs-1",
      listening: true,
      engine: "builtin_sherpa",
      ready: true,
      error: null,
    });
    const stopSpy = vi.spyOn(api, "voiceStop").mockResolvedValue({
      stopped: true,
      session_id: "vs-1",
      last_transcript: null,
    });
    vi.spyOn(api, "subscribeVoiceStream").mockImplementation(() => () => undefined);

    useVoiceStore.setState({
      voiceEnabled: true,
      computerUseEnabled: false,
      activeWindow: {
        active_app_id: "com.figma.Desktop",
        active_window_id: "win-9",
        app_name: "Figma",
      },
    });

    const started = await useVoiceStore.getState().startListening("t-voice");
    expect(started).toBe(true);
    expect(startSpy).toHaveBeenCalledWith({ thread_id: "t-voice" });
    expect(useVoiceStore.getState().phase).toBe("listening");
    expect(useVoiceStore.getState().pillOpen).toBe(true);
    expect(useVoiceStore.getState().activeSessionId).toBe("vs-1");

    const stopped = await useVoiceStore.getState().stopListening({ send: false });
    expect(stopped).toBe(true);
    expect(stopSpy).toHaveBeenCalledTimes(1);
    expect(useVoiceStore.getState().phase).toBe("idle");
    expect(useVoiceStore.getState().activeSessionId).toBeNull();
  });

  it("allows includeActiveWindow independently of computerUseEnabled", async () => {
    const startSpy = vi.spyOn(api, "voiceStart").mockResolvedValue({
      session_id: "vs-2",
      listening: true,
      engine: "builtin_sherpa",
      ready: true,
      error: null,
    });
    vi.spyOn(api, "subscribeVoiceStream").mockImplementation(() => () => undefined);

    useVoiceStore.setState({
      voiceEnabled: true,
      computerUseEnabled: false,
      includeActiveWindow: false,
      activeWindow: {
        active_app_id: "com.apple.Terminal",
        active_window_id: "win-1",
        app_name: "Terminal",
      },
    });

    useVoiceStore.getState().toggleIncludeActiveWindow();
    expect(useVoiceStore.getState().includeActiveWindow).toBe(true);

    await useVoiceStore.getState().startListening("t-win");
    expect(startSpy).toHaveBeenCalledWith({
      thread_id: "t-win",
      active_app_id: "com.apple.Terminal",
      active_window_id: "win-1",
      app_name: "Terminal",
    });

    useVoiceStore.getState().toggleIncludeActiveWindow();
    expect(useVoiceStore.getState().includeActiveWindow).toBe(false);
  });

  it("updates partialText on non-final events and finalText on is_final without double-sending", () => {
    const startRunSpy = vi.spyOn(api, "startRun");
    useVoiceStore.setState({ phase: "listening", activeSessionId: "vs-3", activeThreadId: "t-1" });

    useVoiceStore.getState().handleTranscriptEvent({
      session_id: "vs-3",
      text: "Check the PR",
      is_final: false,
      vad_active: true,
    });
    expect(useVoiceStore.getState().partialText).toBe("Check the PR");
    expect(useVoiceStore.getState().vadActive).toBe(true);
    expect(useVoiceStore.getState().finalText).toBe("");

    useVoiceStore.getState().handleTranscriptEvent({
      session_id: "vs-3",
      text: "Check the PR status",
      is_final: true,
      vad_active: false,
    });
    expect(useVoiceStore.getState().partialText).toBe("");
    expect(useVoiceStore.getState().vadActive).toBe(false);
    expect(useVoiceStore.getState().finalText).toBe("Check the PR status");
    expect(useVoiceStore.getState().phase).toBe("idle");
    expect(startRunSpy).not.toHaveBeenCalled();
  });

  it("calls api.voiceStop, enters thinking while delivering, then returns to idle", async () => {
    const stopSpy = vi.spyOn(api, "voiceStop").mockResolvedValue({
      stopped: true,
      session_id: "vs-4",
      last_transcript: null,
    });
    let resolveRun!: (value: never) => void;
    const startRunSpy = vi.spyOn(api, "startRun").mockImplementation(
      () =>
        new Promise((resolve) => {
          resolveRun = resolve;
        }),
    );

    useVoiceStore.setState({
      voiceEnabled: true,
      phase: "listening",
      activeSessionId: "vs-4",
      activeThreadId: "t-42",
      finalText: "Ship phase five",
    });

    const stopPromise = useVoiceStore.getState().stopListening({ send: true });
    await vi.waitFor(() => expect(startRunSpy).toHaveBeenCalledTimes(1));
    expect(useVoiceStore.getState().phase).toBe("thinking");
    for (const session_id of ["other", ""]) {
      useVoiceStore.getState().handleTranscriptEvent({ session_id, source: "native", text: "Late speech", is_final: true, vad_active: false });
    }
    expect(startRunSpy).toHaveBeenCalledTimes(1);

    resolveRun({
      id: "r-1",
      thread_id: "t-42",
      state: "running",
      prompt: "Ship phase five",
      created_at: "2026-12-16T00:00:00Z",
    } as never);
    const ok = await stopPromise;
    expect(ok).toBe(true);
    expect(stopSpy).toHaveBeenCalledTimes(1);
    expect(startRunSpy).toHaveBeenCalledWith("t-42", "Ship phase five", []);
    expect(useVoiceStore.getState().phase).toBe("idle");
    expect(useVoiceStore.getState().finalText).toBe("");
  });

  it("routes final transcript to DRAFT_KEY and callback when no thread is active or on home/welcome routes", async () => {
    vi.spyOn(api, "voiceStop").mockResolvedValue({
      stopped: true,
      session_id: "vs-5",
      last_transcript: "Draft a release checklist",
    });
    const startRunSpy = vi.spyOn(api, "startRun");
    const onFinal = vi.fn();

    useUi.setState({ drafts: {}, lastThreadId: "t-stale" });
    window.location.hash = "#/";
    expect(resolveTargetThreadId()).toBeNull();

    window.location.hash = "#/welcome";
    expect(resolveTargetThreadId()).toBeNull();

    window.location.hash = "#/";
    useVoiceStore.setState({
      voiceEnabled: true,
      phase: "listening",
      activeSessionId: "vs-5",
      activeThreadId: null,
      onTranscriptFinal: onFinal,
    });

    await useVoiceStore.getState().stopListening({ send: true });
    expect(startRunSpy).not.toHaveBeenCalled();
    expect(onFinal).toHaveBeenCalledWith("Draft a release checklist", null);
    expect(useUi.getState().drafts[DRAFT_KEY]).toBe("Draft a release checklist");
  });

  it("handles bootstrap offline errors gracefully and supports pause/togglePill/Tauri transcripts", async () => {
    vi.spyOn(api, "pluginsOverview").mockRejectedValue(new Error("offline"));
    vi.spyOn(api, "voiceStatus").mockRejectedValue(new Error("offline"));
    vi.spyOn(api, "voiceConfig").mockRejectedValue(new Error("offline"));
    vi.spyOn(api, "computerConfig").mockRejectedValue(new Error("offline"));
    vi.spyOn(api, "subscribeVoiceStream").mockImplementation(() => () => undefined);
    vi.spyOn(api, "voiceStart").mockResolvedValue({
      session_id: "vs-6",
      listening: true,
      engine: "builtin_sherpa",
      ready: true,
      error: null,
    });
    const stopSpy = vi.spyOn(api, "voiceStop").mockResolvedValue({
      stopped: true,
      session_id: "vs-6",
      last_transcript: null,
    });

    await useVoiceStore.getState().bootstrap();
    expect(useVoiceStore.getState().voiceEnabled).toBe(false);
    expect(useVoiceStore.getState().modelReady).toBe(false);
    expect(useVoiceStore.getState().computerUseEnabled).toBe(false);
    useVoiceStore.setState({ voiceEnabled: true, modelReady: true });

    let capturedCallback: ((event: unknown) => void) | undefined;
    const invoke = vi.fn(async (command: string) => {
      if (command === "voice_start") {
        return { session_id: "vs-6", listening: true, engine: "os_native" };
      }
      if (command === "voice_stop" || command === "voice_cancel") {
        return { stopped: true, session_id: "vs-6" };
      }
      return 7;
    });
    (window as unknown as { __TAURI_INTERNALS__: unknown }).__TAURI_INTERNALS__ = {
      transformCallback: (cb: (event: unknown) => void) => {
        capturedCallback = cb;
        return 7;
      },
      unregisterCallback: vi.fn(),
      invoke,
    };

    const stopStream = useVoiceStore.getState().subscribeStream();
    await useVoiceStore.getState().togglePill("t-tauri");
    expect(useVoiceStore.getState().pillOpen).toBe(true);
    expect(useVoiceStore.getState().phase).toBe("listening");

    if (capturedCallback) {
      capturedCallback({
        payload: {
          session_id: "vs-6",
          text: "Native transcript",
          is_final: false,
          vad_active: true,
        },
      });
    }
    expect(useVoiceStore.getState().partialText).toBe("Native transcript");
    expect(useVoiceStore.getState().vadActive).toBe(true);

    await useVoiceStore.getState().togglePill();
    expect(invoke).toHaveBeenCalledWith("voice_cancel", undefined);
    expect(stopSpy).not.toHaveBeenCalled();
    expect(useVoiceStore.getState().paused).toBe(true);
    expect(useVoiceStore.getState().phase).toBe("idle");

    stopStream();
  });

  it("maps voice phases to Chief of Staff BotFace states", () => {
    expect(botStateForVoicePhase("idle", false)).toBe("idle");
    expect(botStateForVoicePhase("listening", false)).toBe("waiting");
    expect(botStateForVoicePhase("listening", true)).toBe("working");
    expect(botStateForVoicePhase("thinking", false)).toBe("thinking");
    expect(botStateForVoicePhase("speaking", false)).toBe("working");
    expect(botStateForVoicePhase("operating", false)).toBe("working");
  });

  it("skips duplicate startRun when server already routed turn via routed_turn_id", async () => {
    const stopSpy = vi.spyOn(api, "voiceStop").mockResolvedValue({
      stopped: true,
      session_id: "vs-routed",
      last_transcript: "Ship it",
    });
    const startRunSpy = vi.spyOn(api, "startRun");

    useVoiceStore.setState({
      voiceEnabled: true,
      phase: "listening",
      activeSessionId: "vs-routed",
      activeThreadId: "t-routed",
    });

    useVoiceStore.getState().handleTranscriptEvent({
      session_id: "vs-routed",
      text: "Ship it",
      is_final: true,
      vad_active: false,
      routed_thread_id: "t-routed",
      routed_turn_id: "turn-99",
    });

    expect(useVoiceStore.getState().routedByServerSessionId).toBe("vs-routed");
    expect(useVoiceStore.getState().activeSessionId).toBeNull();

    const ok = await useVoiceStore.getState().stopListening({ send: true });
    expect(ok).toBe(true);
    expect(stopSpy).not.toHaveBeenCalled();
    expect(startRunSpy).not.toHaveBeenCalled();
    expect(useVoiceStore.getState().phase).toBe("idle");
  });

  it("deduplicates concurrent stopListening double-clicks and guards start->stop ordering", async () => {
    let resolveStart!: (value: {
      session_id: string;
      listening: boolean;
      engine: "builtin_sherpa";
      ready: boolean;
      error: null;
    }) => void;
    vi.spyOn(api, "subscribeVoiceStream").mockImplementation(() => () => undefined);
    vi.spyOn(api, "voiceStart").mockImplementation(
      () =>
        new Promise((resolve) => {
          resolveStart = resolve;
        }),
    );
    const stopSpy = vi.spyOn(api, "voiceStop").mockResolvedValue({
      stopped: true,
      session_id: "vs-race",
      last_transcript: "Race transcript",
    });
    const startRunSpy = vi.spyOn(api, "startRun").mockResolvedValue({
      id: "r-race",
      thread_id: "t-race",
      state: "running",
      prompt: "Race transcript",
      created_at: "2026-12-16T00:00:00Z",
    } as never);

    useVoiceStore.setState({ voiceEnabled: true });
    const startPromise = useVoiceStore.getState().startListening("t-race");
    const stop1 = useVoiceStore.getState().stopListening({ send: true });
    const stop2 = useVoiceStore.getState().stopListening({ send: true });

    // voiceStop must not be called until startVoiceSession resolves.
    expect(stopSpy).not.toHaveBeenCalled();

    resolveStart({
      session_id: "vs-race",
      listening: true,
      engine: "builtin_sherpa",
      ready: true,
      error: null,
    });

    const [started, ok1, ok2] = await Promise.all([startPromise, stop1, stop2]);
    expect(started).toBe(false);
    expect(ok1).toBe(true);
    expect(ok2).toBe(true);
    expect(stopSpy).toHaveBeenCalledTimes(1);
    expect(startRunSpy).toHaveBeenCalledTimes(1);
    expect(useVoiceStore.getState().phase).toBe("idle");
  });

  it("prefers Tauri native bridge on desktop, separates voice_stop vs voice_cancel, and falls back to HTTP on native failure", async () => {
    const invoke = vi.fn(async (command: string) => {
      if (command === "voice_start") {
        return { session_id: "vs-native-1", listening: true, engine: "os_native" };
      }
      if (command === "voice_stop" || command === "voice_cancel") {
        return { stopped: true, session_id: "vs-native-1" };
      }
      if (command === "voice_status") {
        return { ready: true, listening: false, model_installed: true, engine: "os_native" };
      }
      return null;
    });
    (window as unknown as { __TAURI_INTERNALS__: unknown }).__TAURI_INTERNALS__ = { invoke };

    vi.spyOn(api, "subscribeVoiceStream").mockImplementation(() => () => undefined);
    const httpStart = vi.spyOn(api, "voiceStart").mockResolvedValue({
      session_id: "vs-http-1",
      listening: true,
      engine: "builtin_sherpa",
      ready: true,
      error: null,
    });
    const httpStop = vi.spyOn(api, "voiceStop").mockResolvedValue({
      stopped: true,
      session_id: "vs-http-1",
      last_transcript: null,
    });
    const httpStatus = vi.spyOn(api, "voiceStatus").mockResolvedValue({
      ready: true,
      listening: false,
      model_installed: true,
      engine: "builtin_sherpa",
    });

    useVoiceStore.setState({ voiceEnabled: true, modelReady: true });

    const status = await readVoiceStatus();
    expect(status.engine).toBe("os_native");
    expect(invoke).toHaveBeenCalledWith("voice_status", undefined);
    expect(httpStatus).not.toHaveBeenCalled();

    // Native primary start + graceful stop ({ send: true } -> voice_stop).
    expect(await useVoiceStore.getState().startListening("t-own")).toBe(true);
    expect(invoke).toHaveBeenCalledWith("voice_start", { options: { thread_id: "t-own" } });
    expect(httpStart).not.toHaveBeenCalled();
    await useVoiceStore.getState().stopListening({ send: true });
    expect(invoke).toHaveBeenCalledWith("voice_stop", undefined);
    expect(httpStop).not.toHaveBeenCalled();

    // Native abort cancel ({ send: false } -> voice_cancel).
    expect(await useVoiceStore.getState().startListening("t-own")).toBe(true);
    // A second native failure must not be mistaken for an unknown owner and sent to HTTP.
    invoke.mockRejectedValueOnce(new Error("Busy")).mockRejectedValueOnce(new Error("Still busy"));
    await useVoiceStore.getState().pause();
    await useVoiceStore.getState().pause();
    expect(httpStop).not.toHaveBeenCalled();
    expect(useVoiceStore.getState()).toMatchObject({ activeSessionId: "vs-native-1", error: "Still busy" });
    await useVoiceStore.getState().stopListening({ send: false });
    expect(invoke).toHaveBeenCalledWith("voice_cancel", undefined);

    // Native start error must surface cleanly and NOT fall back to HTTP orbynd capture.
    invoke.mockRejectedValueOnce(new Error("Speech Recognition permission denied."));
    expect(await useVoiceStore.getState().startListening("t-own")).toBe(false);
    expect(httpStart).not.toHaveBeenCalled();
    expect(useVoiceStore.getState().error).toBe("Speech Recognition permission denied.");
  });

  it("ignores mismatched activeSessionId events and surfaces transcript runtime errors", () => {
    useVoiceStore.setState({
      phase: "listening",
      activeSessionId: "vs-current",
      vadActive: true,
    });

    useVoiceStore.getState().handleTranscriptEvent({
      session_id: "vs-other",
      text: "Stale session",
      is_final: false,
      vad_active: false,
    });
    expect(useVoiceStore.getState().partialText).toBe("");
    expect(useVoiceStore.getState().vadActive).toBe(true);

    useVoiceStore.getState().handleTranscriptEvent({
      session_id: "vs-current",
      text: "",
      is_final: true,
      vad_active: false,
      route_error: "Thread not found",
    });
    expect(useVoiceStore.getState().error).toBe("Thread not found");
    expect(useVoiceStore.getState().phase).toBe("idle");
    expect(useVoiceStore.getState().vadActive).toBe(false);
  });

  it("shares voice with the window stream and keeps the subscription through reconnect", () => {
    const legacy = vi.spyOn(api, "subscribeVoiceStream");
    const detach = vi.fn();
    const follow = vi.spyOn(hub, "followTopic").mockReturnValue(detach);
    const stop = useVoiceStore.getState().subscribeStream();
    const [topic, sink] = follow.mock.calls[0]!;
    expect(topic).toBe("voice");
    const status = { kind: "status", event: { ready: true, listening: true, engine: "os_native" } };
    const frame = { kind: "transcript", event: { session_id: "external", text: "hello", is_final: false } };
    sink.frames([status, frame]);
    expect(useVoiceStore.getState()).toMatchObject({ phase: "listening", partialText: "hello" });
    sink.status("down");
    sink.status("live");
    sink.frames([status, { kind: "transcript", event: { ...frame.event, text: "finished", is_final: true } }]);
    expect(useVoiceStore.getState()).toMatchObject({ phase: "idle", finalText: "finished" });
    expect(follow).toHaveBeenCalledTimes(1);
    expect(legacy).not.toHaveBeenCalled();
    stop();
    expect(detach).toHaveBeenCalledTimes(1);
    sink.frames([frame]);
    expect(useVoiceStore.getState().partialText).toBe("");
  });

  it.each(["unsupported", "refused", "forbidden", "unauthorized", "rate_limited"])("uses legacy Voice only for an unsupported topic (%s)", (reason) => {
    const closeLegacy = vi.fn();
    const legacy = vi.spyOn(api, "subscribeVoiceStream").mockReturnValue(closeLegacy);
    const follow = vi.spyOn(hub, "followTopic").mockReturnValue(() => undefined);
    const stop = useVoiceStore.getState().subscribeStream();
    const sink = follow.mock.calls[0]![1];
    expect(sink.fallbackOnLimit).toBe(false);
    if (reason === "unsupported") sink.unsupportedTopic?.();
    else sink.closed(reason);
    expect(legacy).toHaveBeenCalledTimes(reason === "unsupported" ? 1 : 0);
    stop();
    expect(closeLegacy).toHaveBeenCalledTimes(reason === "unsupported" ? 1 : 0);
  });

  it("cleans up stream subscription on error/close, reconnects while mounted, and gates on canSendPersonKey", async () => {
    hub.withoutSharedStream();
    vi.useFakeTimers();
    const unsubs: Array<ReturnType<typeof vi.fn>> = [];
    const handlers: Array<{ onError?: (err: unknown) => void; onClose?: () => void }> = [];
    vi.spyOn(api, "subscribeVoiceStream").mockImplementation((cb) => {
      handlers.push(cb);
      const stop = vi.fn();
      unsubs.push(stop);
      return stop;
    });

    const stopMount = useVoiceStore.getState().subscribeStream();
    expect(handlers).toHaveLength(1);

    handlers[0]?.onError?.(new Error("dropped"));
    expect(unsubs[0]).toHaveBeenCalledTimes(1);

    await vi.advanceTimersByTimeAsync(1000);
    expect(handlers).toHaveLength(2);

    stopMount();
    expect(unsubs[1]).toHaveBeenCalledTimes(1);

    // No further reconnects after unmount.
    await vi.advanceTimersByTimeAsync(10000);
    expect(handlers).toHaveLength(2);

    // Person-key gating blocks starting voice without desktop shell / preview.
    vi.stubGlobal("__ORBYN_PREVIEWS__", false);
    const startSpy = vi.spyOn(api, "voiceStart");
    useVoiceStore.setState({ voiceEnabled: true });
    expect(await useVoiceStore.getState().startListening("t-gated")).toBe(false);
    expect(startSpy).not.toHaveBeenCalled();
    expect(useVoiceStore.getState().error).toBe("Open the desktop app to use Streaming Voice.");
  });

  it("forwards manual_stop through startVoiceSession on both HTTP and native Tauri bridges", async () => {
    const httpStart = vi.spyOn(api, "voiceStart").mockResolvedValue({
      session_id: "vs-http-manual",
      listening: true,
      engine: "builtin_sherpa",
      ready: true,
      error: null,
    });
    await startVoiceSession({ thread_id: "t-manual", manual_stop: true });
    expect(httpStart).toHaveBeenCalledWith({ thread_id: "t-manual", manual_stop: true });

    const invoke = vi.fn(async () => ({
      session_id: "vs-native-manual",
      listening: true,
      engine: "os_native",
    }));
    (window as unknown as { __TAURI_INTERNALS__: unknown }).__TAURI_INTERNALS__ = { invoke };
    await startVoiceSession({ thread_id: "t-manual", manual_stop: true });
    expect(invoke).toHaveBeenCalledWith("voice_start", {
      options: { thread_id: "t-manual", manual_stop: true, startup_id: expect.any(Number) },
    });
  });

  it("preserves partialText across 160ms empty VAD heartbeats and clears activeSessionId on non-continuous final", () => {
    useVoiceStore.setState({ phase: "listening", activeSessionId: "vs-vad-1", voiceMode: "dictation" });
    useVoiceStore.getState().handleTranscriptEvent({
      session_id: "vs-vad-1", text: "Keep talking", is_final: false, vad_active: true,
    });
    // 160ms VAD heartbeat frames carry text: "" and must update vadActive without wiping partialText.
    useVoiceStore.getState().handleTranscriptEvent({
      session_id: "vs-vad-1", text: "", is_final: false, vad_active: false,
    });
    expect(useVoiceStore.getState()).toMatchObject({ partialText: "Keep talking", vadActive: false });

    useVoiceStore.getState().handleTranscriptEvent({
      session_id: "vs-vad-1", text: "Keep talking done", is_final: true, vad_active: false,
    });
    expect(useVoiceStore.getState()).toMatchObject({
      phase: "idle",
      finalText: "Keep talking done",
      partialText: "",
      activeSessionId: null,
    });
  });

  it("gates keepListening on per-session sessionContinuous rather than global voiceMode when manualStop is true", async () => {
    vi.spyOn(api, "subscribeVoiceStream").mockImplementation(() => () => undefined);
    vi.spyOn(api, "voiceStart").mockResolvedValue({
      session_id: "vs-ms-1", listening: true, engine: "os_native", ready: true, error: null,
    });
    useVoiceStore.setState({ voiceEnabled: true, modelReady: true, voiceMode: "continuous" });
    await useVoiceStore.getState().startListening("t-1", { autoDeliver: false, manualStop: true });
    expect(useVoiceStore.getState().sessionContinuous).toBe(false);

    useVoiceStore.getState().handleTranscriptEvent({
      session_id: "vs-ms-1", text: "Ended unexpectedly", is_final: true, vad_active: false,
    });
    expect(useVoiceStore.getState()).toMatchObject({ phase: "idle", activeSessionId: null, sessionContinuous: false });
  });
});
