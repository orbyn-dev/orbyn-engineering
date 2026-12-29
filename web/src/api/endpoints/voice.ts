import type { LiveTalkerProvider } from "../../generated/LiveTalkerProvider";
import type { VoiceEngineKind } from "../../generated/VoiceEngineKind";
import type { VoiceRefineRequest } from "../../generated/VoiceRefineRequest";
import type { VoiceRefineResponse } from "../../generated/VoiceRefineResponse";
import type { VoiceStatus } from "../../generated/VoiceStatus";
import type { VoiceTranscriptEvent as VoiceTranscriptEventWire } from "../../generated/VoiceTranscriptEvent";
import { serviceUrl } from "../origin.ts";
import { SseFrameParser, type SseFrame } from "../sseParser.ts";
import { authHeaders, failureFrom, isRecord, request } from "./transport.ts";

/** Streaming Voice transcript frame with optional runtime error and server turn-routing fields. */
export type VoiceTranscriptEvent = VoiceTranscriptEventWire & {
  error?: string | null;
  route_error?: string | null;
  routed_thread_id?: string | null;
  routed_turn_id?: string | null;
  routed_prompt?: string | null;
  utterance_seq?: number | null;
  source?: "native" | "http";
};

/** Optional request payload for `POST /api/voice/start`. */
export interface VoiceStartRequest {
  engine?: VoiceEngineKind;
  locale?: string;
  thread_id?: string;
  continuous?: boolean;
  manual_stop?: boolean;
  turn_end_silence_ms?: number;
  include_active_window?: boolean;
  active_app_id?: string;
  active_window_id?: string;
  app_name?: string;
  window_title?: string;
}

/** JSON response returned by `POST /api/voice/start`. */
export interface VoiceStartResponse {
  session_id: string;
  listening: boolean;
  engine: VoiceEngineKind;
  ready: boolean;
  error?: string | null;
}

/** JSON response returned by `POST /api/voice/stop`. */
export interface VoiceStopResponse {
  stopped: boolean;
  session_id?: string | null;
  last_transcript?: string | null;
  routed_turn_id?: string | null;
  routed_prompt?: string | null;
  utterance_seq?: number | null;
}

/** Optional request payload for `POST /api/voice/live/start`. */
export interface LiveTalkerStartRequest {
  call_id?: string;
  expected_routing_mode?: import("../../generated/VoiceRoutingMode").VoiceRoutingMode;
  provider?: LiveTalkerProvider;
  thread_id?: string;
  locale?: string;
  voice_name?: string;
  tts_rate?: number;
  enable_screen_frames?: boolean;
  external_audio?: boolean;
}

/** JSON response returned by `GET /api/voice/live/status` and `POST /api/voice/live/start`. */
export interface LiveTalkerStatus {
  active: boolean;
  session_id?: string | null;
  provider: LiveTalkerProvider;
  thread_id?: string | null;
  locale: string;
  tools: string[];
  screen_frames_enabled: boolean;
  key_configured: boolean;
  muted?: boolean;
  last_announcement?: string | null;
  error?: string | null;
}

/** JSON response returned by `POST /api/voice/live/stop`. */
export interface LiveTalkerStopResponse {
  stopped: boolean;
  session_id?: string | null;
}

export interface LiveTalkerMuteRequest { muted: boolean; }
export interface LiveTalkerMuteResponse { ok: boolean; muted: boolean; }
export interface LiveTalkerInterruptResponse { ok: boolean; }
export interface LiveTalkerTranscriptRequest { text: string; is_final: boolean; session_id?: string; request_id?: string; }
export interface LiveTalkerAudioRequest { session_id?: string; pcm16_base64: string; sample_rate_hz: number; }
export interface LiveTalkerIngestResponse { ok: boolean; accepted: boolean; muted: boolean; }

export type VoiceTurnNoticeKind =
  | "merged"
  | "steered"
  | "queued"
  | "thinking"
  | "working_in_background"
  | "waiting_for_more";

const VOICE_TURN_NOTICE_KINDS: ReadonlySet<string> = new Set<VoiceTurnNoticeKind>([
  "merged",
  "steered",
  "queued",
  "thinking",
  "working_in_background",
  "waiting_for_more",
]);

