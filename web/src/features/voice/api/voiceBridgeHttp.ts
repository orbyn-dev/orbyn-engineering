import { ApiFailure, api } from "../../../api/client";
import { followTopic } from "../../../api/streamHub";
import type {
  ComputerUseConfig, VoiceConfig, VoiceEngineKind, VoiceInputMode,
  VoiceStartRequest, VoiceStartResponse, VoiceStatus, VoiceStopResponse, VoiceTranscriptEvent,
} from "../../../api/types";
import { toFailure } from "../../../lib/useAsync";
import { DRAFT_KEY } from "../../../product/state/draftStore";
import { parseRoute } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { isRecord, parseTranscriptEvent, parseVoiceStatus } from "./voiceBridgeDesktop";
import { DEFAULT_VOICE_HOTKEY } from "./voiceHotkey";

export interface VoiceActiveWindow {
  active_app_id?: string;
  active_window_id?: string;
  app_name?: string;
  window_title?: string;
}

export interface VoiceBootstrapSnapshot {
  loaded: boolean;
  voiceConfigLoaded: boolean;
  chiefChat?: boolean;
  voiceEnabled: boolean;
  floatingPillEnabled: boolean;
  hotkey: string;
  voiceMode: VoiceInputMode;
  voiceEngine: VoiceEngineKind | null;
  voiceLocale: string | null;
  turnEndSilenceMs: number | null;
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

const DRAFT_ROUTES = new Set(["new", "project", "home", "welcome"]);

export function isTransportFailure(error: unknown): boolean {
  if (error instanceof DOMException && error.name === "AbortError") return false;
  if (error instanceof ApiFailure) return error.status === 0;
  if (error instanceof Error && error.name === "HttpError") return false;
  if (isRecord(error) && typeof error.status === "number" && error.status > 0) return false;
  return true;
}

/** Formats an unknown HTTP or desktop bridge error into a user-facing message. */
export function toVoiceErrorMessage(error: unknown): string {
  if (error instanceof Error && error.message.trim()) return error.message.trim();
  if (typeof error === "string" && error.trim()) return error.trim();
  return toFailure(error).message;
}

/** Builds a clean `VoiceStartRequest` payload forwarding only defined fields, including `manual_stop`. */
export function buildVoiceStartPayload(req: VoiceStartRequest = {}): VoiceStartRequest {
  return {
    ...(req.engine !== undefined ? { engine: req.engine } : {}),
    ...(req.locale !== undefined ? { locale: req.locale } : {}),
    ...(req.thread_id !== undefined ? { thread_id: req.thread_id } : {}),
    ...(req.continuous !== undefined ? { continuous: req.continuous } : {}),
    ...(req.manual_stop !== undefined ? { manual_stop: req.manual_stop } : {}),
    ...(req.turn_end_silence_ms !== undefined ? { turn_end_silence_ms: req.turn_end_silence_ms } : {}),
    ...(req.include_active_window !== undefined ? { include_active_window: req.include_active_window } : {}),
    ...(req.active_app_id !== undefined ? { active_app_id: req.active_app_id } : {}),
    ...(req.active_window_id !== undefined ? { active_window_id: req.active_window_id } : {}),
    ...(req.app_name !== undefined ? { app_name: req.app_name } : {}),
    ...(req.window_title !== undefined ? { window_title: req.window_title } : {}),
  };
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

export function startHttpVoiceSession(req: VoiceStartRequest = {}): Promise<VoiceStartResponse> {
  return api.voiceStart(buildVoiceStartPayload(req));
}

export function stopHttpVoiceSession(cancel: boolean, sessionId?: string): Promise<VoiceStopResponse> {
  return api.voiceStop(sessionId === undefined ? { cancel } : { cancel, session_id: sessionId });
}

/** Subscribes to the shared window voice topic with fallback to the standalone SSE route. */
export function subscribeHttpVoiceEvents(callbacks: VoiceStreamCallbacks): () => void {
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
  return () => {
    stopped = true;
    stopStream();
    stopLegacy?.();
  };
}

export async function loadVoiceBootstrapSnapshotWithStatus(
  readStatus: (signal?: AbortSignal) => Promise<VoiceStatus>,
  signal?: AbortSignal,
): Promise<VoiceBootstrapSnapshot> {
  const unavailable = () => Promise.reject(new Error("unavailable"));
  const [overviewResult, statusResult] = await Promise.allSettled([
    typeof api.pluginsOverview === "function" ? api.pluginsOverview(signal) : unavailable(),
    readStatus(signal),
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
      typeof api.voiceConfig === "function" ? api.voiceConfig(signal) : unavailable(),
      typeof api.computerConfig === "function" ? api.computerConfig(signal) : unavailable(),
    ]);
    if (voiceCfgResult.status === "fulfilled") { voiceConfig = voiceCfgResult.value; loaded = true; }
    if (computerCfgResult.status === "fulfilled") { computerConfig = computerCfgResult.value; loaded = true; }
  }

  const status = statusResult.status === "fulfilled" ? statusResult.value : null;
  if (status) loaded = true;

  const voiceMode: VoiceInputMode =
    voiceConfig?.mode === "push_to_talk" || voiceConfig?.mode === "continuous"
      ? voiceConfig.mode
      : "dictation";

  return {
    loaded,
    voiceConfigLoaded: voiceConfig !== null,
    chiefChat: voiceConfig?.routing_mode === "chief_chat",
    voiceEnabled: voiceConfig ? voiceConfig.enabled : false,
    floatingPillEnabled: voiceConfig ? voiceConfig.floating_pill : false,
    hotkey: voiceConfig?.hotkey?.trim() || DEFAULT_VOICE_HOTKEY,
    voiceMode,
    voiceEngine: voiceConfig?.engine ?? null,
    voiceLocale: voiceConfig?.locale?.trim() || null,
    turnEndSilenceMs: typeof voiceConfig?.turn_end_silence_ms === "number" ? voiceConfig.turn_end_silence_ms : null,
    ttsReplies: voiceConfig ? voiceConfig.tts_replies : false,
    computerUseEnabled: computerConfig ? computerConfig.enabled : false,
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
    if (DRAFT_ROUTES.has(route.name)) return null;
  }

  return useUi.getState().lastThreadId?.trim() || null;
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
  if (!trimmed) return { delivered: false, mode: "none", threadId: null };

  const targetThreadId = resolveTargetThreadId(options?.threadId);
  if (targetThreadId) {
    await api.startRun(targetThreadId, trimmed, []);
    return { delivered: true, mode: "run", threadId: targetThreadId };
  }

  options?.onTranscriptFinal?.(trimmed, null);
  const ui = useUi.getState();
  const existing = ui.drafts[DRAFT_KEY] ?? "";
  ui.setDraft(DRAFT_KEY, existing.trim() ? `${existing.trimEnd()} ${trimmed}` : trimmed);
  return { delivered: true, mode: options?.onTranscriptFinal ? "callback" : "draft", threadId: null };
}
