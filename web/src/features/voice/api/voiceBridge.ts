import { bridge } from "../../../api/bridge";
import { ApiFailure, api } from "../../../api/client";
import { followTopic } from "../../../api/streamHub";
import type {
  ComputerUseConfig,
  VoiceConfig,
  VoiceInputMode,
  VoiceStartRequest,
  VoiceStartResponse,
  VoiceStatus,
  VoiceStopResponse,
  VoiceTranscriptEvent,
} from "../../../api/types";
import { toFailure } from "../../../lib/useAsync";
import { DRAFT_KEY } from "../../../product/state/draftStore";
import { parseRoute } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";

export const VOICE_TRANSCRIPT_EVENT = "orbyn://voice-transcript";
export const VOICE_HOTKEY_EVENT = "orbyn://voice-hotkey";
export const DEFAULT_VOICE_HOTKEY = "Option+Shift+Space";

export type VoiceHotkeyAction = "toggle" | "press" | "release";

export interface VoiceActiveWindow {
  active_app_id?: string;
  active_window_id?: string;
  app_name?: string;
  window_title?: string;
}

export interface VoiceBootstrapSnapshot {
  loaded: boolean;
  voiceConfigLoaded: boolean;
  voiceEnabled: boolean;
  floatingPillEnabled: boolean;
  hotkey: string;
  voiceMode: VoiceInputMode;
  ttsReplies: boolean;
  computerUseEnabled: boolean;
  includeActiveWindowDefault: boolean;
  modelReady: boolean;
  status: VoiceStatus | null;
}

export interface VoiceStreamCallbacks {
  onStatus?: (status: VoiceStatus) => void;
  onTranscript?: (event: VoiceTranscriptEvent) => void;
  onError?: (error: unknown) => void;
  onClose?: () => void;
}

export interface VoiceTranscriptDeliverResult {
  delivered: boolean;
  mode: "run" | "draft" | "callback" | "none";
  threadId: string | null;
}

type TauriEventBridge = {
  invoke?: (command: string, args?: Record<string, unknown>) => unknown;
  transformCallback?: (callback: (event: unknown) => void, once?: boolean) => number;
  unregisterCallback?: (id: number) => void;
};

export type VoiceCaptureOwner = "http" | "native" | null;

let activeCaptureOwner: VoiceCaptureOwner = null;

/** Resets module-level voice bridge capture ownership state (used on store reset/tests). */
export function resetVoiceBridgeState(): void {
  activeCaptureOwner = null;
}

/** Matches a keyboard event against a user-configured Streaming Voice hotkey string. */
export function matchesVoiceHotkey(event: KeyboardEvent, hotkey: string): boolean {
  const parts = hotkey
    .split("+")
    .map((part) => part.trim().toLowerCase())
    .filter(Boolean);
  if (parts.length === 0) return false;

  const isMac = typeof navigator !== "undefined" && /mac/i.test(navigator.platform);
  let needAlt = false;
  let needMeta = false;
  let needCtrl = false;
  let needShift = false;
  let keyPart: string | null = null;

  for (const part of parts) {
    if (part === "option" || part === "alt") {
      needAlt = true;
    } else if (part === "cmd" || part === "command" || part === "meta" || part === "super") {
      needMeta = true;
    } else if (part === "ctrl" || part === "control") {
      needCtrl = true;
    } else if (part === "shift") {
      needShift = true;
    } else if (part === "mod") {
      if (isMac) needMeta = true;
      else needCtrl = true;
    } else if (!keyPart) {
      keyPart = part;
    }
  }

  if (!keyPart) return false;
  if (event.altKey !== needAlt) return false;
  if (event.metaKey !== needMeta) return false;
  if (event.ctrlKey !== needCtrl) return false;
  if (event.shiftKey !== needShift) return false;

  if (keyPart === "space") {
    return event.code === "Space" || event.key === " ";
  }
  if (keyPart === "esc" || keyPart === "escape") {
    return event.key === "Escape" || event.code === "Escape";
  }
  if (/^[a-z]$/.test(keyPart)) {
    return event.key.toLowerCase() === keyPart || event.code.toLowerCase() === `key${keyPart}`;
  }
  if (/^[0-9]$/.test(keyPart)) {
    return event.key === keyPart || event.code.toLowerCase() === `digit${keyPart}`;
  }
  return event.key.toLowerCase() === keyPart || event.code.toLowerCase() === keyPart;
}

function isTransportFailure(error: unknown): boolean {
  if (error instanceof DOMException && error.name === "AbortError") return false;
  if (error instanceof ApiFailure) return error.status === 0;
  if (error instanceof Error && error.name === "HttpError") return false;
  if (
    typeof error === "object" &&
    error !== null &&
    "status" in error &&
    typeof (error as { status: unknown }).status === "number" &&
    (error as { status: number }).status > 0
  ) {
    return false;
  }
  return true;
}