function isVoiceTurnNoticeKind(value: unknown): value is VoiceTurnNoticeKind {
  return typeof value === "string" && VOICE_TURN_NOTICE_KINDS.has(value);
}

const runStates = ["admitted", "starting", "running", "awaiting_approval", "completed", "failed", "cancelled", "interrupted"] as const satisfies readonly import("../../generated/RunState").RunState[];
const queueStates = ["queued", "held", "unavailable"] as const;

type Handoff = {
  type: "chief_handoff";
  session_id: string;
  request_id: string;
  thread_id: string;
  prompt: string;
  queued_message_id: string;
  run_id: string | null;
  state: typeof runStates[number] | typeof queueStates[number];
};

function isHandoff(obj: Record<string, unknown>): obj is Handoff {
  const nonempty = (s: unknown) => typeof s === "string" && !!s.trim();
  const states: readonly string[] = obj.run_id === null ? queueStates : runStates;
  return obj.type === "chief_handoff" && nonempty(obj.session_id) && nonempty(obj.thread_id)
    && nonempty(obj.request_id) && nonempty(obj.queued_message_id) && nonempty(obj.prompt)
    && (obj.run_id === null || nonempty(obj.run_id)) && typeof obj.state === "string" && states.includes(obj.state);
}

export type LiveTalkerStreamEvent =
  | Handoff
  | { type: "status"; status: LiveTalkerStatus }
  | { type: "listening" }
  | { type: "speaking" }
  | { type: "user_transcript"; text: string; is_final: boolean }
  | { type: "assistant_text"; text: string; is_final: boolean }
  | { type: "turn_notice"; kind: VoiceTurnNoticeKind; message: string }
  | { type: "barged_in" }
  | { type: "stopped_by_voice" }
  | { type: "muted"; muted: boolean }
  | { type: "error"; message: string }
  | { type: "closed" };

export interface LiveVoiceStreamHandlers {
  onStatus?: (status: LiveTalkerStatus) => void;
  onEvent?: (event: LiveTalkerStreamEvent) => void;
  onError?: (error: unknown) => void;
  onClose?: () => void;
}

/** Curated voice preset returned by `GET /api/voice/catalog`. */
export interface VoiceCatalogPreset {
  id: string;
  name: string;
  tagline: string;
  provider?: LiveTalkerProvider | "all" | string;
  default_bot?: string | null;
  locale?: string;
  sample_text?: string | null;
}

/** JSON response returned by `GET /api/voice/catalog`. */
export interface VoiceCatalogResponse {
  voices: VoiceCatalogPreset[];
  languages?: string[];
  default_voice?: string;
  default_speed?: number;
  default_tts_rate?: number;
  min_tts_rate?: number;
  max_tts_rate?: number;
  default_turn_end_silence_ms?: number;
  min_turn_end_silence_ms?: number;
  max_turn_end_silence_ms?: number;
  hardware_aec_supported?: boolean;
  vad_backend?: string;
}

/** Request payload for `POST /api/voice/preview`. */
export interface VoicePreviewRequest {
  voice_id: string;
  speed?: number;
  language?: string;
  text?: string;
}

/** JSON response returned by `POST /api/voice/preview`. */
export interface VoicePreviewResponse {
  ok: boolean;
  voice_id: string;
  audio_base64?: string | null;
  mime_type?: string | null;
  spoken?: boolean;
  played?: boolean;
  voice_name?: string;
  locale?: string;
  tts_rate?: number;
  sample_text?: string;
  error?: string | null;
}

export interface VoiceModelPackStatus {
  id: string; name: string; description: string; approx_size_mb: number;
  required: boolean; default?: boolean; installed: boolean; size_bytes: number;
}
export interface VoiceModelPacksResponse {
  packs: VoiceModelPackStatus[]; active_turn_detector: "smart_turn_v3_onnx" | "heuristic" | string; models_dir?: string;
}
export interface VoiceModelDownloadResponse {
  ok: boolean; pack_id: string; installed: boolean; bytes_downloaded: number;
  active_turn_detector: "smart_turn_v3_onnx" | "heuristic" | string; packs: VoiceModelPackStatus[];
}

