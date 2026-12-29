import { bridge } from "../../../api/bridge";
import type {
  LiveTalkerProvider,
  VoiceEngineKind,
  VoiceStartRequest,
  VoiceStartResponse,
  VoiceStatus,
  VoiceStopResponse,
  VoiceTranscriptEvent,
} from "../../../api/types";

export const VOICE_TRANSCRIPT_EVENT = "orbyn://voice-transcript";
export const VOICE_HOTKEY_EVENT = "orbyn://voice-hotkey";

export type VoiceHotkeyAction = "toggle" | "press" | "release";

type TauriEventBridge = {
  invoke?: (command: string, args?: Record<string, unknown>) => unknown;
  transformCallback?: (callback: (event: unknown) => void, once?: boolean) => number;
  unregisterCallback?: (id: number) => void;
};

export function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function getBridge(): TauriEventBridge | undefined {
  if (typeof window === "undefined") return undefined;
  return bridge() as TauriEventBridge | undefined;
}

function unwrapEventPayload(message: unknown): unknown {
  if (isRecord(message) && "payload" in message) {
    return message.payload;
  }
  return message;
}

export function parseVoiceStatus(raw: unknown): VoiceStatus | null {
  if (!isRecord(raw)) return null;
  if (typeof raw.ready !== "boolean" || typeof raw.listening !== "boolean") return null;
  const engine =
    raw.engine === "os_native" ? "os_native" : raw.engine === "builtin_sherpa" ? "builtin_sherpa" : null;
  if (!engine) return null;
  return {
    ready: raw.ready,
    engine,
    model_installed: raw.model_installed === true,
    listening: raw.listening,
    ...(typeof raw.model_name === "string" ? { model_name: raw.model_name } : {}),
    ...(typeof raw.error === "string" ? { error: raw.error } : {}),
  };
}

export function parseVoiceStartResponse(raw: unknown): VoiceStartResponse | null {
  if (!isRecord(raw)) return null;
  if (typeof raw.session_id !== "string" || typeof raw.listening !== "boolean") return null;
  const engine = raw.engine === "os_native" ? "os_native" : "builtin_sherpa";
  return {
    session_id: raw.session_id,
    listening: raw.listening,
    engine,
    ready: raw.ready !== false,
    error: typeof raw.error === "string" ? raw.error : null,
  };
}

export function parseVoiceStopResponse(raw: unknown): VoiceStopResponse | null {
  if (!isRecord(raw)) return null;
  if (typeof raw.stopped !== "boolean") return null;
  return {
    stopped: raw.stopped,
    session_id: typeof raw.session_id === "string" ? raw.session_id : null,
    last_transcript: typeof raw.last_transcript === "string" ? raw.last_transcript : null,
    routed_turn_id: typeof raw.routed_turn_id === "string" ? raw.routed_turn_id : null,
    ...(typeof raw.routed_prompt === "string" ? { routed_prompt: raw.routed_prompt } : {}),
    ...(typeof raw.utterance_seq === "number" ? { utterance_seq: raw.utterance_seq } : {}),
  };
}

export function parseTranscriptEvent(
  raw: unknown,
  source?: "native" | "http",
): VoiceTranscriptEvent | null {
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
    ...(source ? { source } : {}),
  };
}

/** Returns whether the Tauri desktop IPC bridge is present on `window`. */
export function isNativeVoiceBridgeAvailable(): boolean {
  return typeof getBridge()?.invoke === "function";
}

async function invokeBridge(command: string, args?: Record<string, unknown>): Promise<unknown> {
  const internals = getBridge();
  if (typeof internals?.invoke !== "function") return null;
  return Promise.resolve(internals.invoke.call(internals, command, args));
}

export async function invokeNativeVoiceStatus(): Promise<VoiceStatus | null> {
  return parseVoiceStatus(await invokeBridge("voice_status"));
}

export async function invokeNativeVoiceStart(req: VoiceStartRequest, startupId?: number): Promise<VoiceStartResponse | null> {
  return parseVoiceStartResponse(await invokeBridge("voice_start", { options: startupId ? { ...req, startup_id: startupId } : req }));
}

export interface DesktopLiveCaptureOptions {
  sessionId: string;
  provider: LiveTalkerProvider;
  engine?: VoiceEngineKind | null;
  locale?: string | null;
  turnEndSilenceMs?: number | null;
}

/** Returns whether in-app Tauri desktop live mic/ASR capture commands are available. */
export function isDesktopLiveCaptureAvailable(): boolean {
  return isNativeVoiceBridgeAvailable();
}

