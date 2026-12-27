import { api } from "../../../api/client";
import type {
  VoiceStartRequest,
  VoiceStartResponse,
  VoiceStatus,
  VoiceStopResponse,
} from "../../../api/types";
import { isMacClient } from "../../../lib/platform";
import {
  VOICE_HOTKEY_EVENT,
  VOICE_TRANSCRIPT_EVENT,
  configureNativeVoiceHotkey,
  invokeNativeVoiceStart,
  invokeNativeVoiceStatus,
  invokeNativeVoiceStop,
  isNativeVoiceBridgeAvailable,
  subscribeNativeVoiceHotkey,
  subscribeNativeVoiceTranscripts,
  type VoiceHotkeyAction,
} from "./voiceBridgeDesktop";
import {
  buildVoiceStartPayload,
  deliverVoiceTranscript,
  isTransportFailure,
  loadVoiceBootstrapSnapshotWithStatus,
  resolveTargetThreadId,
  startHttpVoiceSession,
  stopHttpVoiceSession,
  stopVoiceTts,
  subscribeHttpVoiceEvents,
  toVoiceErrorMessage,
  type VoiceActiveWindow,
  type VoiceBootstrapSnapshot,
  type VoiceStreamCallbacks,
  type VoiceTranscriptDeliverResult,
} from "./voiceBridgeHttp";
import { DEFAULT_VOICE_HOTKEY } from "./voiceHotkey";

export {
  DEFAULT_VOICE_HOTKEY,
  VOICE_HOTKEY_EVENT,
  VOICE_TRANSCRIPT_EVENT,
  configureNativeVoiceHotkey,
  deliverVoiceTranscript,
  isNativeVoiceBridgeAvailable,
  resolveTargetThreadId,
  stopVoiceTts,
  subscribeNativeVoiceHotkey,
  subscribeNativeVoiceTranscripts,
  toVoiceErrorMessage,
  type VoiceActiveWindow,
  type VoiceBootstrapSnapshot,
  type VoiceHotkeyAction,
  type VoiceStreamCallbacks,
  type VoiceTranscriptDeliverResult,
};

export type VoiceCaptureOwner = "http" | "native" | null;

let activeCaptureOwner: VoiceCaptureOwner = null;
let activeStartupId: number | undefined;
let lastStartupId = 0;

function nextStartupId(): number {
  const key = "orbyn.voice.lastStartupId";
  try {
    const saved = Number(sessionStorage.getItem(key));
    if (Number.isSafeInteger(saved) && saved < Number.MAX_SAFE_INTEGER) lastStartupId = Math.max(saved, lastStartupId);
  } catch { /* Storage may be disabled. */ }
  lastStartupId = Math.max(lastStartupId + 1, Date.now() * 1000);
  try { sessionStorage.setItem(key, String(lastStartupId)); } catch { /* Keep the in-memory sequence. */ }
  return lastStartupId;
}

type ManualStart = { id: number; cancel?: Promise<VoiceStopResponse | null> };
let manualStart: ManualStart | null = null;

// Only native startup has a request ID. An HTTP stop before Start succeeds
// could cancel a different tab's capture, so let stopListening await Start.
export function cancelManualStart(): void {
  if (!manualStart) return;
  manualStart.cancel ??= invokeNativeVoiceStop(true, manualStart.id).catch(() => null);
}

/** Resets module-level voice bridge capture ownership state (used on store reset/tests). */
export function resetVoiceBridgeState(): void {
  manualStart = null;
  activeStartupId = undefined;
  activeCaptureOwner = null;
}

/** Matches a keyboard event against a user-configured Streaming Voice hotkey string. */
export function matchesVoiceHotkey(event: KeyboardEvent, hotkey: string): boolean {
  const parts = hotkey
    .split("+")
    .map((part) => part.trim().toLowerCase())
    .filter(Boolean);
  if (parts.length === 0) return false;

  const isMac = typeof navigator !== "undefined" && isMacClient();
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

/** Reads voice readiness, preferring Tauri `voice_status` when the desktop bridge is available. */
export async function readVoiceStatus(signal?: AbortSignal): Promise<VoiceStatus> {
  if (isNativeVoiceBridgeAvailable()) {
    try {
      const parsed = await invokeNativeVoiceStatus();
      if (parsed) return parsed;
    } catch {
      // Fall back to HTTP when native voice_status fails.
    }
  }
  return api.voiceStatus(signal);
}

/** Starts Streaming Voice capture, using Tauri `voice_start` exclusively on desktop so TCC & SFSpeechRecognizer stay in-app. */
export async function startVoiceSession(req: VoiceStartRequest = {}): Promise<VoiceStartResponse> {
  const payload = buildVoiceStartPayload(req);
  const native = isNativeVoiceBridgeAvailable();
  const start: ManualStart | null = payload.manual_stop && native ? { id: nextStartupId() } : null;
  manualStart = start;
  let response: VoiceStartResponse | null;
  let cancelled: VoiceStopResponse | null = null;
  try {
    response = native ? await invokeNativeVoiceStart(payload, start?.id) : await startHttpVoiceSession(payload);
  } finally {
    if (manualStart === start) manualStart = null;
    if (start?.cancel) cancelled = await start.cancel;
  }
  if (!response) throw new Error("Desktop voice bridge returned an invalid start response.");
  if (cancelled?.stopped && cancelled.session_id && cancelled.session_id === response.session_id) {
    activeCaptureOwner = null;
    activeStartupId = undefined;
    return { ...response, listening: false };
  }
  activeStartupId = response.listening ? start?.id : undefined;
  activeCaptureOwner = response.listening ? (native ? "native" : "http") : null;
  if (native && response.listening) void stopVoiceTts();
  return response;
}

/** Stops or cancels Streaming Voice capture on whichever owner (`native` or `http`) started it. */
export async function stopVoiceSession(opts?: { cancel?: boolean }): Promise<VoiceStopResponse> {
  const cancel = opts?.cancel === true;
  const owner = activeCaptureOwner;

  if (owner === "native" || (owner === null && isNativeVoiceBridgeAvailable())) {
    try {
      const parsed = await invokeNativeVoiceStop(cancel, owner === "native" ? activeStartupId : undefined);
      if (parsed) {
        activeStartupId = undefined;
        activeCaptureOwner = null;
        return parsed;
      }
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
    const response = await stopHttpVoiceSession(cancel);
    activeCaptureOwner = null;
    return response;
  } catch (error) {
    // A failed HTTP stop does not transfer ownership to the desktop bridge.
    if (owner === "http") throw error;
    if (isTransportFailure(error) && isNativeVoiceBridgeAvailable()) {
      try {
        const parsed = await invokeNativeVoiceStop(cancel);
        if (parsed) return parsed;
      } catch {
        // Surface the primary voiceStop error below when native fallback also fails.
      }
    }
    throw error;
  }
}

/** Share the window stream, keeping the standalone route for services without the voice topic. */
export function subscribeVoiceEvents(callbacks: VoiceStreamCallbacks): () => void {
  const stopHttp = subscribeHttpVoiceEvents(callbacks);
  const stopNative = subscribeNativeVoiceTranscripts((event) => {
    callbacks.onTranscript?.(event);
  });
  return () => {
    stopHttp();
    stopNative();
  };
}

/**
 * Loads plugin overview, voice config/status, and Computer Use flag without throwing
 * when unauthenticated or offline.
 */
export function loadVoiceBootstrapSnapshot(
  signal?: AbortSignal,
): Promise<VoiceBootstrapSnapshot> {
  return loadVoiceBootstrapSnapshotWithStatus(readVoiceStatus, signal);
}
