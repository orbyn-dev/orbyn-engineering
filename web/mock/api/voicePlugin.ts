import type {
  LiveTalkerProvider,
  VoiceConfig,
  VoiceEngineKind,
  VoiceStatus,
  VoiceStopResponse,
  VoiceTranscriptEvent,
} from "../../src/api/types.ts";
import type { LiveTalkerStatus, LiveTalkerStopResponse } from "../../src/api/endpoints/voice.ts";
import { err, type MockResponse } from "./types.ts";

export type VoiceStreamFrame =
  | { event: "status"; data: VoiceStatus }
  | { event: "transcript"; data: VoiceTranscriptEvent };

const LIVE_PROVIDERS = new Set<LiveTalkerProvider>([
  "local_hybrid",
  "gemini_live",
  "openai_realtime",
]);

export function isLiveTalkerProvider(value: unknown): value is LiveTalkerProvider {
  return typeof value === "string" && LIVE_PROVIDERS.has(value as LiveTalkerProvider);
}

export function defaultVoiceConfig(): VoiceConfig {
  return {
    enabled: false,
    engine: "builtin_sherpa",
    hotkey: "Option+Space",
    floating_pill: true,
    tts_replies: false,
    include_active_window_default: false,
    mode: "dictation",
    live_provider: "local_hybrid",
  };
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

export function voiceUnavailableMessage(engine: VoiceEngineKind): string {
  return engine === "os_native"
    ? "OS speech recognition is unavailable in this build."
    : "The built-in speech recognizer is unavailable in this build.";
}

export function createVoicePluginMock(
  getVoiceConfig: () => VoiceConfig,
  isComputerUseEnabled: () => boolean = () => false,
) {
  let lastTranscript: string | null = null;
  let liveActive = false;
  let liveSessionId: string | null = null;
  let liveProvider: LiveTalkerProvider = "local_hybrid";
  let liveThreadId: string | null = null;
  let liveScreenFrames = false;
  let liveSeq = 0;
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

  function liveSnapshot(): LiveTalkerStatus {
    const voice = getVoiceConfig();
    const cuEnabled = isComputerUseEnabled();
    const provider = liveActive ? liveProvider : voice.live_provider;
    const tools = cuEnabled
      ? ["delegate_task", "task_status", "stop_task", "computer_act", "computer_draw"]
      : ["delegate_task", "task_status", "stop_task"];
    return {
      active: liveActive,
      session_id: liveSessionId,
      provider,
      thread_id: liveThreadId,
      locale: "en-US",
      tools,
      screen_frames_enabled: liveActive && liveScreenFrames,
      key_configured: provider === "local_hybrid",
      last_announcement: null,
      error: null,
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
    liveActive = false;
    liveSessionId = null;
    liveProvider = "local_hybrid";
    liveThreadId = null;
    liveScreenFrames = false;
    liveSeq = 0;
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

  function handleLive(method: string, action: string | undefined, body: unknown): MockResponse | null {
    if (method === "GET" && action === "status") {
      return { status: 200, body: liveSnapshot() };
    }
    if (method === "POST" && action === "start") {
      if (body !== undefined && !isRecord(body)) {
        return err(400, "invalid_input", "Invalid live talker start request.");
      }
      const voice = getVoiceConfig();
      if (!voice.enabled) {
        return err(400, "invalid_input", "Streaming Voice is disabled in settings.");
      }
      const requestedProvider =
        isRecord(body) && body.provider !== undefined ? body.provider : voice.live_provider;
      if (!isLiveTalkerProvider(requestedProvider)) {
        return err(400, "invalid_input", "Invalid live talker provider.");
      }
      if (requestedProvider !== "local_hybrid") {
        return err(400, "invalid_input", "Cloud live talker requires an API key saved in the OS Keychain.");
      }
      liveActive = true;
      liveSessionId = `live-${++liveSeq}`;
      liveProvider = requestedProvider;
      liveThreadId = isRecord(body) && typeof body.thread_id === "string" ? body.thread_id : null;
      liveScreenFrames =
        isComputerUseEnabled() && isRecord(body) && body.enable_screen_frames === true;
      return { status: 200, body: liveSnapshot() };
    }
    if (method === "POST" && action === "stop") {
      const response: LiveTalkerStopResponse = {
        stopped: liveActive || liveSessionId !== null,
        session_id: liveSessionId,
      };
      liveActive = false;
      liveSessionId = null;
      liveScreenFrames = false;
      return { status: 200, body: response };
    }
    return null;
  }

  return {
    reset,
    voiceSnapshot,
    emitVoiceStatus,
    emitVoiceTranscript,
    subscribeVoice,
    handleStart,
    handleStop,
    handleLive,
  };
}
