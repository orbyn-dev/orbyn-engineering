import type { VoiceEngineKind, VoiceInputMode, VoiceStatus, VoiceStopResponse, VoiceTranscriptEvent } from "../../../api/types";
import type { BotState } from "../../crew";
import { DEFAULT_VOICE_HOTKEY, type VoiceActiveWindow } from "../api/voiceBridge";

export type VoicePhase = "idle" | "listening" | "thinking" | "speaking" | "operating";

export type TranscriptFinalCallback = (text: string, threadId: string | null) => void;

export interface VoiceState {
  voiceEnabled: boolean;
  floatingPillEnabled: boolean;
  hotkey: string;
  voiceMode: VoiceInputMode;
  sessionContinuous: boolean;
  voiceEngine: VoiceEngineKind | null;
  voiceLocale: string | null;
  turnEndSilenceMs: number | null;
  ttsReplies: boolean;
  computerUseEnabled: boolean;
  pillOpen: boolean;
  phase: VoicePhase;
  paused: boolean;
  vadActive: boolean;
  partialText: string;
  finalText: string;
  finalUtteranceSeq: number | null;
  activeSessionId: string | null;
  routedByServerSessionId: string | null;
  includeActiveWindow: boolean;
  includeActiveWindowDefault: boolean | null;
  activeWindow: VoiceActiveWindow | null;
  activeThreadId: string | null;
  error: string | null;
  modelReady: boolean;
  autoDeliver: boolean;
  onTranscriptFinal: TranscriptFinalCallback | null;

  bootstrap(threadId?: string): Promise<void>;
  subscribeStream(): () => void;
  startListening(
    threadId?: string | null,
    opts?: { autoDeliver?: boolean; manualStop?: boolean },
  ): Promise<boolean>;
  stopListening(opts?: {
    send?: boolean;
    cancel?: boolean;
    pause?: boolean;
    onDraftFinal?: (text: string) => void;
    onTranscriptFinal?: TranscriptFinalCallback;
  }): Promise<boolean>;
  toggleRecording(threadId?: string): Promise<boolean>;
  togglePill(threadId?: string): Promise<boolean>;
  pause(): Promise<void>;
  closePill(): Promise<void>;
  dismissTray(): Promise<void>;
  toggleIncludeActiveWindow(): void;
  setActiveWindow(activeWindow: VoiceActiveWindow | null): void;
  setActiveThreadId(threadId: string | null): void;
  setPhase(phase: VoicePhase): void;
  setError(error: string | null): void;
  setOnTranscriptFinal(callback: TranscriptFinalCallback | null): void;
  isTtsSuppressed(): boolean;
  handleTranscriptEvent(event: VoiceTranscriptEvent): void;
  handleStatusEvent(status: VoiceStatus): void;
  reset(): void;
}

export const INITIAL_VOICE_DATA = {
  voiceEnabled: false,
  floatingPillEnabled: true,
  hotkey: DEFAULT_VOICE_HOTKEY,
  voiceMode: "dictation" as VoiceInputMode,
  sessionContinuous: false,
  voiceEngine: null as VoiceEngineKind | null,
  voiceLocale: null as string | null,
  turnEndSilenceMs: null as number | null,
  ttsReplies: false,
  computerUseEnabled: false,
  pillOpen: false,
  phase: "idle" as VoicePhase,
  paused: false,
  vadActive: false,
  partialText: "",
  finalText: "",
  finalUtteranceSeq: null as number | null,
  activeSessionId: null as string | null,
  routedByServerSessionId: null as string | null,
  includeActiveWindow: false,
  includeActiveWindowDefault: null,
  activeWindow: null as VoiceActiveWindow | null,
  activeThreadId: null as string | null,
  error: null as string | null,
  modelReady: false,
  autoDeliver: true,
  onTranscriptFinal: null as TranscriptFinalCallback | null,
};

export const DISABLED_VOICE_RESET = {
  includeActiveWindow: false,
  includeActiveWindowDefault: null,
  activeWindow: null,
  phase: "idle" as VoicePhase,
  paused: false,
  pillOpen: false,
  vadActive: false,
  partialText: "",
  finalText: "",
  finalUtteranceSeq: null as number | null,
  activeSessionId: null as string | null,
  routedByServerSessionId: null as string | null,
  sessionContinuous: false,
  autoDeliver: true,
};

