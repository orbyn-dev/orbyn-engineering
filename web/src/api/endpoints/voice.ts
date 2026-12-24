import type { LiveTalkerProvider } from "../../generated/LiveTalkerProvider";
import type { VoiceEngineKind } from "../../generated/VoiceEngineKind";
import type { VoiceStatus } from "../../generated/VoiceStatus";
import type { VoiceTranscriptEvent as VoiceTranscriptEventWire } from "../../generated/VoiceTranscriptEvent";
import { serviceUrl } from "../origin.ts";
import { authHeaders, failureFrom, request } from "./transport.ts";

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
export interface LiveTalkerTranscriptRequest { text: string; is_final: boolean; }
export interface LiveTalkerAudioRequest { pcm16_base64: string; sample_rate_hz: number; }
export interface LiveTalkerIngestResponse { ok: boolean; accepted: boolean; muted: boolean; }

export type LiveTalkerStreamEvent =
  | { type: "status"; status: LiveTalkerStatus }
  | { type: "listening" }
  | { type: "user_transcript"; text: string; is_final: boolean }
  | { type: "assistant_text"; text: string; is_final: boolean }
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

export interface VoiceStreamHandlers {
  onStatus?: (status: VoiceStatus) => void;
  onTranscript?: (event: VoiceTranscriptEvent) => void;
  onError?: (error: unknown) => void;
  onClose?: () => void;
}

type VoiceSseFrame = {
  eventName: string | undefined;
  data: string;
};

/** Incremental `text/event-stream` parser preserving `event:` names for `/api/voice/stream`. */
class VoiceSseParser {
  private buffer = "";
  private currentEvent: string | undefined;
  private dataLines: string[] = [];

  push(chunk: string): VoiceSseFrame[] {
    this.buffer += chunk;
    const out: VoiceSseFrame[] = [];
    for (;;) {
      const match = /\r\n|\n|\r/.exec(this.buffer);
      if (!match) break;
      // A lone trailing CR might be the first half of CRLF in the next chunk.
      if (match[0] === "\r" && match.index === this.buffer.length - 1) break;
      const line = this.buffer.slice(0, match.index);
      this.buffer = this.buffer.slice(match.index + match[0].length);
      if (line === "") {
        if (this.dataLines.length > 0) {
          out.push({
            eventName: this.currentEvent,
            data: this.dataLines.join("\n"),
          });
        }
        this.currentEvent = undefined;
        this.dataLines = [];
      } else if (line.startsWith(":")) {
        continue;
      } else if (line.startsWith("event:")) {
        this.currentEvent = line.slice(6).trim();
      } else if (line.startsWith("data:")) {
        const value = line.slice(5);
        this.dataLines.push(value.startsWith(" ") ? value.slice(1) : value);
      }
    }
    return out;
  }
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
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

function dispatchVoiceFrame(frame: VoiceSseFrame, handlers: VoiceStreamHandlers): void {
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

function parseLiveVoiceFrame(frame: VoiceSseFrame): LiveTalkerStreamEvent | null {
  let parsed: unknown;
  try { parsed = JSON.parse(frame.data); } catch { return null; }
  const obj = isRecord(parsed) ? parsed : null;
  const kind = frame.eventName ?? (obj && typeof obj.type === "string" ? obj.type : undefined);
  if (kind === "status") return obj && typeof obj.active === "boolean" ? { type: "status", status: obj as unknown as LiveTalkerStatus } : null;
  if (kind === "listening" || kind === "barged_in" || kind === "stopped_by_voice" || kind === "closed") return { type: kind };
  if ((kind === "user_transcript" || kind === "assistant_text") && obj && typeof obj.text === "string") {
    return { type: kind, text: obj.text, is_final: obj.is_final === true };
  }
  if (kind === "muted" && obj && typeof obj.muted === "boolean") return { type: "muted", muted: obj.muted };
  if (kind === "error" && obj && typeof obj.message === "string") return { type: "error", message: obj.message };
  return null;
}

function openAuthenticatedSse(
  path: string,
  onFrame: (frame: VoiceSseFrame) => void,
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
      const parser = new VoiceSseParser();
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
  /** Starts a live Streaming Voice capture session. */
  voiceStart: (body: VoiceStartRequest = {}) =>
    request<VoiceStartResponse>("POST", "/api/voice/start", body),

  /** Stops or cancels the currently active Streaming Voice session, if any. */
  voiceStop: (body?: { cancel?: boolean }) =>
    request<VoiceStopResponse>("POST", "/api/voice/stop", body),

  /** Immediately stops active OS TTS playback, or toggles runtime mute when `muted` is provided. */
  voiceStopTts: (body?: { muted?: boolean }) =>
    request<{ stopped: boolean; muted?: boolean }>("POST", "/api/voice/tts/stop", body ?? {}),

  /** Reads full-duplex Live Talker status (never returns API keys). */
  voiceLiveStatus: (signal?: AbortSignal) =>
    request<LiveTalkerStatus>("GET", "/api/voice/live/status", undefined, signal),

  /** Starts a full-duplex Live Talker session. */
  voiceLiveStart: (body: LiveTalkerStartRequest = {}) =>
    request<LiveTalkerStatus>("POST", "/api/voice/live/start", body),

  /** Stops an active full-duplex Live Talker session. */
  voiceLiveStop: () =>
    request<LiveTalkerStopResponse>("POST", "/api/voice/live/stop", {}),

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

  /** Subscribes to the Streaming Voice status and transcript SSE stream. */
  subscribeVoiceStream,

  /** Subscribes to the full-duplex Live Talker SSE event stream. */
  subscribeVoiceLiveStream,
};
