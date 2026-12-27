import { requireChiefChat } from "./chiefChat";
import type { VoiceTranscriptEvent } from "../../../api/types";
import { create } from "zustand";
import { canSendPersonKey } from "../../../api/personKey";
import {
  cancelManualStart,
  deliverVoiceTranscript,
  loadVoiceBootstrapSnapshot,
  resetVoiceBridgeState,
  resolveTargetThreadId,
  startVoiceSession,
  stopVoiceSession,
  stopVoiceTts,
  subscribeVoiceEvents,
  toVoiceErrorMessage,
} from "../api/voiceBridge";
import { useLiveVoiceUiStore } from "./liveVoiceUiStore";
import {
  VoiceUtteranceTracker,
  buildVoiceStartRequest,
  extractStopTranscript,
  isServerRoutedStop,
  maybeAutoDeliverNativeFinal,
  maybeStopTtsOnSpeechOnset,
} from "./voiceDelivery";
import {
  DISABLED_VOICE_RESET,
  INITIAL_VOICE_DATA,
  draftFinal,
  reduceStatusEvent,
  reduceTranscriptEvent,
  reduceWindowSharing,
  sessionMatchesEvent,
  type VoiceState,
} from "./voiceReducers";

export { botStateForVoicePhase, type TranscriptFinalCallback, type VoicePhase, type VoiceState } from "./voiceReducers";

const STREAM_RECONNECT_BASE_MS = 1000;
const STREAM_RECONNECT_MAX_MS = 15000;
const MAX_STREAM_RECONNECT_ATTEMPTS = 5;

let resetSeq = 0;
let bootstrapSeq = 0;
let startSeq = 0;
let stopSeq = 0;
let streamSubscribers = 0;
let stopStreamSubscription: (() => void) | null = null;
let streamReconnectTimer: ReturnType<typeof setTimeout> | null = null;
let streamReconnectAttempts = 0;
const utteranceTracker = new VoiceUtteranceTracker();
let inFlightStartPromise: Promise<boolean> | null = null;
let inFlightStartToken = 0;
let inFlightStopPromise: Promise<boolean> | null = null;
let inFlightStopToken = 0;
let stopAwaitingStart = false;
let stopIntent: "pause" | "discard" | null = null;

function clearStreamReconnectTimer(): void {
  if (streamReconnectTimer !== null) {
    clearTimeout(streamReconnectTimer);
    streamReconnectTimer = null;
  }
}

function closeActiveStream(): void {
  streamReconnectAttempts = 0;
  clearStreamReconnectTimer();
  if (stopStreamSubscription) {
    const stop = stopStreamSubscription;
    stopStreamSubscription = null;
    stop();
  }
}

function teardownStream(): void {
  streamSubscribers = 0;
  closeActiveStream();
}

// Starts and stops change this even before the microphone returns a session ID.
export const voiceCaptureRevision = (): number => startSeq;
export const voiceStopPending = (): boolean => inFlightStopPromise !== null;
let nativeHotkeyRegistered = false;
export const isNativeVoiceHotkeyRegistered = (): boolean => nativeHotkeyRegistered;
export const setNativeVoiceHotkeyRegistered = (next: boolean): void => { nativeHotkeyRegistered = next; };

