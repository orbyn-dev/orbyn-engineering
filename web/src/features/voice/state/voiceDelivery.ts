import type {
  VoiceStartRequest,
  VoiceStopResponse,
  VoiceTranscriptEvent,
} from "../../../api/types";
import {
  deliverVoiceTranscript,
  isNativeVoiceBridgeAvailable,
  stopVoiceTts,
  toVoiceErrorMessage,
} from "../api/voiceBridge";
import type { VoiceState } from "./voiceReducers";

export function buildVoiceStartRequest(
  current: VoiceState,
  targetThreadId: string | null,
  opts?: { manualStop?: boolean },
): VoiceStartRequest {
  const allowWindow = current.includeActiveWindow;
  const manualStop = opts?.manualStop === true;
  const locale = current.voiceLocale?.trim();
  return {
    ...(targetThreadId ? { thread_id: targetThreadId } : {}),
    ...(current.voiceEngine ? { engine: current.voiceEngine } : {}),
    ...(locale && locale.toLowerCase() !== "auto" ? { locale } : {}),
    ...(typeof current.turnEndSilenceMs === "number"
      ? { turn_end_silence_ms: current.turnEndSilenceMs }
      : {}),
    ...(current.voiceMode === "continuous" && !manualStop ? { continuous: true } : {}),
    ...(manualStop ? { manual_stop: true } : {}),
    ...(allowWindow && (!current.activeWindow || isNativeVoiceBridgeAvailable())
      ? { include_active_window: true }
      : {}),
    ...(allowWindow && current.activeWindow ? current.activeWindow : {}),
  };
}

export function isServerRoutedStop(
  stopped: VoiceStopResponse,
  latest: VoiceState,
  sessionId: string | null,
): boolean {
  return (
    Boolean(stopped.routed_turn_id?.trim()) ||
    (latest.routedByServerSessionId !== null &&
      (latest.routedByServerSessionId === "__active__" ||
        !sessionId ||
        latest.routedByServerSessionId === sessionId))
  );
}

export class VoiceUtteranceTracker {
  private lastDispatchedSessionId: string | null = null;
  private readonly dispatchedUtterances = new Set<string>();
  private readonly lastSeenSeq = new Map<string, number>();

  clear(): void {
    this.lastDispatchedSessionId = null;
    this.dispatchedUtterances.clear();
    this.lastSeenSeq.clear();
  }

  clearLastSession(): void {
    this.lastDispatchedSessionId = null;
  }

  markDispatched(sessionId: string | null, utteranceSeq?: number | null): void {
    if (!sessionId) return;
    const seq = typeof utteranceSeq === "number" ? utteranceSeq : 0;
    this.dispatchedUtterances.add(`${sessionId}:${seq}`);
    this.lastSeenSeq.set(sessionId, seq);
    this.lastDispatchedSessionId = sessionId;
  }

  isAlreadyDispatched(sessionId: string | null, utteranceSeq?: number | null): boolean {
    if (!sessionId) return false;
    const resolvedSeq =
      typeof utteranceSeq === "number" ? utteranceSeq : (this.lastSeenSeq.get(sessionId) ?? 0);
    if (this.dispatchedUtterances.has(`${sessionId}:${resolvedSeq}`)) {
      return true;
    }
    return utteranceSeq == null && this.lastDispatchedSessionId === sessionId;
  }
}

export function sessionMatchesEvent(state: VoiceState, event: VoiceTranscriptEvent): boolean {
  const incomingSessionId = event.session_id.trim();
  if (state.activeSessionId && incomingSessionId && incomingSessionId !== state.activeSessionId) {
    return false;
  }
  if (!state.activeSessionId && state.phase === "idle" && incomingSessionId) {
    return false;
  }
  return true;
}

export function maybeStopTtsOnSpeechOnset(
  prev: VoiceState,
  event: VoiceTranscriptEvent,
  matches: boolean,
  speakerMuted = false,
): void {
  if (!matches) return;
  if (speakerMuted && prev.ttsReplies && (event.is_final || Boolean(event.routed_turn_id))) {
    void stopVoiceTts();
    return;
  }
  if (
    !prev.vadActive &&
    event.vad_active &&
    prev.voiceEnabled &&
    (prev.ttsReplies || event.source === "native")
  ) {
    void stopVoiceTts();
  }
}

export function extractStopTranscript(
  stopped: VoiceStopResponse,
  latest: VoiceState,
  before: VoiceState,
): string {
  if (typeof stopped.routed_prompt === "string" && stopped.routed_prompt.trim().length > 0) {
    return stopped.routed_prompt.trim();
  }
  // An explicit empty string from voice_stop (e.g. manual Stop during silence in continuous mode)
  // means no new speech was captured — do not fall back to a previously dispatched finalText.
  if (typeof stopped.last_transcript === "string") {
    const trimmed = stopped.last_transcript.trim();
    if (trimmed.length > 0 || stopped.stopped) {
      return trimmed;
    }
  }
  return (
    [latest.finalText, latest.partialText, before.finalText, before.partialText]
      .find((value) => typeof value === "string" && value.trim().length > 0)
      ?.trim() ?? ""
  );
}

export function maybeAutoDeliverNativeFinal(params: {
  prev: VoiceState;
  event: VoiceTranscriptEvent;
  matches: boolean;
  tracker: VoiceUtteranceTracker;
  getResetSeq: () => number;
  getState: () => VoiceState;
  setState: (patch: Partial<VoiceState>) => void;
}): void {
  const { prev, event, matches, tracker, getResetSeq, getState, setState } = params;
  if (!matches || !event.is_final || event.source !== "native") return;
  if (!prev.voiceEnabled || prev.paused || !prev.autoDeliver) return;

  const runtimeError =
    (typeof event.error === "string" && event.error.trim()) ||
    (typeof event.route_error === "string" && event.route_error.trim()) ||
    "";
  if (runtimeError || (typeof event.routed_turn_id === "string" && event.routed_turn_id.trim())) {
    return;
  }

  const deliveryText = (event.routed_prompt ?? event.text).trim();
  if (!deliveryText) return;

  const incomingSessionId = event.session_id.trim();
  const effectiveSessionId = incomingSessionId || prev.activeSessionId;
  const utteranceSeq = typeof event.utterance_seq === "number" ? event.utterance_seq : 0;
  if (tracker.isAlreadyDispatched(effectiveSessionId, utteranceSeq)) {
    return;
  }
  tracker.markDispatched(effectiveSessionId, utteranceSeq);

  const rSeq = getResetSeq();
  const isContinuous = prev.voiceMode === "continuous";

  if (!isContinuous) {
    setState({
      phase: "thinking",
      activeSessionId: null,
      error: null,
    });
  }

  void deliverVoiceTranscript(deliveryText, {
    threadId: prev.activeThreadId,
    onTranscriptFinal: prev.onTranscriptFinal,
  })
    .then(() => {
      if (rSeq !== getResetSeq() || !getState().voiceEnabled) return;
      if (isContinuous) {
        if (getState().finalText === event.text) {
          setState({ finalText: "" });
        }
      } else if (getState().phase === "thinking") {
        setState({
          phase: "idle",
          vadActive: false,
          activeSessionId: null,
          finalText: "",
        });
      }
    })
    .catch((deliveryFailure: unknown) => {
      if (rSeq !== getResetSeq() || !getState().voiceEnabled) return;
      setState({
        error: toVoiceErrorMessage(deliveryFailure),
        ...(!isContinuous
          ? { phase: "idle" as const, vadActive: false, activeSessionId: null }
          : {}),
      });
    });
}