/** Starts in-app desktop live mic/ASR capture (no-op returning `false` in browser-only mode). */
export async function startDesktopLiveCapture(opts: DesktopLiveCaptureOptions): Promise<boolean> {
  if (!isDesktopLiveCaptureAvailable()) return false;
  await invokeBridge("voice_live_capture_start", {
    options: {
      session_id: opts.sessionId,
      provider: opts.provider,
      ...(opts.engine ? { engine: opts.engine } : {}),
      ...(opts.locale ? { locale: opts.locale } : {}),
      ...(typeof opts.turnEndSilenceMs === "number" ? { turn_end_silence_ms: opts.turnEndSilenceMs } : {}),
    },
  });
  return true;
}

/** Syncs the desktop live mic mute gate (no-op returning `false` in browser-only mode). */
export async function setDesktopLiveCaptureMuted(muted: boolean): Promise<boolean> {
  if (!isDesktopLiveCaptureAvailable()) return false;
  await invokeBridge("voice_live_capture_set_muted", { muted });
  return true;
}

/** Syncs assistant speaking state for AEC barge-in gating (no-op in browser-only mode). */
export async function setDesktopLiveCaptureSpeaking(speaking: boolean): Promise<boolean> {
  if (!isDesktopLiveCaptureAvailable()) return false;
  await invokeBridge("voice_live_capture_set_speaking", { speaking });
  return true;
}

/** Stops desktop live mic capture and releases `AudioOwner::LiveVoice` (no-op in browser mode). */
export async function stopDesktopLiveCapture(): Promise<boolean> {
  if (!isDesktopLiveCaptureAvailable()) return false;
  await invokeBridge("voice_live_capture_stop");
  return true;
}

export async function invokeNativeVoiceStop(cancel: boolean, startupId?: number): Promise<VoiceStopResponse | null> {
  return parseVoiceStopResponse(await invokeBridge(cancel ? "voice_cancel" : "voice_stop", cancel && startupId ? { startupId } : undefined));
}

/** Configures the native desktop global voice hotkey (returns true if registered; false outside Tauri). */
export async function configureNativeVoiceHotkey(
  hotkey: string,
  pushToTalk = false,
): Promise<boolean> {
  if (!isNativeVoiceBridgeAvailable()) return false;
  try {
    const raw = await invokeBridge("voice_configure_hotkey", { hotkey, pushToTalk });
    return isRecord(raw) && raw.registered === true;
  } catch {
    // Non-fatal: in-app keyboard shortcut remains active.
    return false;
  }
}

function subscribeNativeEvent(
  eventName: string,
  onPayload: (payload: unknown) => void,
): () => void {
  const internals = getBridge();
  const invoke = internals?.invoke;
  const transform = internals?.transformCallback;
  if (typeof invoke !== "function" || typeof transform !== "function") {
    return () => undefined;
  }

  let disposed = false;
  let unregistered = false;
  let resolvedEventId: number | null = null;

  const callbackId = transform.call(internals, (message) => {
    if (disposed) return;
    onPayload(unwrapEventPayload(message));
  });

  const unregisterCallback = internals?.unregisterCallback;
  const unregister = () => {
    if (unregistered) return;
    unregistered = true;
    if (typeof unregisterCallback === "function") {
      try {
        unregisterCallback.call(internals, callbackId);
      } catch {
        // Ignore bridge cleanup failures after teardown.
      }
    }
  };

  const detach = (eventId: number) => {
    unregister();
    void Promise.resolve(
      invoke.call(internals, "plugin:event|unlisten", { event: eventName, eventId }),
    ).catch(() => undefined);
  };

  void Promise.resolve(
    invoke.call(internals, "plugin:event|listen", {
      event: eventName,
      target: { kind: "Any" },
      handler: callbackId,
    }),
  )
    .then((result) => {
      const eventId = typeof result === "number" ? result : callbackId;
      if (disposed) detach(eventId);
      else resolvedEventId = eventId;
    })
    .catch(() => unregister());

  return () => {
    if (disposed) return;
    disposed = true;
    if (resolvedEventId !== null) detach(resolvedEventId);
    else unregister();
  };
}

/**
 * Subscribes to `"orbyn://voice-hotkey"` Tauri events via `__TAURI_INTERNALS__`.
 * Safely no-ops when running in browser or Vitest.
 */
export function subscribeNativeVoiceHotkey(
  handler: (action: VoiceHotkeyAction) => void,
): () => void {
  return subscribeNativeEvent(VOICE_HOTKEY_EVENT, (payload) => {
    if (!isRecord(payload)) return;
    const action = payload.action;
    if (action === "toggle" || action === "press" || action === "release") {
      handler(action);
    }
  });
}

/**
 * Subscribes to `"orbyn://voice-transcript"` Tauri events via `__TAURI_INTERNALS__`
 * without importing `@tauri-apps/*`. Safely no-ops when running in browser or Vitest.
 */
export function subscribeNativeVoiceTranscripts(
  handler: (event: VoiceTranscriptEvent) => void,
): () => void {
  return subscribeNativeEvent(VOICE_TRANSCRIPT_EVENT, (payload) => {
    const parsed = parseTranscriptEvent(payload, "native");
    if (parsed) handler(parsed);
  });
}