function isRecord(value: unknown): value is Record<string, unknown> {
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

function parseVoiceStatus(raw: unknown): VoiceStatus | null {
  if (!isRecord(raw)) return null;
  if (typeof raw.ready !== "boolean" || typeof raw.listening !== "boolean") return null;
  const engine = raw.engine === "os_native" ? "os_native" : raw.engine === "builtin_sherpa" ? "builtin_sherpa" : null;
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

function parseVoiceStartResponse(raw: unknown): VoiceStartResponse | null {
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

function parseVoiceStopResponse(raw: unknown): VoiceStopResponse | null {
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

function parseTranscriptEvent(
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

/** Formats an unknown HTTP or desktop bridge error into a user-facing message. */
export function toVoiceErrorMessage(error: unknown): string {
  if (error instanceof Error && error.message.trim()) return error.message.trim();
  if (typeof error === "string" && error.trim()) return error.trim();
  return toFailure(error).message;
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

/** Reads voice readiness, preferring Tauri `voice_status` when the desktop bridge is available. */
export async function readVoiceStatus(signal?: AbortSignal): Promise<VoiceStatus> {
  if (isNativeVoiceBridgeAvailable()) {
    try {
      const parsed = parseVoiceStatus(await invokeBridge("voice_status"));
      if (parsed) return parsed;
    } catch {
      // Fall back to HTTP when native voice_status fails.
    }
  }
  return api.voiceStatus(signal);
}

/** Stops active `orbynd` TTS playback, or syncs runtime mute when `muted` is provided. */
export async function stopVoiceTts(muted?: boolean): Promise<void> {
  if (typeof api.voiceStopTts !== "function") return;
  try {
    await (muted !== undefined ? api.voiceStopTts({ muted }) : api.voiceStopTts());
  } catch {
    // Non-fatal: TTS might not be speaking or service might be offline.
  }
}

/** Starts Streaming Voice capture, using Tauri `voice_start` exclusively on desktop so TCC & SFSpeechRecognizer stay in-app. */
export async function startVoiceSession(req: VoiceStartRequest = {}): Promise<VoiceStartResponse> {
  if (isNativeVoiceBridgeAvailable()) {
    const parsed = parseVoiceStartResponse(
      await invokeBridge("voice_start", { options: req }),
    );
    if (!parsed) {
      throw new Error("Desktop voice bridge returned an invalid start response.");
    }
    activeCaptureOwner = parsed.listening ? "native" : null;
    if (parsed.listening) {
      void stopVoiceTts();
    }
    return parsed;
  }
  const response = await api.voiceStart(req);
  activeCaptureOwner = response.listening ? "http" : null;
  return response;
}

/** Stops or cancels Streaming Voice capture on whichever owner (`native` or `http`) started it. */
export async function stopVoiceSession(opts?: { cancel?: boolean }): Promise<VoiceStopResponse> {
  const cancel = opts?.cancel === true;
  const nativeCmd = cancel ? "voice_cancel" : "voice_stop";
  const owner = activeCaptureOwner;

  if (owner === "native" || (owner === null && isNativeVoiceBridgeAvailable())) {
    activeCaptureOwner = null;
    try {
      const parsed = parseVoiceStopResponse(await invokeBridge(nativeCmd));
      if (parsed) return parsed;
    } catch (error) {
      if (owner === "native") {
        throw error;
      }
      // Fall back to HTTP if ownership was unknown and native stop failed.
    }
    if (owner === "native") {
      throw new Error("Desktop voice bridge failed to stop capture.");
    }
  }

  try {
    const response = await api.voiceStop({ cancel });
    activeCaptureOwner = null;
    return response;
  } catch (error) {
    activeCaptureOwner = null;
    if (isTransportFailure(error) && isNativeVoiceBridgeAvailable()) {
      try {
        const parsed = parseVoiceStopResponse(await invokeBridge(nativeCmd));
        if (parsed) return parsed;
      } catch {
        // Surface the primary voiceStop error below when native fallback also fails.
      }
    }
    throw error;
  }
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
      invoke.call(internals, "plugin:event|unlisten", {
        event: eventName,
        eventId,
      }),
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

/** Share the window stream, keeping the standalone route for services without the voice topic. */
export function subscribeVoiceEvents(callbacks: VoiceStreamCallbacks): () => void {
  let stopped = false;
  let stopLegacy: (() => void) | undefined;
  const stopStream = followTopic(
    "voice",
    {
      status: () => undefined,
      frames: (frames) => {
        for (const frame of frames) {
          if (stopped) return;
          if (!isRecord(frame)) continue;
          if (frame.kind === "status") {
            const status = parseVoiceStatus(frame.event);
            if (status) callbacks.onStatus?.(status);
          } else if (frame.kind === "transcript") {
            const transcript = parseTranscriptEvent(frame.event, "http");
            if (transcript) callbacks.onTranscript?.(transcript);
          }
        }
      },
      fallbackOnLimit: false,
      unsupportedTopic: () => {
        if (!stopped) stopLegacy = api.subscribeVoiceStream(callbacks);
      },
      closed: (reason) => {
        if (!stopped) callbacks.onError?.(new Error(`Voice stream closed (${reason})`));
      },
    },
    () => api.subscribeVoiceStream(callbacks),
  );
  const stopNative = subscribeNativeVoiceTranscripts((event) => {
    callbacks.onTranscript?.(event);
  });
  return () => {
    stopped = true;
    stopStream();
    stopLegacy?.();
    stopNative();
  };
}

/**
 * Loads plugin overview, voice config/status, and Computer Use flag without throwing
 * when unauthenticated or offline.
 */
export async function loadVoiceBootstrapSnapshot(
  signal?: AbortSignal,
): Promise<VoiceBootstrapSnapshot> {
  const [overviewResult, statusResult] = await Promise.allSettled([
    typeof api.pluginsOverview === "function" ? api.pluginsOverview(signal) : Promise.reject(new Error("unavailable")),
    readVoiceStatus(signal),
  ]);

  let voiceConfig: VoiceConfig | null = null;
  let computerConfig: ComputerUseConfig | null = null;
  let loaded = false;

  if (overviewResult.status === "fulfilled") {
    voiceConfig = overviewResult.value.voice;
    computerConfig = overviewResult.value.computer_use;
    loaded = true;
  } else {
    const [voiceCfgResult, computerCfgResult] = await Promise.allSettled([
      typeof api.voiceConfig === "function" ? api.voiceConfig(signal) : Promise.reject(new Error("unavailable")),
      typeof api.computerConfig === "function" ? api.computerConfig(signal) : Promise.reject(new Error("unavailable")),
    ]);
    if (voiceCfgResult.status === "fulfilled") {
      voiceConfig = voiceCfgResult.value;
      loaded = true;
    }
    if (computerCfgResult.status === "fulfilled") {
      computerConfig = computerCfgResult.value;
      loaded = true;
    }
  }

  const status = statusResult.status === "fulfilled" ? statusResult.value : null;
  if (status) loaded = true;

  const voiceEnabled = voiceConfig ? voiceConfig.enabled : false;
  const computerUseEnabled = computerConfig ? computerConfig.enabled : false;
  const hotkey = voiceConfig?.hotkey?.trim() || DEFAULT_VOICE_HOTKEY;
  const voiceMode: VoiceInputMode =
    voiceConfig?.mode === "push_to_talk" || voiceConfig?.mode === "continuous"
      ? voiceConfig.mode
      : "dictation";

  return {
    loaded,
    voiceConfigLoaded: voiceConfig !== null,
    voiceEnabled,
    floatingPillEnabled: voiceConfig ? voiceConfig.floating_pill : false,
    hotkey,
    voiceMode,
    ttsReplies: voiceConfig ? voiceConfig.tts_replies : false,
    computerUseEnabled,
    includeActiveWindowDefault: voiceConfig?.include_active_window_default ?? false,
    modelReady: status ? status.ready : false,
    status,
  };
}

/**
 * Resolves the target thread for a voice turn: explicit thread ID, active thread route,
 * or last active thread (unless currently composing a new draft route).
 */
export function resolveTargetThreadId(explicitThreadId?: string | null): string | null {
  const trimmed = explicitThreadId?.trim();
  if (trimmed) return trimmed;

  if (typeof window !== "undefined") {
    const route = parseRoute(window.location.hash);
    if (route.name === "thread") return route.id;
    if (route.name === "trust" && route.threadId) return route.threadId;
    if (
      route.name === "new" ||
      route.name === "project" ||
      route.name === "home" ||
      route.name === "welcome"
    ) {
      return null;
    }
  }

  const lastThreadId = useUi.getState().lastThreadId?.trim();
  return lastThreadId || null;
}

/**
 * Delivers a finalized transcript to the active thread via `api.startRun`,
 * falling back to the Composer draft (and optional callback) when no thread is active.
 */
export async function deliverVoiceTranscript(
  text: string,
  options?: {
    threadId?: string | null;
    onTranscriptFinal?: ((text: string, threadId: string | null) => void) | null;
  },
): Promise<VoiceTranscriptDeliverResult> {
  const trimmed = text.trim();
  if (!trimmed) {
    return { delivered: false, mode: "none", threadId: null };
  }

  const targetThreadId = resolveTargetThreadId(options?.threadId);
  if (targetThreadId) {
    await api.startRun(targetThreadId, trimmed, []);
    return { delivered: true, mode: "run", threadId: targetThreadId };
  }

  options?.onTranscriptFinal?.(trimmed, null);
  const ui = useUi.getState();
  const existing = ui.drafts[DRAFT_KEY] ?? "";
  ui.setDraft(DRAFT_KEY, existing.trim() ? `${existing.trimEnd()} ${trimmed}` : trimmed);
  return {
    delivered: true,
    mode: options?.onTranscriptFinal ? "callback" : "draft",
    threadId: null,
  };
}