export interface VoiceStreamHandlers {
  onStatus?: (status: VoiceStatus) => void;
  onTranscript?: (event: VoiceTranscriptEvent) => void;
  onError?: (error: unknown) => void;
  onClose?: () => void;
}

function isLiveTalkerProvider(value: unknown): value is LiveTalkerProvider {
  return value === "local_hybrid" || value === "gemini_live" || value === "openai_realtime";
}

function parseLiveTalkerStatus(raw: unknown): LiveTalkerStatus | null {
  if (
    !isRecord(raw) ||
    typeof raw.active !== "boolean" ||
    !isLiveTalkerProvider(raw.provider) ||
    typeof raw.locale !== "string" ||
    !Array.isArray(raw.tools) ||
    !raw.tools.every((tool): tool is string => typeof tool === "string") ||
    typeof raw.screen_frames_enabled !== "boolean" ||
    typeof raw.key_configured !== "boolean"
  ) {
    return null;
  }
  return {
    active: raw.active,
    provider: raw.provider,
    locale: raw.locale,
    tools: raw.tools,
    screen_frames_enabled: raw.screen_frames_enabled,
    key_configured: raw.key_configured,
    ...(typeof raw.session_id === "string" || raw.session_id === null ? { session_id: raw.session_id } : {}),
    ...(typeof raw.thread_id === "string" || raw.thread_id === null ? { thread_id: raw.thread_id } : {}),
    ...(typeof raw.muted === "boolean" ? { muted: raw.muted } : {}),
    ...(typeof raw.last_announcement === "string" || raw.last_announcement === null
      ? { last_announcement: raw.last_announcement }
      : {}),
    ...(typeof raw.error === "string" || raw.error === null ? { error: raw.error } : {}),
  };
}

function parseTranscriptFrame(raw: unknown): VoiceTranscriptEvent | null {
  if (!isRecord(raw) || typeof raw.text !== "string") return null;
  return {
    session_id: typeof raw.session_id === "string" ? raw.session_id : "",
    text: raw.text,
    is_final: raw.is_final === true,
    vad_active: raw.vad_active === true,
    ...(typeof raw.active_app_id === "string" ? { active_app_id: raw.active_app_id } : {}),
    ...(typeof raw.active_window_id === "string" ? { active_window_id: raw.active_window_id } : {}),
    ...(typeof raw.error === "string" || raw.error === null ? { error: raw.error } : {}),
    ...(typeof raw.route_error === "string" || raw.route_error === null
      ? { route_error: raw.route_error }
      : {}),
    ...(typeof raw.routed_thread_id === "string" || raw.routed_thread_id === null
      ? { routed_thread_id: raw.routed_thread_id }
      : {}),
    ...(typeof raw.routed_turn_id === "string" || raw.routed_turn_id === null
      ? { routed_turn_id: raw.routed_turn_id }
      : {}),
    ...(typeof raw.routed_prompt === "string" || raw.routed_prompt === null
      ? { routed_prompt: raw.routed_prompt }
      : {}),
    ...(typeof raw.utterance_seq === "number" ? { utterance_seq: raw.utterance_seq } : {}),
  };
}

function dispatchVoiceFrame(frame: SseFrame, handlers: VoiceStreamHandlers): void {
  if (frame.eventName !== "status" && frame.eventName !== "transcript") return;
  let parsed: unknown;
  try {
    parsed = JSON.parse(frame.data);
  } catch {
    return;
  }
  if (frame.eventName === "status") {
    handlers.onStatus?.(parsed as VoiceStatus);
  } else {
    const transcript = parseTranscriptFrame(parsed);
    if (transcript) {
      handlers.onTranscript?.(transcript);
    }
  }
}

