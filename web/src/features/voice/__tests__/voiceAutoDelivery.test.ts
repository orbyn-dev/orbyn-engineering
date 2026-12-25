import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../../api/client";
import { useUi } from "../../../product/state/ui";
import { useVoiceStore } from "../state/voiceStore";

describe("useVoiceStore desktop native auto-delivery, continuous mode, and barge-in", () => {
  beforeEach(() => {
    useVoiceStore.getState().reset();
    vi.restoreAllMocks();
  });

  afterEach(() => {
    useVoiceStore.getState().reset();
    useUi.setState({ drafts: {}, lastThreadId: null });
    delete (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
    vi.restoreAllMocks();
  });

  it("auto-delivers desktop native Final transcripts on VAD speech-end and deduplicates manual Stop per (sessionId, utteranceSeq)", async () => {
    let transcriptCallback: ((event: unknown) => void) | undefined;
    const invoke = vi.fn(async (command: string, args?: Record<string, unknown>) => {
      if (command === "voice_start") {
        return { session_id: "vs-bg-1", listening: true, engine: "os_native" };
      }
      if (command === "voice_stop") {
        return {
          stopped: false,
          session_id: "vs-bg-1",
          last_transcript: "Run the unit tests",
          routed_prompt: "[Active window: app=Terminal (com.apple.Terminal)]\n\nRun the unit tests",
          utterance_seq: 1,
        };
      }
      if (command === "plugin:event|listen" && args?.event === "orbyn://voice-transcript") {
        return 11;
      }
      return null;
    });
    (window as unknown as { __TAURI_INTERNALS__: unknown }).__TAURI_INTERNALS__ = {
      invoke,
      transformCallback: (cb: (event: unknown) => void) => {
        transcriptCallback = cb;
        return 11;
      },
      unregisterCallback: vi.fn(),
    };
    vi.spyOn(api, "subscribeVoiceStream").mockImplementation(() => () => undefined);
    const stopTtsSpy = vi.spyOn(api, "voiceStopTts").mockResolvedValue({ stopped: true });
    const startRunSpy = vi.spyOn(api, "startRun").mockResolvedValue({
      id: "r-bg-1",
      thread_id: "t-bg",
      state: "running",
      prompt: "[Active window: app=Terminal (com.apple.Terminal)]\n\nRun the unit tests",
      created_at: "2026-12-22T00:00:00Z",
    } as never);

    useVoiceStore.setState({
      voiceEnabled: true,
      modelReady: true,
      ttsReplies: true,
      voiceMode: "dictation",
      computerUseEnabled: false,
      includeActiveWindow: true,
    });

    const stopStream = useVoiceStore.getState().subscribeStream();
    expect(await useVoiceStore.getState().startListening("t-bg")).toBe(true);
    expect(stopTtsSpy).toHaveBeenCalledTimes(1);
    expect(invoke).toHaveBeenCalledWith("voice_start", {
      options: { thread_id: "t-bg", include_active_window: true },
    });

    // Simulate VAD speech-end native Final arriving while window is unfocused.
    transcriptCallback?.({
      payload: {
        session_id: "vs-bg-1",
        text: "Run the unit tests",
        routed_prompt: "[Active window: app=Terminal (com.apple.Terminal)]\n\nRun the unit tests",
        utterance_seq: 1,
        is_final: true,
        vad_active: false,
      },
    });

    await vi.waitFor(() => expect(startRunSpy).toHaveBeenCalledTimes(1));
    expect(startRunSpy).toHaveBeenCalledWith(
      "t-bg",
      "[Active window: app=Terminal (com.apple.Terminal)]\n\nRun the unit tests",
      [],
    );
    await vi.waitFor(() => expect(useVoiceStore.getState().phase).toBe("idle"));

    // Subsequent manual Stop for the same (sessionId, utteranceSeq) must NOT double-send.
    await useVoiceStore.getState().stopListening({ send: true });
    expect(startRunSpy).toHaveBeenCalledTimes(1);

    stopStream();
  });

  it("keeps listening across multiple utterances in continuous mode and stops TTS on barge-in VAD", async () => {
    let transcriptCallback: ((event: unknown) => void) | undefined;
    const invoke = vi.fn(async (command: string) => {
      if (command === "voice_start") {
        return { session_id: "vs-cont-1", listening: true, engine: "os_native" };
      }
      if (command === "voice_cancel") {
        return { stopped: true, session_id: "vs-cont-1" };
      }
      return 12;
    });
    (window as unknown as { __TAURI_INTERNALS__: unknown }).__TAURI_INTERNALS__ = {
      invoke,
      transformCallback: (cb: (event: unknown) => void) => {
        transcriptCallback = cb;
        return 12;
      },
      unregisterCallback: vi.fn(),
    };
    vi.spyOn(api, "subscribeVoiceStream").mockImplementation(() => () => undefined);
    const stopTtsSpy = vi.spyOn(api, "voiceStopTts").mockResolvedValue({ stopped: true });
    const startRunSpy = vi.spyOn(api, "startRun").mockResolvedValue({
      id: "r-cont",
      thread_id: "t-cont",
      state: "running",
      prompt: "ok",
      created_at: "2026-12-22T00:00:00Z",
    } as never);

    useVoiceStore.setState({
      voiceEnabled: true,
      modelReady: true,
      ttsReplies: true,
      voiceMode: "continuous",
    });

    const stopStream = useVoiceStore.getState().subscribeStream();
    expect(await useVoiceStore.getState().startListening("t-cont")).toBe(true);
    expect(invoke).toHaveBeenCalledWith("voice_start", {
      options: { thread_id: "t-cont", continuous: true },
    });
    expect(stopTtsSpy).toHaveBeenCalledTimes(1);

    // Utterance 1 arrives -> auto-delivered while staying in "listening".
    transcriptCallback?.({
      payload: {
        session_id: "vs-cont-1",
        text: "First command",
        utterance_seq: 1,
        is_final: true,
        vad_active: false,
      },
    });
    await vi.waitFor(() => expect(startRunSpy).toHaveBeenCalledTimes(1));
    expect(startRunSpy).toHaveBeenNthCalledWith(1, "t-cont", "First command", []);
    expect(useVoiceStore.getState().phase).toBe("listening");

    // Barge-in speech onset triggers voiceStopTts once per onset.
    transcriptCallback?.({
      payload: { session_id: "vs-cont-1", text: "", is_final: false, vad_active: true },
    });
    transcriptCallback?.({
      payload: { session_id: "vs-cont-1", text: "Second", is_final: false, vad_active: true },
    });
    expect(stopTtsSpy).toHaveBeenCalledTimes(2);

    // Utterance 2 arrives -> delivered as a distinct utteranceSeq.
    transcriptCallback?.({
      payload: {
        session_id: "vs-cont-1",
        text: "Second command",
        utterance_seq: 2,
        is_final: true,
        vad_active: false,
      },
    });
    await vi.waitFor(() => expect(startRunSpy).toHaveBeenCalledTimes(2));
    expect(startRunSpy).toHaveBeenNthCalledWith(2, "t-cont", "Second command", []);
    expect(useVoiceStore.getState().phase).toBe("listening");

    await useVoiceStore.getState().stopListening({ send: false, cancel: true });
    expect(useVoiceStore.getState().phase).toBe("idle");
    stopStream();
  });

  it("does not double-send when manual Stop arrives during silence after continuous utterance #1", async () => {
    let transcriptCallback: ((event: unknown) => void) | undefined;
    const invoke = vi.fn(async (command: string) => {
      if (command === "voice_start") {
        return { session_id: "vs-cont-silence", listening: true, engine: "os_native" };
      }
      if (command === "voice_stop") {
        // Explicit empty silence flush on manual Stop while continuous session had prior utterance #1.
        return {
          stopped: true,
          session_id: "vs-cont-silence",
          last_transcript: "",
          utterance_seq: 1,
        };
      }
      return 13;
    });
    (window as unknown as { __TAURI_INTERNALS__: unknown }).__TAURI_INTERNALS__ = {
      invoke,
      transformCallback: (cb: (event: unknown) => void) => {
        transcriptCallback = cb;
        return 13;
      },
      unregisterCallback: vi.fn(),
    };
    vi.spyOn(api, "subscribeVoiceStream").mockImplementation(() => () => undefined);
    vi.spyOn(api, "voiceStopTts").mockResolvedValue({ stopped: true });
    const startRunSpy = vi.spyOn(api, "startRun").mockResolvedValue({
      id: "r-cont-silence",
      thread_id: "t-silence",
      state: "running",
      prompt: "First utterance",
      created_at: "2026-12-22T00:00:00Z",
    } as never);

    useVoiceStore.setState({
      voiceEnabled: true,
      modelReady: true,
      voiceMode: "continuous",
    });

    const stopStream = useVoiceStore.getState().subscribeStream();
    expect(await useVoiceStore.getState().startListening("t-silence")).toBe(true);

    transcriptCallback?.({
      payload: {
        session_id: "vs-cont-silence",
        text: "First utterance",
        utterance_seq: 1,
        is_final: true,
        vad_active: false,
      },
    });
    await vi.waitFor(() => expect(startRunSpy).toHaveBeenCalledTimes(1));

    // Even if finalText still holds the previous utterance or stop returns explicit empty "",
    // manual Stop during silence must NOT re-deliver utterance #1.
    useVoiceStore.setState({ finalText: "First utterance" });
    await useVoiceStore.getState().stopListening({ send: true });
    expect(startRunSpy).toHaveBeenCalledTimes(1);
    expect(useVoiceStore.getState().phase).toBe("idle");

    stopStream();
  });
});
