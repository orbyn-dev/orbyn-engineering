import type {
  VoiceConfig,
  VoiceStartResponse,
  VoiceStatus,
  VoiceStopResponse,
  VoiceTranscriptEvent,
} from "../../src/api/types.ts";
import { err, type MockResponse } from "./types.ts";

export type VoiceStreamFrame =
  | { event: "status"; data: VoiceStatus }
  | { event: "transcript"; data: VoiceTranscriptEvent };

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

export function createVoicePluginMock(getVoiceConfig: () => VoiceConfig) {
  let voiceListening = false;
  let voiceSessionId: string | null = null;
  let voiceSessionSeq = 0;
  let lastTranscript: string | null = null;
  const voiceSubscribers = new Set<(frame: VoiceStreamFrame) => void>();

  function voiceSnapshot(): VoiceStatus {
    const voice = getVoiceConfig();
    return {
      ready: voice.enabled,
      engine: voice.engine,
      model_installed: true,
      model_name:
        voice.engine === "os_native"
          ? "os-native-speech"
          : "sherpa-onnx-streaming-zipformer-en",
      listening: voiceListening,
    };
  }

  function emitVoiceStatus(status: VoiceStatus = voiceSnapshot()): void {
    const frame: VoiceStreamFrame = { event: "status", data: structuredClone(status) };
    for (const subscriber of voiceSubscribers) subscriber(frame);
  }

  function emitVoiceTranscript(event: VoiceTranscriptEvent): void {
    if (event.text.trim()) lastTranscript = event.text;
    const frame: VoiceStreamFrame = { event: "transcript", data: structuredClone(event) };
    for (const subscriber of voiceSubscribers) subscriber(frame);
  }

  function subscribeVoice(listener: (frame: VoiceStreamFrame) => void): () => void {
    voiceSubscribers.add(listener);
    return () => {
      voiceSubscribers.delete(listener);
    };
  }

  function reset(): void {
    voiceListening = false;
    voiceSessionId = null;
    voiceSessionSeq = 0;
    lastTranscript = null;
  }

  function handleStart(body: unknown): MockResponse {
    if (body !== undefined && !isRecord(body)) {
      return err(400, "invalid_input", "Invalid voice start request.");
    }
    const voice = getVoiceConfig();
    const session_id = `vs-${++voiceSessionSeq}`;
    voiceSessionId = session_id;
    voiceListening = true;
    emitVoiceStatus(voiceSnapshot());
    const activeAppId =
      isRecord(body) && typeof body.active_app_id === "string" ? body.active_app_id : undefined;
    const activeWindowId =
      isRecord(body) && typeof body.active_window_id === "string"
        ? body.active_window_id
        : undefined;
    emitVoiceTranscript({
      session_id,
      text: "",
      is_final: false,
      vad_active: false,
      ...(activeAppId ? { active_app_id: activeAppId } : {}),
      ...(activeWindowId ? { active_window_id: activeWindowId } : {}),
    });
    const response: VoiceStartResponse = {
      session_id,
      listening: true,
      engine: voice.engine,
      ready: voice.enabled,
      error: voice.enabled ? null : "Streaming Voice is disabled.",
    };
    return { status: 200, body: response };
  }

  function handleStop(): MockResponse {
    const stopped = voiceListening || voiceSessionId !== null;
    const session_id = voiceSessionId;
    voiceListening = false;
    voiceSessionId = null;
    emitVoiceStatus(voiceSnapshot());
    const response: VoiceStopResponse = {
      stopped,
      session_id,
      last_transcript: lastTranscript,
    };
    return { status: 200, body: response };
  }

  return {
    reset,
    voiceSnapshot,
    emitVoiceStatus,
    emitVoiceTranscript,
    subscribeVoice,
    handleStart,
    handleStop,
  };
}