/** Maps a voice lifecycle phase + VAD activity to the Chief of Staff BotFace state. */
export function botStateForVoicePhase(phase: VoicePhase, vadActive = false): BotState {
  switch (phase) {
    case "idle":
      return "idle";
    case "listening":
      return vadActive ? "working" : "waiting";
    case "thinking":
      return "thinking";
    case "speaking":
    case "operating":
      return "working";
  }
}

/** A manual capture has one utterance. Stop and the stream can report the same final. */
export function draftFinal(stopped: VoiceStopResponse, latest: VoiceState, before: VoiceState): string {
  const sameSession = !stopped.session_id || stopped.session_id === before.activeSessionId;
  const sameUtterance = stopped.utterance_seq == null || latest.finalUtteranceSeq == null ||
    stopped.utterance_seq === latest.finalUtteranceSeq;
  const correction = sameSession && sameUtterance ? stopped.last_transcript?.trim() : "";
  return correction || latest.finalText.trim();
}

export function sessionMatchesEvent(state: VoiceState, event: VoiceTranscriptEvent): boolean {
  // A stopped capture cannot own further speech while its send is pending.
  if (!state.activeSessionId && state.phase === "thinking") return false;
  const incomingSessionId = event.session_id.trim();
  if (!state.autoDeliver && !state.activeSessionId && incomingSessionId) return false;
  if (state.activeSessionId && incomingSessionId && incomingSessionId !== state.activeSessionId) {
    return false;
  }
  if (!state.activeSessionId && state.phase === "idle" && incomingSessionId) {
    return false;
  }
  return true;
}

export function reduceTranscriptEvent(
  state: VoiceState,
  event: VoiceTranscriptEvent,
  onServerRoutedSession: (sessionId: string) => void,
): VoiceState | Partial<VoiceState> {
  if (!sessionMatchesEvent(state, event)) {
    return state;
  }
  const incomingSessionId = event.session_id.trim();

  const rawError =
    (typeof event.error === "string" && event.error.trim()) ||
    (typeof event.route_error === "string" && event.route_error.trim()) ||
    "";
  const runtimeError = rawError.length > 0 ? rawError : null;

  const routedTurnId =
    typeof event.routed_turn_id === "string" ? event.routed_turn_id.trim() : "";
  const isServerRouted = event.is_final && routedTurnId.length > 0;
  const effectiveSessionId = incomingSessionId || state.activeSessionId || null;
  if (isServerRouted && effectiveSessionId) {
    onServerRoutedSession(effectiveSessionId);
  }

  if (!event.is_final) {
    if (runtimeError) {
      return {
        partialText: event.text || state.partialText,
        vadActive: false,
        error: runtimeError,
        phase: state.phase === "listening" ? "idle" : state.phase,
        activeSessionId: state.phase === "listening" ? null : state.activeSessionId,
        ...(state.phase === "listening" ? { sessionContinuous: false } : {}),
      };
    }
    return {
      partialText: event.text === "" ? state.partialText : event.text,
      vadActive: event.vad_active,
    };
  }

  const keepListening =
    state.sessionContinuous && !runtimeError && state.phase === "listening";

  return {
    finalUtteranceSeq: event.utterance_seq ?? null,
    finalText: runtimeError && !event.text ? state.finalText : event.text,
    partialText: "",
    vadActive: false,
    phase: keepListening ? "listening" : state.phase === "listening" ? "idle" : state.phase,
    ...(!keepListening ? { activeSessionId: null, sessionContinuous: false } : {}),
    ...(isServerRouted
      ? { routedByServerSessionId: effectiveSessionId ?? "__active__" }
      : {}),
    ...(runtimeError ? { error: runtimeError } : {}),
  };
}

export function reduceStatusEvent(
  state: VoiceState,
  status: VoiceStatus,
): Partial<VoiceState> {
  let nextPhase = state.phase;
  if (status.listening && state.phase === "idle" && !state.paused) {
    nextPhase = "listening";
  } else if (!status.listening && state.phase === "listening") {
    nextPhase = "idle";
  }
  return {
    modelReady: status.ready,
    error: status.error ?? null,
    phase: nextPhase,
    vadActive: nextPhase === "listening" ? state.vadActive : false,
    ...(nextPhase !== "listening" ? { sessionContinuous: false } : {}),
  };
}

// A refresh of unrelated settings must preserve the user's choice on the pill.
export function reduceWindowSharing(state: VoiceState, includeActiveWindowDefault: boolean) {
  return {
    includeActiveWindowDefault,
    includeActiveWindow: state.includeActiveWindowDefault === includeActiveWindowDefault
      ? state.includeActiveWindow
      : includeActiveWindowDefault,
  };
}