export const useVoiceStore = create<VoiceState>((set, get) => {
  let heldSessionId: string | null = null;
  let earlyFinals: VoiceTranscriptEvent[] | null = null;
  let discardedSession: string | null | undefined;
  const dismissCapture = async (closePill: boolean) => {
    const rSeq = resetSeq;
    if (!inFlightStopPromise) startSeq += 1;
    const s = get();
    const stop = inFlightStartPromise || inFlightStopPromise || s.phase === "listening" || s.activeSessionId !== null
      ? s.stopListening({ send: false, cancel: true }) : null;
    const myStartSeq = startSeq;
    if ((stop && !(await stop)) || rSeq !== resetSeq || myStartSeq !== startSeq) return;
    set({ ...(closePill ? { pillOpen: false } : {}), phase: "idle", paused: false, vadActive: false,
      partialText: "", finalText: "", activeSessionId: null, sessionContinuous: false, error: null });
  };

  const scheduleReconnect = (rSeq: number) => {
    if (rSeq !== resetSeq || streamSubscribers <= 0 || stopStreamSubscription) return;
    if (streamReconnectTimer !== null) return;
    if (streamReconnectAttempts >= MAX_STREAM_RECONNECT_ATTEMPTS) return;
    const delay = Math.min(
      STREAM_RECONNECT_BASE_MS * 2 ** streamReconnectAttempts,
      STREAM_RECONNECT_MAX_MS,
    );
    streamReconnectAttempts += 1;
    streamReconnectTimer = setTimeout(() => {
      streamReconnectTimer = null;
      if (rSeq !== resetSeq || streamSubscribers <= 0 || stopStreamSubscription) return;
      ensureStream();
    }, delay);
  };

  const ensureStream = () => {
    if (stopStreamSubscription) return;
    clearStreamReconnectTimer();
    const rSeq = resetSeq;
    let sub: (() => void) | null = null;
    let cleaningUp = false;
    let closedSynchronously = false;

    const handleStreamClosed = (fromError: boolean) => {
      if (cleaningUp) return;
      cleaningUp = true;
      if (stopStreamSubscription === sub) {
        stopStreamSubscription = null;
      }
      if (sub) {
        sub();
      } else {
        closedSynchronously = true;
      }
      if (rSeq === resetSeq && streamSubscribers > 0) {
        if (!fromError) {
          streamReconnectAttempts = 0;
        }
        scheduleReconnect(rSeq);
      }
    };

    sub = subscribeVoiceEvents({
      onStatus: (status) => {
        streamReconnectAttempts = 0;
        get().handleStatusEvent(status);
      },
      onTranscript: (event) => {
        streamReconnectAttempts = 0;
        get().handleTranscriptEvent(event);
      },
      onError: () => {
        handleStreamClosed(true);
      },
      onClose: () => {
        handleStreamClosed(false);
      },
    });
    if (closedSynchronously) {
      sub();
    } else {
      stopStreamSubscription = sub;
    }
  };

  return {
    ...INITIAL_VOICE_DATA,

    async bootstrap(threadId) {
      const rSeq = resetSeq;
      const bSeq = ++bootstrapSeq;
      const trimmedThread = threadId?.trim();
      if (trimmedThread) {
        set({ activeThreadId: trimmedThread });
      }
      const snapshot = await loadVoiceBootstrapSnapshot();
      if (rSeq !== resetSeq || bSeq !== bootstrapSeq || !snapshot.loaded) return;

      if (snapshot.chiefChat) requireChiefChat(true);
      const disabledByConfig = snapshot.voiceConfigLoaded && !snapshot.voiceEnabled;
      const enabledByConfig = snapshot.voiceConfigLoaded && snapshot.voiceEnabled;
      if (disabledByConfig) {
        startSeq += 1;
        utteranceTracker.clear();
        closeActiveStream();
      }

      set((state) => ({
        ...(snapshot.voiceConfigLoaded
          ? {
              voiceEnabled: snapshot.voiceEnabled,
              floatingPillEnabled: snapshot.floatingPillEnabled,
              hotkey: snapshot.hotkey,
              voiceMode: snapshot.voiceMode,
              voiceEngine: snapshot.voiceEngine,
              voiceLocale: snapshot.voiceLocale,
              turnEndSilenceMs: snapshot.turnEndSilenceMs,
              ttsReplies: snapshot.ttsReplies,
              ...reduceWindowSharing(state, snapshot.includeActiveWindowDefault),
            }
          : {}),
        computerUseEnabled: snapshot.computerUseEnabled,
        modelReady: snapshot.modelReady,
        error: snapshot.modelReady && snapshot.status?.error ? snapshot.status.error : null,
        ...(disabledByConfig ? DISABLED_VOICE_RESET : {}),
      }));

      if (enabledByConfig && streamSubscribers > 0) {
        ensureStream();
      }
    },

    subscribeStream() {
      streamSubscribers += 1;
      ensureStream();
      let active = true;
      return () => {
        if (!active) return;
        active = false;
        streamSubscribers = Math.max(0, streamSubscribers - 1);
        if (streamSubscribers === 0) {
          teardownStream();
        }
      };
    },

    async startListening(threadId, opts) {
      const current = get();
      if (!current.voiceEnabled || stopIntent === "pause") return false;
      if (!canSendPersonKey()) {
        set({
          phase: "idle",
          vadActive: false,
          activeSessionId: null,
          error: "Open the desktop app to use Streaming Voice.",
        });
        return false;
      }

      const rSeq = resetSeq;
      const sSeq = ++startSeq;
      discardedSession = undefined;
      ensureStream();

      const explicitNoThread = threadId === null;
      const explicitThread = typeof threadId === "string" ? threadId.trim() || null : null;
      const targetThreadId = explicitNoThread
        ? null
        : (explicitThread ?? resolveTargetThreadId(current.activeThreadId));
      const autoDeliver = opts?.autoDeliver ?? true;
      const sessionContinuous = current.voiceMode === "continuous" && opts?.manualStop !== true;

      utteranceTracker.clearLastSession();
      heldSessionId = null;
      earlyFinals = [];
      set({
        phase: "listening", paused: false, vadActive: false,
        activeSessionId: null, partialText: "",
        finalText: "", finalUtteranceSeq: null,
        routedByServerSessionId: null,
        error: null,
        pillOpen: autoDeliver ? current.floatingPillEnabled : false,
        autoDeliver,
        sessionContinuous,
        activeThreadId: targetThreadId,
      });

      const request = buildVoiceStartRequest(current, targetThreadId, opts);

      const prevStart = inFlightStartPromise;
      const prevStop = inFlightStopPromise;
      const startToken = ++inFlightStartToken;
      const startTask: Promise<boolean> = (async () => {
        try {
          if (prevStart) await prevStart.catch(() => undefined);
          if (prevStop) await prevStop.catch(() => undefined);
          if (rSeq !== resetSeq || sSeq !== startSeq) return false;

          const response = await startVoiceSession(request);
          const released = stopAwaitingStart && rSeq === resetSeq && inFlightStartToken === startToken;
          if (!released && (rSeq !== resetSeq || sSeq !== startSeq)) {
            if (response.listening) await stopVoiceSession({ cancel: true }).catch(() => undefined);
            return false;
          }
          if (!response.listening) {
            if (released) return false;
            set({
              phase: "idle", vadActive: false, autoDeliver: true,
              activeSessionId: null, sessionContinuous: false,
              modelReady: response.ready,
              error: response.error ?? "Streaming Voice could not start.",
            });
            return false;
          }
          // Even after early release, keep the owner and its buffered final until Stop replies.
          if (autoDeliver && opts?.manualStop) heldSessionId = response.session_id;
          set({ activeSessionId: response.session_id, modelReady: response.ready, error: response.error ?? null });
          if (released && !heldSessionId) return false;
          const finals = earlyFinals;
          earlyFinals = null;
          for (const event of finals ?? []) {
            if (event.session_id === response.session_id) get().handleTranscriptEvent(event);
          }
          return !released;
        } catch (failure: unknown) {
          if (rSeq !== resetSeq || sSeq !== startSeq) return false;
          set({
            phase: "idle", vadActive: false, autoDeliver: true,
            activeSessionId: null, sessionContinuous: false,
            error: toVoiceErrorMessage(failure),
          });
          return false;
        } finally {
          if (inFlightStartToken === startToken) {
            earlyFinals = null;
            inFlightStartPromise = null;
          }
        }
      })();
      inFlightStartPromise = startTask;
      return startTask;
    },

    async stopListening(opts) {
      if (opts?.send && !get().autoDeliver) return false;
      if (inFlightStopPromise) {
        // Join the same backend stop, but let cancellation veto pending delivery.
        if (opts?.cancel && stopAwaitingStart) cancelManualStart();
        if (opts?.cancel) stopIntent ??= opts.pause ? "pause" : "discard";
        return inFlightStopPromise;
      }

      const rSeq = resetSeq;
      const myStartSeq = ++startSeq;
      const myStopSeq = ++stopSeq;
      const before = get();
      const shouldSend = opts?.send === true;
      const draft = !before.autoDeliver && !shouldSend && !opts?.cancel ? opts?.onDraftFinal : undefined;
      const shouldCancel = !draft && (opts?.cancel === true || !shouldSend);

      const retryDiscard = discardedSession === before.activeSessionId;
      stopIntent = opts?.pause ? "pause" : opts?.cancel || retryDiscard ? "discard" : null;
      const stopToken = ++inFlightStopToken;
      const stopTask: Promise<boolean> = (async () => {
        try {
          let needsDaemonStop = before.phase === "listening" || before.activeSessionId !== null;
          if (inFlightStartPromise) {
            stopAwaitingStart = true;
            if (opts?.cancel) cancelManualStart();
            try {
              await inFlightStartPromise.catch(() => undefined);
            } finally {
              stopAwaitingStart = false;
            }
            if (rSeq !== resetSeq) return false;
            needsDaemonStop = get().activeSessionId !== null;
          }

          const sessionId = get().activeSessionId;
          const stopped = needsDaemonStop
            ? await stopVoiceSession({ cancel: shouldCancel || stopIntent !== null })
            : { stopped: false, session_id: null, last_transcript: null };
          if (rSeq !== resetSeq || myStartSeq !== startSeq || !get().voiceEnabled) return false;

          discardedSession = undefined;
          if (stopIntent === "pause") {
            set({
              phase: "idle", paused: true, vadActive: false, error: null,
              activeSessionId: null, sessionContinuous: false,
            });
            return true;
          }

          const latest = get();
          const owned = stopped.stopped && sessionId && stopped.session_id === sessionId;
          // Idle Send uses an already finalized local draft without calling Stop.
          const local = !needsDaemonStop && before.phase === "idle";
          const transcript = owned || local ? extractStopTranscript(stopped, latest, before) : "";

          if (stopIntent || !shouldSend || !transcript) {
            if (!stopIntent) draft?.(draftFinal(stopped, latest, before));
            set({
              phase: "idle", paused: false, vadActive: false,
              activeSessionId: null, sessionContinuous: false, autoDeliver: true,
              partialText: "", finalText: "",
            });
            return true;
          }

          if (
            isServerRoutedStop(stopped, latest, sessionId) ||
            utteranceTracker.isAlreadyDispatched(sessionId, stopped.utterance_seq)
          ) {
            set({
              phase: "idle", paused: false, vadActive: false,
              activeSessionId: null, sessionContinuous: false, partialText: "", finalText: "",
            });
            return true;
          }

          set({
            phase: "thinking",
            paused: false,
            vadActive: false,
            partialText: "",
            finalText: transcript,
            activeSessionId: null, sessionContinuous: false,
            error: null,
          });

          // Synchronous store subscribers can cancel on the transition to thinking.
          if (stopIntent) {
            set({ phase: "idle", paused: stopIntent === "pause", finalText: "" });
            return true;
          }
          utteranceTracker.markDispatched(sessionId, stopped.utterance_seq);
          try {
            await deliverVoiceTranscript(transcript, {
              threadId: latest.activeThreadId ?? before.activeThreadId,
              onTranscriptFinal: opts?.onTranscriptFinal ?? latest.onTranscriptFinal,
            });
            if (
              rSeq === resetSeq &&
              myStopSeq === stopSeq &&
              myStartSeq === startSeq &&
              get().voiceEnabled
            ) {
              set({ phase: "idle", vadActive: false, activeSessionId: null, finalText: "" });
            }
          } catch (deliveryFailure) {
            if (
              rSeq === resetSeq &&
              myStopSeq === stopSeq &&
              myStartSeq === startSeq &&
              get().voiceEnabled
            ) {
              set({ phase: "idle", vadActive: false, activeSessionId: null });
            }
            throw deliveryFailure;
          }
          if (rSeq !== resetSeq) return false;
          return true;
        } catch (failure: unknown) {
          if (rSeq !== resetSeq || myStartSeq !== startSeq || !get().voiceEnabled) return false;
          // Keep cancelled audio out of late finals and any subsequent stop-and-send retry.
          if (before.autoDeliver && (stopIntent || before.voiceMode === "push_to_talk")) discardedSession = get().activeSessionId;
          set({ error: toVoiceErrorMessage(failure) });
          return false;
        }
      })();
      // Even an idle stop can complete synchronously. Register it before cleanup.
      inFlightStopPromise = stopTask;
      try {
        return await stopTask;
      } finally {
        if (inFlightStopToken === stopToken) {
          stopIntent = null;
          inFlightStopPromise = null;
        }
      }
    },

    async toggleRecording(threadId) {
      if (get().phase === "listening") {
        return get().stopListening({ send: true });
      }
      return get().startListening(threadId);
    },

    async togglePill(threadId) {
      const state = get();
      if (!state.autoDeliver || !state.voiceEnabled || !canSendPersonKey()) return false;
      if (state.pillOpen && state.phase === "listening") {
        await get().pause();
        return false;
      }
      set({ pillOpen: true, paused: false });
      return get().startListening(threadId);
    },

    async pause() {
      await get().stopListening({ cancel: true, pause: true });
    },

    closePill: () => dismissCapture(true),
    dismissTray: () => dismissCapture(false),

    toggleIncludeActiveWindow() {
      set((state) => ({
        includeActiveWindow: !state.includeActiveWindow,
      }));
    },

    setActiveWindow(activeWindow) {
      set({ activeWindow });
    },

    setActiveThreadId(activeThreadId) {
      // A late native final or stop response must never target the newly opened chat.
      if (inFlightStopPromise && get().autoDeliver && activeThreadId !== get().activeThreadId) {
        stopIntent ??= "discard";
        if (stopAwaitingStart) cancelManualStart();
      }
      set({ activeThreadId });
    },

    setPhase(phase) {
      if (phase === "speaking" && useLiveVoiceUiStore.getState().speakerMuted) {
        void stopVoiceTts();
        set({ phase: "idle" });
        return;
      }
      set({ phase });
    },

    setError(error) { set({ error }); },
    setOnTranscriptFinal(onTranscriptFinal) { set({ onTranscriptFinal }); },
    isTtsSuppressed() { return useLiveVoiceUiStore.getState().speakerMuted; },

    handleTranscriptEvent(event) {
      // Pause cancels the turn. A late final must neither deliver it nor unlock Resume.
      const prev = get();
      if (stopIntent || discardedSession === prev.activeSessionId) return;
      // Until Start acknowledges ownership, a native final may belong to the previous draft.
      if (earlyFinals && !prev.activeSessionId) {
        if (event.is_final) earlyFinals.push(event);
        return;
      }
      // A held shortcut sends only after a successful Stop for this capture.
      if (heldSessionId && prev.activeSessionId === heldSessionId) {
        if (event.session_id !== heldSessionId) return;
        if (event.is_final && !event.routed_turn_id?.trim() && !event.error?.trim() && !event.route_error?.trim()) {
          set({ finalText: event.routed_prompt ?? event.text, partialText: "", vadActive: false });
          return;
        }
      }
      const matches = sessionMatchesEvent(prev, event);
      maybeStopTtsOnSpeechOnset(prev, event, matches, useLiveVoiceUiStore.getState().speakerMuted);

      set((state) =>
        reduceTranscriptEvent(state, event, (sessionId) => {
          utteranceTracker.markDispatched(sessionId, event.utterance_seq);
        }),
      );

      maybeAutoDeliverNativeFinal({
        prev,
        event,
        matches,
        tracker: utteranceTracker,
        getResetSeq: () => resetSeq,
        getState: get,
        setState: (patch) => set(patch),
      });
    },

    handleStatusEvent(status) {
      // A status snapshot may predate a pending start or stop. Only its acknowledgement
      // can settle that transition.
      if (inFlightStartPromise || inFlightStopPromise) return;
      const muted = useLiveVoiceUiStore.getState().speakerMuted;
      if (muted && get().phase === "speaking") void stopVoiceTts();
      set((state) => {
        const patch = reduceStatusEvent(state, status);
        return muted && patch.phase === "speaking" ? { ...patch, phase: "idle" } : patch;
      });
    },

    reset() {
      discardedSession = undefined;
      resetSeq += 1;
      bootstrapSeq += 1;
      startSeq += 1;
      stopSeq += 1;
      utteranceTracker.clear();
      earlyFinals = null;
      inFlightStartPromise = null;
      inFlightStartToken += 1;
      inFlightStopPromise = null;
      inFlightStopToken += 1;
      stopIntent = null;
      stopAwaitingStart = false;
      heldSessionId = null;
      resetVoiceBridgeState();
      teardownStream();
      set({ ...INITIAL_VOICE_DATA });
    },
  };
});
