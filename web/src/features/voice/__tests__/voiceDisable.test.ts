import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../../api/client";
import * as hub from "../../../api/streamHub";
import { useVoiceStore } from "../state/voiceStore";

function pluginsOverviewPayload(voiceEnabled: boolean) {
  return {
    plugins: [],
    computer_use: { enabled: false, mode: "off" as const, pointer_pause: true, double_esc_abort: true },
    voice: {
      enabled: voiceEnabled,
      engine: "builtin_sherpa" as const,
      hotkey: "Option+Space",
      floating_pill: true,
      tts_replies: false,
      include_active_window_default: false,
      mode: "dictation" as const,
      live_provider: "local_hybrid" as const,
    },
  };
}

describe("useVoiceStore disable lifecycle", () => {
  beforeEach(() => {
    useVoiceStore.getState().reset();
    vi.restoreAllMocks();
  });

  afterEach(() => {
    useVoiceStore.getState().reset();
    vi.restoreAllMocks();
  });

  it("keeps the pill choice across refreshes but applies a changed window-sharing default", async () => {
    const overview = pluginsOverviewPayload(true);
    overview.voice.include_active_window_default = true;
    vi.spyOn(api, "pluginsOverview").mockResolvedValue(overview);
    vi.spyOn(api, "voiceStatus").mockResolvedValue({
      ready: true, engine: "builtin_sherpa", model_installed: true, listening: false,
    });
    const store = useVoiceStore.getState;
    await store().bootstrap();
    expect(store().includeActiveWindow).toBe(true);
    store().toggleIncludeActiveWindow();
    await store().bootstrap();
    expect(store().includeActiveWindow).toBe(false);

    store().toggleIncludeActiveWindow();
    overview.voice.include_active_window_default = false;
    await store().bootstrap();
    expect(store().includeActiveWindow).toBe(false);
    store().toggleIncludeActiveWindow();
    await store().bootstrap();
    expect(store().includeActiveWindow).toBe(true);

    overview.voice.enabled = false;
    await store().bootstrap();
    overview.voice.enabled = true;
    await store().bootstrap();
    expect(store().includeActiveWindow).toBe(false);
  });

  it("resets active voice UI state and closes active stream when bootstrap reports voiceEnabled: false, then re-opens on re-enable", async () => {
    hub.withoutSharedStream();
    const closeStream1 = vi.fn();
    const closeStream2 = vi.fn();
    const subscribeSpy = vi
      .spyOn(api, "subscribeVoiceStream")
      .mockReturnValueOnce(closeStream1)
      .mockReturnValueOnce(closeStream2);
    const overviewSpy = vi
      .spyOn(api, "pluginsOverview")
      .mockResolvedValueOnce(pluginsOverviewPayload(false))
      .mockResolvedValueOnce(pluginsOverviewPayload(true));
    vi.spyOn(api, "voiceStatus").mockResolvedValue({
      ready: true,
      engine: "builtin_sherpa",
      model_installed: true,
      listening: false,
    });

    const stopMount = useVoiceStore.getState().subscribeStream();
    expect(subscribeSpy).toHaveBeenCalledTimes(1);
    useVoiceStore.setState({
      voiceEnabled: true,
      modelReady: true,
      phase: "listening",
      paused: true,
      pillOpen: true,
      vadActive: true,
      partialText: "live capture",
      finalText: "previous text",
      activeSessionId: "vs-live-disable",
      routedByServerSessionId: "vs-live-disable",
    });

    await useVoiceStore.getState().bootstrap();

    expect(closeStream1).toHaveBeenCalledTimes(1);
    expect(useVoiceStore.getState()).toMatchObject({
      voiceEnabled: false,
      phase: "idle",
      paused: false,
      pillOpen: false,
      vadActive: false,
      partialText: "",
      finalText: "",
      activeSessionId: null,
      routedByServerSessionId: null,
    });

    await useVoiceStore.getState().bootstrap();
    expect(overviewSpy).toHaveBeenCalledTimes(2);
    expect(useVoiceStore.getState().voiceEnabled).toBe(true);
    expect(subscribeSpy).toHaveBeenCalledTimes(2);

    stopMount();
    expect(closeStream2).toHaveBeenCalledTimes(1);
  });

  it("does not enter thinking or deliver transcript when stopListening races with bootstrap(voiceEnabled: false)", async () => {
    let resolveStop!: (value: {
      stopped: boolean;
      session_id: string | null;
      last_transcript: string | null;
    }) => void;
    vi.spyOn(api, "voiceStop").mockImplementation(
      () =>
        new Promise((resolve) => {
          resolveStop = resolve;
        }),
    );
    const startRunSpy = vi.spyOn(api, "startRun");
    vi.spyOn(api, "pluginsOverview").mockResolvedValue(pluginsOverviewPayload(false));
    vi.spyOn(api, "voiceStatus").mockResolvedValue({
      ready: false,
      engine: "builtin_sherpa",
      model_installed: true,
      listening: false,
    });

    useVoiceStore.setState({
      voiceEnabled: true,
      modelReady: true,
      phase: "listening",
      pillOpen: true,
      vadActive: true,
      activeSessionId: "vs-race-disable",
      activeThreadId: "t-race-disable",
      finalText: "Do not send after disable",
    });

    const stopPromise = useVoiceStore.getState().stopListening({ send: true });
    await useVoiceStore.getState().bootstrap();

    resolveStop({
      stopped: true,
      session_id: "vs-race-disable",
      last_transcript: "Do not send after disable",
    });
    const ok = await stopPromise;

    expect(ok).toBe(false);
    expect(startRunSpy).not.toHaveBeenCalled();
    expect(useVoiceStore.getState()).toMatchObject({
      voiceEnabled: false,
      phase: "idle",
      paused: false,
      pillOpen: false,
      vadActive: false,
      finalText: "",
      activeSessionId: null,
    });
  });

  it("preserves active voice session when bootstrap config fetch fails transiently while status succeeds", async () => {
    vi.spyOn(api, "pluginsOverview").mockRejectedValue(new Error("transient 503"));
    vi.spyOn(api, "voiceConfig").mockRejectedValue(new Error("transient 503"));
    vi.spyOn(api, "computerConfig").mockRejectedValue(new Error("transient 503"));
    vi.spyOn(api, "voiceStatus").mockResolvedValue({
      ready: true,
      engine: "builtin_sherpa",
      model_installed: true,
      listening: true,
    });

    useVoiceStore.setState({
      voiceEnabled: true,
      modelReady: true,
      phase: "listening",
      pillOpen: true,
      vadActive: true,
      activeSessionId: "vs-keep-alive",
    });

    await useVoiceStore.getState().bootstrap();

    expect(useVoiceStore.getState()).toMatchObject({
      voiceEnabled: true,
      phase: "listening",
      pillOpen: true,
      vadActive: true,
      activeSessionId: "vs-keep-alive",
    });
  });

  it("keeps the pending start through a stale idle status, including continuous mode", async () => {
    vi.spyOn(api, "subscribeVoiceStream").mockImplementation(() => () => undefined);
    const response = { session_id: "vs-start", listening: true, engine: "builtin_sherpa" as const, ready: true, error: null };
    let acknowledge!: () => void;
    vi.spyOn(api, "voiceStart").mockImplementation(() => new Promise((resolve) => {
      acknowledge = () => resolve(response);
    }));
    useVoiceStore.setState({ voiceEnabled: true, modelReady: true, voiceMode: "continuous" });
    const starting = useVoiceStore.getState().startListening("t-start");
    useVoiceStore.getState().handleStatusEvent({ listening: false, ready: true, model_installed: true, engine: "builtin_sherpa" });
    expect(useVoiceStore.getState()).toMatchObject({ phase: "listening", sessionContinuous: true });
    acknowledge();
    expect(await starting).toBe(true);
    expect(useVoiceStore.getState()).toMatchObject({ phase: "listening", activeSessionId: "vs-start", sessionContinuous: true });
  });

  it("releases an idle pause so the next capture can be cancelled", async () => {
    vi.spyOn(api, "subscribeVoiceStream").mockImplementation(() => () => undefined);
    vi.spyOn(api, "voiceStart").mockResolvedValue({
      session_id: "vs-after-idle", listening: true, engine: "builtin_sherpa", ready: true, error: null,
    });
    const stop = vi.spyOn(api, "voiceStop").mockResolvedValue({
      stopped: true, session_id: "vs-after-idle", last_transcript: null,
    });
    useVoiceStore.setState({ voiceEnabled: true, modelReady: true });
    await useVoiceStore.getState().pause();
    expect(stop).not.toHaveBeenCalled();
    expect(await useVoiceStore.getState().startListening("t-after-idle")).toBe(true);
    expect(await useVoiceStore.getState().stopListening({ cancel: true })).toBe(true);
    expect(stop).toHaveBeenCalledTimes(1);
    expect(stop).toHaveBeenCalledWith({ cancel: true, session_id: "vs-after-idle" });
    expect(useVoiceStore.getState()).toMatchObject({ phase: "idle", activeSessionId: null });
  });

  it.each(["pause", "closePill", "dismissTray"] as const)(
    "%s cancels pending Stop and send without a second backend stop",
    async (action) => {
      const result = { stopped: true, session_id: "vs-send", last_transcript: "Do not send" };
      let release!: () => void;
      const stop = vi.spyOn(api, "voiceStop").mockImplementationOnce(() => new Promise((resolve) => {
        release = () => resolve(result);
      })).mockResolvedValue({ ...result, session_id: "vs-next", last_transcript: "Next turn" });
      const run = vi.spyOn(api, "startRun").mockResolvedValue({} as never);
      const final = vi.fn();
      useVoiceStore.setState({
        voiceEnabled: true, modelReady: true, phase: "listening", pillOpen: true,
        activeSessionId: "vs-send", activeThreadId: "t-send", onTranscriptFinal: final,
      });
      const sending = useVoiceStore.getState().stopListening({ send: true });
      const cancelling = useVoiceStore.getState()[action]();
      expect(stop).toHaveBeenCalledWith({ cancel: false });
      release();
      await Promise.all([sending, cancelling]);
      expect(run).not.toHaveBeenCalled();
      expect(final).not.toHaveBeenCalled();
      expect(stop).toHaveBeenCalledTimes(1);
      expect(useVoiceStore.getState()).toMatchObject({
        phase: "idle", paused: action === "pause", pillOpen: action !== "closePill", activeSessionId: null,
      });

      vi.spyOn(api, "subscribeVoiceStream").mockImplementation(() => () => undefined);
      vi.spyOn(api, "voiceStart").mockResolvedValue({
        session_id: "vs-next", listening: true, engine: "builtin_sherpa", ready: true, error: null,
      });
      expect(await useVoiceStore.getState().startListening("t-next")).toBe(true);
      await useVoiceStore.getState().stopListening({ send: true });
      expect(run).toHaveBeenCalledTimes(1);
    },
  );

  it("keeps Pause retryable until cancellation succeeds, including a concurrent close", async () => {
    let rejectStop!: (error: Error) => void;
    const stop = vi.spyOn(api, "voiceStop")
      .mockImplementationOnce(() => new Promise((_, reject) => { rejectStop = reject; }))
      .mockResolvedValue({ stopped: true, session_id: "vs-pause", last_transcript: null });
    const start = vi.spyOn(api, "voiceStart");
    useVoiceStore.setState({
      voiceEnabled: true, modelReady: true, phase: "listening", pillOpen: true,
      activeSessionId: "vs-pause", sessionContinuous: true,
    });
    const pause = useVoiceStore.getState().pause();
    const close = useVoiceStore.getState().closePill();
    useVoiceStore.getState().handleStatusEvent({ listening: false, ready: true, model_installed: true, engine: "builtin_sherpa" });
    useVoiceStore.getState().handleTranscriptEvent({
      session_id: "vs-pause", is_final: true, text: "Stale final", vad_active: false,
    });
    expect(useVoiceStore.getState().finalText).toBe("");
    const active = { phase: "listening", activeSessionId: "vs-pause", pillOpen: true, paused: false };
    expect(useVoiceStore.getState()).toMatchObject(active);
    expect(await useVoiceStore.getState().startListening("t-new")).toBe(false);
    expect(start).not.toHaveBeenCalled();
    rejectStop(new Error("Cancellation failed"));
    await Promise.all([pause, close]);
    expect(useVoiceStore.getState()).toMatchObject({ ...active, error: "Cancellation failed" });
    expect(stop).toHaveBeenCalledTimes(1);
    await useVoiceStore.getState().pause();
    expect(stop).toHaveBeenCalledTimes(2);
    expect(useVoiceStore.getState()).toMatchObject({ phase: "idle", paused: true, activeSessionId: null, error: null });
  });

  it("closePill and dismissTray do not clobber a new session started while stopListening is in flight", async () => {
    vi.spyOn(api, "subscribeVoiceStream").mockImplementation(() => () => undefined);
    let resolveStop!: (v: { stopped: boolean; session_id: string | null; last_transcript: string | null }) => void;
    vi.spyOn(api, "voiceStop").mockImplementation(
      () => new Promise((resolve) => { resolveStop = resolve; }),
    );
    vi.spyOn(api, "voiceStart").mockResolvedValue({
      session_id: "vs-new", listening: true, engine: "builtin_sherpa", ready: true, error: null,
    });
    useVoiceStore.setState({
      voiceEnabled: true,
      modelReady: true,
      pillOpen: true,
      phase: "listening",
      activeSessionId: "vs-old",
    });

    const closing = useVoiceStore.getState().closePill();
    const starting = useVoiceStore.getState().startListening("t-new");
    expect(useVoiceStore.getState()).toMatchObject({ phase: "listening", pillOpen: true });

    resolveStop({ stopped: true, session_id: "vs-old", last_transcript: null });
    await Promise.all([closing, starting]);
    expect(useVoiceStore.getState()).toMatchObject({ phase: "listening", activeSessionId: "vs-new", pillOpen: true });

    vi.spyOn(api, "voiceStop").mockImplementation(
      () => new Promise((resolve) => { resolveStop = resolve; }),
    );
    vi.spyOn(api, "voiceStart").mockResolvedValue({
      session_id: "vs-new-2", listening: true, engine: "builtin_sherpa", ready: true, error: null,
    });
    const dismissing = useVoiceStore.getState().dismissTray();
    const starting2 = useVoiceStore.getState().startListening("t-new-2");
    resolveStop({ stopped: true, session_id: "vs-new", last_transcript: null });
    await Promise.all([dismissing, starting2]);
    expect(useVoiceStore.getState()).toMatchObject({ phase: "listening", activeSessionId: "vs-new-2" });

    // Racing closePill/dismissTray when an inFlightStopPromise is already pending.
    vi.spyOn(api, "voiceStop").mockImplementation(
      () => new Promise((resolve) => { resolveStop = resolve; }),
    );
    vi.spyOn(api, "voiceStart").mockResolvedValue({
      session_id: "vs-new-3", listening: true, engine: "builtin_sherpa", ready: true, error: null,
    });
    const inFlightStop = useVoiceStore.getState().stopListening({ send: false, cancel: true });
    const joinedClose = useVoiceStore.getState().closePill();
    const starting3 = useVoiceStore.getState().startListening("t-new-3");
    resolveStop({ stopped: true, session_id: "vs-new-2", last_transcript: null });
    await Promise.all([inFlightStop, joinedClose, starting3]);
    expect(useVoiceStore.getState()).toMatchObject({ phase: "listening", activeSessionId: "vs-new-3", pillOpen: true });

    // Uncontested dismissTray and closePill reset state cleanly to idle / closed.
    vi.spyOn(api, "voiceStop").mockResolvedValue({ stopped: true, session_id: "vs-new-3", last_transcript: null });
    await useVoiceStore.getState().dismissTray();
    expect(useVoiceStore.getState()).toMatchObject({ phase: "idle", activeSessionId: null, pillOpen: true });
    await useVoiceStore.getState().closePill();
    expect(useVoiceStore.getState()).toMatchObject({ phase: "idle", activeSessionId: null, pillOpen: false });
  });
});