function parseLiveVoiceFrame(frame: SseFrame): LiveTalkerStreamEvent | null {
  let parsed: unknown;
  try { parsed = JSON.parse(frame.data); } catch { return null; }
  const obj = isRecord(parsed) ? parsed : null;
  const kind = frame.eventName ?? (obj && typeof obj.type === "string" ? obj.type : undefined);
  if (kind === "status") {
    const status = parseLiveTalkerStatus(obj);
    return status ? { type: "status", status } : null;
  }
  if (kind === "speaking" || kind === "listening" || kind === "barged_in" || kind === "stopped_by_voice" || kind === "closed") return { type: kind };
  if ((kind === "user_transcript" || kind === "assistant_text") && obj && typeof obj.text === "string") {
    return { type: kind, text: obj.text, is_final: obj.is_final === true };
  }
  if (kind === "chief_handoff" && obj && isHandoff(obj)) return obj;
  if (kind === "turn_notice" && obj && isVoiceTurnNoticeKind(obj.kind) && typeof obj.message === "string") {
    return { type: "turn_notice", kind: obj.kind, message: obj.message };
  }
  if (kind === "muted" && obj && typeof obj.muted === "boolean") return { type: "muted", muted: obj.muted };
  if (kind === "error" && obj && typeof obj.message === "string") return { type: "error", message: obj.message };
  return null;
}

function openAuthenticatedSse(
  path: string,
  onFrame: (frame: SseFrame) => void,
  lifecycle: { onError?: (error: unknown) => void; onClose?: () => void },
  signal?: AbortSignal,
): () => void {
  const controller = new AbortController();
  let stopped = false;

  const onExternalAbort = () => {
    stopped = true;
    controller.abort();
  };

  const stop = () => {
    if (stopped) return;
    stopped = true;
    signal?.removeEventListener("abort", onExternalAbort);
    controller.abort();
  };

  if (signal) {
    if (signal.aborted) {
      stopped = true;
      controller.abort();
      return stop;
    }
    signal.addEventListener("abort", onExternalAbort, { once: true });
  }

  const run = async () => {
    let reader: ReadableStreamDefaultReader<string> | null = null;
    let errored = false;
    try {
      const response = await fetch(serviceUrl(path), {
        signal: controller.signal,
        credentials: "same-origin",
        headers: {
          ...authHeaders(),
          Accept: "text/event-stream",
        },
      });
      if (!response.ok || !response.body) {
        errored = true;
        if (!stopped && !controller.signal.aborted) {
          lifecycle.onError?.(await failureFrom(response));
        }
        return;
      }
      const parser = new SseFrameParser();
      reader = response.body.pipeThrough(new TextDecoderStream()).getReader();
      for (;;) {
        const { value, done } = await reader.read();
        if (done || stopped || controller.signal.aborted) break;
        for (const frame of parser.push(value)) {
          if (stopped || controller.signal.aborted) break;
          onFrame(frame);
        }
      }
    } catch (error) {
      errored = true;
      if (!stopped && !controller.signal.aborted) {
        lifecycle.onError?.(error);
      }
    } finally {
      reader?.releaseLock();
      signal?.removeEventListener("abort", onExternalAbort);
      if (!errored && !stopped && !controller.signal.aborted) {
        lifecycle.onClose?.();
      }
    }
  };

  void run();
  return stop;
}

/**
 * Opens an authenticated `GET /api/voice/stream` SSE subscription and dispatches
 * `"status"` and `"transcript"` frames. Returns a teardown function that aborts the stream.
 */
export function subscribeVoiceStream(
  handlers: VoiceStreamHandlers,
  signal?: AbortSignal,
): () => void {
  return openAuthenticatedSse(
    "/api/voice/stream",
    (frame) => dispatchVoiceFrame(frame, handlers),
    handlers,
    signal,
  );
}

/**
 * Opens an authenticated `GET /api/voice/live/stream` SSE subscription and dispatches
 * structured Live Talker events. Returns a teardown function that aborts the stream.
 */
export function subscribeVoiceLiveStream(
  handlers: LiveVoiceStreamHandlers,
  signal?: AbortSignal,
): () => void {
  return openAuthenticatedSse(
    "/api/voice/live/stream",
    (frame) => {
      const event = parseLiveVoiceFrame(frame);
      if (!event) return;
      if (event.type === "status") {
        handlers.onStatus?.(event.status);
      }
      handlers.onEvent?.(event);
    },
    handlers,
    signal,
  );
}

