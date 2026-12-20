import type {
  VoiceConfig,
  VoiceEngineKind,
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

export function voiceUnavailableMessage(engine: VoiceEngineKind): string {
  return engine === "os_native"
    ? "OS speech recognition is unavailable in this build."
    : "The built-in speech recognizer is unavailable in this build.";
}

export function createVoicePluginMock(getVoiceConfig: () => VoiceConfig) {
  let lastTranscript: string | null = null;
  const voiceSubscribers = new Set<(frame: VoiceStreamFrame) => void>();

  function voiceSnapshot(): VoiceStatus {
    const voice = getVoiceConfig();
    return {
      ready: false,
      engine: voice.engine,
      model_installed: false,
      model_name:
        voice.engine === "os_native"
          ? "os-native-speech"
          : "sherpa-onnx-streaming-zipformer-en",
      listening: false,
      error: voiceUnavailableMessage(voice.engine),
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
    lastTranscript = null;
  }

  function handleStart(body: unknown): MockResponse {
    if (body !== undefined && !isRecord(body)) {
      return err(400, "invalid_input", "Invalid voice start request.");
    }
    const voice = getVoiceConfig();
    if (!voice.enabled) {
      return err(400, "invalid_input", "Streaming Voice is disabled in settings.");
    }
    return err(400, "invalid_input", voiceUnavailableMessage(voice.engine));
  }

  function handleStop(): MockResponse {
    emitVoiceStatus(voiceSnapshot());
    const response: VoiceStopResponse = {
      stopped: false,
      session_id: null,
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
