import type {
  LiveTalkerProvider,
  VoiceCatalogPreset,
  VoiceCatalogResponse,
  VoiceConfig,
  VoiceEngineKind,
  VoiceModelDownloadResponse,
  VoiceModelPackStatus,
  VoiceModelPacksResponse,
  VoicePreviewResponse,
  VoiceStatus,
  VoiceStopResponse,
  VoiceTranscriptEvent,
} from "../../src/api/types.ts";
import type {
  LiveTalkerIngestResponse,
  LiveTalkerInterruptResponse,
  LiveTalkerMuteResponse,
  LiveTalkerStatus,
  LiveTalkerStopResponse,
} from "../../src/api/endpoints/voice.ts";
import { DEFAULT_VOICE_HOTKEY } from "../../src/product/shell/shortcutDefaults.ts";
import { err, type MockResponse } from "./types.ts";
import { isRecord } from "./harness/helpers.ts";

const MOCK_VOICE_CATALOG: readonly VoiceCatalogPreset[] = [
  { id: "sage", name: "Sage", tagline: "Warm & calm", provider: "all", default_bot: "Chief of Staff" },
  { id: "helix", name: "Helix", tagline: "Crisp & clear", provider: "all", default_bot: "Builder" },
  { id: "liora", name: "Liora", tagline: "Bright & steady", provider: "all", default_bot: null },
  { id: "atlas", name: "Atlas", tagline: "Low & focused", provider: "all", default_bot: "Reviewer" },
  { id: "nova", name: "Nova", tagline: "Neutral studio", provider: "all", default_bot: null },
  { id: "cove", name: "Cove", tagline: "Light & fast", provider: "all", default_bot: null },
];

const MOCK_VOICE_MODEL_PACKS: readonly Omit<VoiceModelPackStatus, "installed">[] = [
  { id: "silero-vad-v5", name: "Silero VAD v5", description: "Lightweight neural voice activity detector (~2.3 MB).", approx_size_mb: 2, required: true, default: true, size_bytes: 2327524 },
  { id: "sherpa-zipformer-en-int8", name: "Sherpa-ONNX Streaming Zipformer English (int8)", description: "Default offline streaming English transducer model (~73 MB int8).", approx_size_mb: 73, required: true, default: true, size_bytes: 72654782 },
  { id: "sherpa-zipformer-bilingual-zh-en-int8", name: "Sherpa-ONNX Streaming Zipformer Bilingual ZH+EN (int8)", description: "Optional offline streaming Chinese + English bilingual transducer model.", approx_size_mb: 190, required: false, default: false, size_bytes: 199056205 },
  { id: "smart-turn-v3-int8", name: "Smart Turn v3 Semantic Turn Detector (int8)", description: "Optional local acoustic + semantic end-of-turn detector (~9 MB int8 ONNX).", approx_size_mb: 9, required: false, default: false, size_bytes: 8679182 },
];

export type VoiceStreamFrame =
  | { event: "status"; data: VoiceStatus }
  | { event: "transcript"; data: VoiceTranscriptEvent };