export const voiceEndpoints = {
  voiceRefine: (body: VoiceRefineRequest, signal: AbortSignal) =>
    request<VoiceRefineResponse>("POST", "/api/voice/refine", body, signal),

  /** Starts a live Streaming Voice capture session. */
  voiceStart: (body: VoiceStartRequest = {}) =>
    request<VoiceStartResponse>("POST", "/api/voice/start", body),

  /** With a session_id, stop only the matching Streaming Voice capture. */
  voiceStop: (body?: { cancel?: boolean; session_id?: string }) =>
    request<VoiceStopResponse>("POST", "/api/voice/stop", body),

  /** Immediately stops active OS TTS playback, or toggles runtime mute when `muted` is provided. */
  voiceStopTts: (body?: { muted?: boolean }) =>
    request<{ stopped: boolean; muted?: boolean }>("POST", "/api/voice/tts/stop", body ?? {}),

  /** Resolve the managed model before opening the microphone. */
  voiceChiefModel: (threadId: string) =>
    request<unknown>("GET", "/api/voice/live/chief-model?thread_id=" + encodeURIComponent(threadId)),

  /** Reads full-duplex Live Talker status (never returns API keys). */
  voiceLiveStatus: (signal?: AbortSignal) =>
    request<LiveTalkerStatus>("GET", "/api/voice/live/status", undefined, signal),

  /** Starts a full-duplex Live Talker session. */
  voiceLiveStart: (body: LiveTalkerStartRequest = {}) =>
    body.call_id
      ? request<LiveTalkerStatus>("POST", "/api/voice/live/start-session", body, AbortSignal.timeout(15000))
      : request<LiveTalkerStatus>("POST", "/api/voice/live/start", body),

  /** Stops an active full-duplex Live Talker session. */
  voiceLiveStop: () =>
    request<LiveTalkerStopResponse>("POST", "/api/voice/live/stop", {}),

  /** Separate path so an older service cannot silently ignore the session fence. */
  voiceLiveStopSession: (expected_session_id: string) =>
    request<LiveTalkerStopResponse>("POST", "/api/voice/live/stop-session", { expected_session_id }, AbortSignal.timeout(5000)),

  /** Atomically mutes or unmutes microphone capture for an active Live Talker session. */
  voiceLiveMute: (body: LiveTalkerMuteRequest) =>
    request<LiveTalkerMuteResponse>("POST", "/api/voice/live/mute", body),

  /** Interrupts active Live Talker playback (24 kHz sink, TTS, and backend barge-in). */
  voiceLiveInterrupt: () =>
    request<LiveTalkerInterruptResponse>("POST", "/api/voice/live/interrupt", {}),

  /** Pushes an externally captured user transcript into an active Live Talker session. */
  voiceLiveTranscript: (body: LiveTalkerTranscriptRequest) =>
    request<LiveTalkerIngestResponse>("POST", "/api/voice/live/transcript", body),

  /** Pushes externally captured PCM16 LE mono audio into an active Live Talker session. */
  voiceLiveAudio: (body: LiveTalkerAudioRequest) =>
    request<LiveTalkerIngestResponse>("POST", "/api/voice/live/audio", body),

  /** Reads curated Streaming Voice & Live Talker voice presets. */
  voiceCatalog: (signal?: AbortSignal) =>
    request<VoiceCatalogResponse>("GET", "/api/voice/catalog", undefined, signal),

  /** Plays or synthesizes a short 1-click voice preset preview. */
  voicePreview: (body: VoicePreviewRequest) =>
    request<VoicePreviewResponse>("POST", "/api/voice/preview", body),

  voiceModels: (signal?: AbortSignal) =>
    request<VoiceModelPacksResponse>("GET", "/api/voice/models", undefined, signal),
  downloadVoiceModel: (packId: string) =>
    request<VoiceModelDownloadResponse>("POST", "/api/voice/models/download", { pack_id: packId }),

  /** Subscribes to the Streaming Voice status and transcript SSE stream. */
  subscribeVoiceStream,

  /** Subscribes to the full-duplex Live Talker SSE event stream. */
  subscribeVoiceLiveStream,
};