export type LiveVoiceStreamFrame = { event: string; data: unknown };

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
    hotkey: DEFAULT_VOICE_HOTKEY,
    floating_pill: true,
    tts_replies: false,
    include_active_window_default: false,
    mode: "dictation",
    live_provider: "local_hybrid",
  };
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
  const claimedCalls = new Set<string>();
  let liveSessionId: string | null = null;
  let liveProvider: LiveTalkerProvider = "local_hybrid";
  let liveThreadId: string | null = null;
  let liveScreenFrames = false;
  let liveMuted = false;
  let liveSeq = 0;
  const installedPacks = new Set<string>();
  const voiceSubscribers = new Set<(frame: VoiceStreamFrame) => void>();
  const liveSubscribers = new Set<(frame: LiveVoiceStreamFrame) => void>();

  function voiceSnapshot(): VoiceStatus {
    const voice = getVoiceConfig();
    return {
      capabilities: voice.enabled ? ["smart_dictation"] : [],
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
      ? ["delegate_task", "steer_task", "task_status", "stop_task", "computer_act", "computer_draw"]
      : ["delegate_task", "steer_task", "task_status", "stop_task"];
    return {
      active: liveActive,
      session_id: liveSessionId,
      provider,
      thread_id: liveThreadId,
      locale: "en-US",
      tools,
      screen_frames_enabled: liveActive && liveScreenFrames,
      key_configured: provider === "local_hybrid",
      muted: liveActive && liveMuted,
      last_announcement: null,
      error: null,
    };
  }

  function emitLiveVoiceEvent(frame: LiveVoiceStreamFrame): void {
    for (const subscriber of liveSubscribers) subscriber(structuredClone(frame));
  }

  function subscribeLiveVoice(listener: (frame: LiveVoiceStreamFrame) => void): () => void {
    liveSubscribers.add(listener);
    return () => {
      liveSubscribers.delete(listener);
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
    liveMuted = false;
    liveSeq = 0;
    installedPacks.clear();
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

  function handleStop(body: unknown): MockResponse {
    // The mock has no active recognizer. A scoped stop cannot read a cached transcript.
    if (isRecord(body) && body.session_id != null) {
      if (typeof body.session_id !== "string") return err(400, "invalid_input", "Invalid voice stop request.");
      return { status: 200, body: { stopped: false } };
    }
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
    if (method === "POST" && (action === "start" || action === "start-session")) {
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
      const id = isRecord(body) && typeof body.call_id === "string" ? body.call_id : null;
      if (voice.routing_mode === "chief_chat" && (action !== "start-session" ||
          !isRecord(body) || body.expected_routing_mode !== "chief_chat")) {
        return err(400, "invalid_input", "Choose a guarded Chief call.");
      }
      if (action === "start-session") {
        if (!id || !/^voice-[0-9a-f]{32}$/.test(id) || claimedCalls.has(id) || voice.routing_mode !== "chief_chat") {
          return err(400, "invalid_input", "Invalid or reused Chief call ID.");
        }
        claimedCalls.add(id);
      }
      liveActive = true;
      liveMuted = false;
      liveSessionId = action === "start-session" ? id : `live-${++liveSeq}`;
      liveProvider = requestedProvider;
      liveThreadId = isRecord(body) && typeof body.thread_id === "string" ? body.thread_id : null;
      liveScreenFrames =
        isComputerUseEnabled() && isRecord(body) && body.enable_screen_frames === true;
      emitLiveVoiceEvent({ event: "listening", data: { type: "listening" } });
      return { status: 200, body: liveSnapshot() };
    }
    if (method === "POST" && (action === "stop" || action === "stop-session")) {
      if (action === "stop-session" && isRecord(body) && typeof body.expected_session_id === "string") claimedCalls.add(body.expected_session_id);
      if (action === "stop-session" && (!isRecord(body) || !body.expected_session_id || body.expected_session_id !== liveSessionId)) {
        return { status: 200, body: { stopped: false, session_id: null } };
      }
      const response: LiveTalkerStopResponse = {
        stopped: liveActive || liveSessionId !== null,
        session_id: liveSessionId,
      };
      liveActive = false;
      liveMuted = false;
      liveSessionId = null;
      liveScreenFrames = false;
      emitLiveVoiceEvent({ event: "closed", data: { type: "closed" } });
      return { status: 200, body: response };
    }
    if (method === "POST" && action === "mute") {
      if (!isRecord(body) || typeof body.muted !== "boolean") return err(400, "invalid_input", "Invalid live talker mute request.");
      if (!liveActive) return err(400, "invalid_input", "No active Live Talker session.");
      liveMuted = body.muted;
      emitLiveVoiceEvent({ event: "muted", data: { type: "muted", muted: liveMuted } });
      return { status: 200, body: { ok: true, muted: liveMuted } satisfies LiveTalkerMuteResponse };
    }
    if (method === "POST" && action === "interrupt") {
      if (!liveActive) return err(400, "invalid_input", "No active Live Talker session.");
      emitLiveVoiceEvent({ event: "barged_in", data: { type: "barged_in" } });
      return { status: 200, body: { ok: true } satisfies LiveTalkerInterruptResponse };
    }
    if (method === "POST" && action === "transcript") {
      if (!isRecord(body) || typeof body.text !== "string") return err(400, "invalid_input", "Invalid live talker transcript request.");
      if (!liveActive) return err(400, "invalid_input", "No active Live Talker session.");
      if (liveMuted) return { status: 200, body: { ok: true, accepted: false, muted: true } satisfies LiveTalkerIngestResponse };
      const text = body.text.trim();
      if (text) emitLiveVoiceEvent({ event: "user_transcript", data: { type: "user_transcript", text, is_final: body.is_final === true } });
      return { status: 200, body: { ok: true, accepted: Boolean(text), muted: false } satisfies LiveTalkerIngestResponse };
    }
    if (method === "POST" && action === "audio") {
      if (!isRecord(body) || typeof body.pcm16_base64 !== "string" || typeof body.sample_rate_hz !== "number") {
        return err(400, "invalid_input", "Invalid live talker audio request.");
      }
      if (!liveActive) return err(400, "invalid_input", "No active Live Talker session.");
      return { status: 200, body: { ok: true, accepted: !liveMuted, muted: liveMuted } satisfies LiveTalkerIngestResponse };
    }
    return null;
  }

  function handleCatalog(): MockResponse {
    const response: VoiceCatalogResponse = {
      voices: MOCK_VOICE_CATALOG.map((preset) => ({ ...preset })),
      languages: ["auto", "en", "vi", "ja", "es", "fr", "de", "ko", "zh"],
      default_voice: "sage",
      default_speed: 1.0,
    };
    return { status: 200, body: response };
  }

  function handlePreview(body: unknown): MockResponse {
    if (!isRecord(body) || typeof body.voice_id !== "string" || !body.voice_id.trim()) {
      return err(400, "invalid_input", "voice_id is required.");
    }
    const response: VoicePreviewResponse = {
      ok: true,
      voice_id: body.voice_id.trim(),
      spoken: true,
    };
    return { status: 200, body: response };
  }

  function modelsSnapshot(): VoiceModelPacksResponse {
    return {
      packs: MOCK_VOICE_MODEL_PACKS.map((p) => ({ ...p, installed: installedPacks.has(p.id) })),
      active_turn_detector: installedPacks.has("smart-turn-v3-int8") ? "smart_turn_v3_onnx" : "heuristic",
      models_dir: "~/.orbyn/models/voice",
    };
  }

  function handleModelsDownload(body: unknown): MockResponse {
    const packId = isRecord(body) && typeof body.pack_id === "string" ? body.pack_id.trim() : "";
    const pack = MOCK_VOICE_MODEL_PACKS.find((item) => item.id === packId);
    if (!packId) return err(400, "invalid_input", "pack_id is required.");
    if (!pack) return err(400, "invalid_input", `Unknown voice model pack '${packId}'.`);
    installedPacks.add(pack.id);
    const snap = modelsSnapshot();
    const res: VoiceModelDownloadResponse = { ok: true, pack_id: pack.id, installed: true, bytes_downloaded: pack.size_bytes, active_turn_detector: snap.active_turn_detector, packs: snap.packs };
    return { status: 200, body: res };
  }

  function handleRoute(method: string, seg: string[], body: unknown): MockResponse | null {
    if (method === "GET" && seg[2] === "status" && seg.length === 3) return { status: 200, body: voiceSnapshot() };
    if (method === "POST" && seg[2] === "start" && seg.length === 3) return handleStart(body);
    if (method === "POST" && seg[2] === "stop" && seg.length === 3) return handleStop(body);
    if (method === "POST" && seg[2] === "tts" && seg[3] === "stop" && seg.length === 4) return { status: 200, body: { stopped: true } };
    if (method === "GET" && seg[2] === "catalog" && seg.length === 3) return handleCatalog();
    if (method === "POST" && seg[2] === "preview" && seg.length === 3) return handlePreview(body);
    if (method === "GET" && seg[2] === "models" && seg.length === 3) return { status: 200, body: modelsSnapshot() };
    if (method === "POST" && seg[2] === "models" && seg[3] === "download" && seg.length === 4) return handleModelsDownload(body);
    if (seg[2] === "live" && seg.length === 4) return handleLive(method, seg[3], body);
    return null;
  }

  return {
    reset,
    voiceSnapshot,
    liveSnapshot,
    emitVoiceStatus,
    emitVoiceTranscript,
    subscribeVoice,
    emitLiveVoiceEvent,
    subscribeLiveVoice,
    handleStart,
    handleStop,
    handleLive,
    handleRoute,
  };
}
