import { create } from "zustand";
import { canSendPersonKey } from "../../../api/personKey";
import type { VoiceStartRequest } from "../../../api/types";
import {
  deliverVoiceTranscript,
  loadVoiceBootstrapSnapshot,
  resetVoiceBridgeState,
  resolveTargetThreadId,
  startVoiceSession,
  stopVoiceSession,
  subscribeVoiceEvents,
  toVoiceErrorMessage,
} from "../api/voiceBridge";
import {
  DISABLED_VOICE_RESET,
  INITIAL_VOICE_DATA,
  reduceStatusEvent,
  reduceTranscriptEvent,
  type VoiceState,
} from "./voiceReducers";

export {
  botStateForVoicePhase,
  type TranscriptFinalCallback,
  type VoicePhase,
  type VoiceState,
} from "./voiceReducers";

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
let lastDispatchedSessionId: string | null = null;
let inFlightStartPromise: Promise<boolean> | null = null;
let inFlightStartToken = 0;
let inFlightStopPromise: Promise<boolean> | null = null;
let inFlightStopToken = 0;
let stopAwaitingStart = false;
let pendingOrphanStop = false;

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

export const useVoiceStore = create<VoiceState>((set, get) => {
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

      const disabledByConfig = snapshot.voiceConfigLoaded && !snapshot.voiceEnabled;
      const enabledByConfig = snapshot.voiceConfigLoaded && snapshot.voiceEnabled;
      if (disabledByConfig) {
        startSeq += 1;
        lastDispatchedSessionId = null;
        closeActiveStream();
      }

      set((state) => ({
        ...(snapshot.voiceConfigLoaded
          ? {
              voiceEnabled: snapshot.voiceEnabled,
              floatingPillEnabled: snapshot.floatingPillEnabled,
              hotkey: snapshot.hotkey,
            }
          : {}),
        computerUseEnabled: snapshot.computerUseEnabled,
        includeActiveWindow: snapshot.computerUseEnabled
          ? state.includeActiveWindow || snapshot.includeActiveWindowDefault
          : false,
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

    async startListening(threadId) {
      const current = get();
      if (!current.voiceEnabled) return false;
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
      ensureStream();

      const explicitThread = threadId?.trim() || null;
      const targetThreadId = explicitThread ?? resolveTargetThreadId(current.activeThreadId);
      const allowWindow = current.computerUseEnabled && current.includeActiveWindow;

      lastDispatchedSessionId = null;
      set({
        phase: "listening",
        paused: false,
        vadActive: false,
        partialText: "",
        finalText: "",
        routedByServerSessionId: null,
        error: null,
        pillOpen: current.floatingPillEnabled,
        activeThreadId: targetThreadId,
      });

      const request: VoiceStartRequest = {
        ...(targetThreadId ? { thread_id: targetThreadId } : {}),
        ...(allowWindow && current.activeWindow ? current.activeWindow : {}),
      };

      const prevStart = inFlightStartPromise;
      const prevStop = inFlightStopPromise;
      const startToken = ++inFlightStartToken;
      const startTask: Promise<boolean> = (async () => {
        try {
          if (prevStart) {
            await prevStart.catch(() => undefined);
          }
          if (prevStop) {
            await prevStop.catch(() => undefined);
          }
          if (rSeq !== resetSeq || sSeq !== startSeq) {
            return false;
          }

          const response = await startVoiceSession(request);
          if (rSeq !== resetSeq || sSeq !== startSeq) {
            if (response.listening) {
              if (stopAwaitingStart) {
                pendingOrphanStop = true;
              } else {
                await stopVoiceSession({ cancel: true }).catch(() => undefined);
              }
            }
            return false;
          }
          if (!response.listening) {
            set({
              phase: "idle",
              vadActive: false,
              activeSessionId: null,
              modelReady: response.ready,
              error: response.error ?? "Streaming Voice could not start.",
            });
            return false;
          }
          set({
            activeSessionId: response.session_id,
            modelReady: response.ready,
            error: response.error ?? null,
          });
          return true;
        } catch (failure: unknown) {
          if (rSeq !== resetSeq || sSeq !== startSeq) return false;
          set({
            phase: "idle",
            vadActive: false,
            activeSessionId: null,
            error: toVoiceErrorMessage(failure),
          });
          return false;
        } finally {
          if (inFlightStartToken === startToken) {
            inFlightStartPromise = null;
          }
        }
      })();
      inFlightStartPromise = startTask;
      return startTask;
    },

    async stopListening(opts) {
      if (inFlightStopPromise) {
        return inFlightStopPromise;
      }

      const rSeq = resetSeq;
      const myStartSeq = ++startSeq;
      const myStopSeq = ++stopSeq;
      const before = get();
      const shouldSend = opts?.send === true;
      const shouldCancel = opts?.cancel === true || !shouldSend;

      const stopToken = ++inFlightStopToken;
      const stopTask: Promise<boolean> = (async () => {
        try {
          let needsDaemonStop = true;
          if (inFlightStartPromise) {
            stopAwaitingStart = true;
            pendingOrphanStop = false;
            try {
              await inFlightStartPromise.catch(() => undefined);
            } finally {
              stopAwaitingStart = false;
            }
            if (rSeq !== resetSeq) return false;
            needsDaemonStop = pendingOrphanStop || get().activeSessionId !== null;
            pendingOrphanStop = false;
          }

          const stopped = needsDaemonStop
            ? await stopVoiceSession({ cancel: shouldCancel })
            : { stopped: false, session_id: null, last_transcript: null };
          if (rSeq !== resetSeq || myStartSeq !== startSeq || !get().voiceEnabled) return false;

          const latest = get();
          const transcript =
            [
              stopped.last_transcript,
              latest.finalText,
              latest.partialText,
              before.finalText,
              before.partialText,
            ]
              .find((value) => typeof value === "string" && value.trim().length > 0)
              ?.trim() ?? "";

          const sessionId = stopped.session_id ?? latest.activeSessionId ?? before.activeSessionId;

          if (!shouldSend || !transcript) {
            set({
              phase: "idle",
              paused: false,
              vadActive: false,
              activeSessionId: null,
              ...(shouldSend ? { partialText: "" } : {}),
            });
            return true;
          }

          const alreadyRoutedByServer =
            Boolean(stopped.routed_turn_id?.trim()) ||
            (latest.routedByServerSessionId !== null &&
              (latest.routedByServerSessionId === "__active__" ||
                !sessionId ||
                latest.routedByServerSessionId === sessionId));

          if (alreadyRoutedByServer || (sessionId && lastDispatchedSessionId === sessionId)) {
            set({
              phase: "idle",
              paused: false,
              vadActive: false,
              activeSessionId: null,
              partialText: "",
              finalText: "",
            });
            return true;
          }

          if (sessionId) {
            lastDispatchedSessionId = sessionId;
          }

          set({
            phase: "thinking",
            paused: false,
            vadActive: false,
            partialText: "",
            finalText: transcript,
            activeSessionId: null,
            error: null,
          });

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
              set({
                phase: "idle",
                vadActive: false,
                activeSessionId: null,
                finalText: "",
              });
            }
          } catch (deliveryFailure) {
            if (
              rSeq === resetSeq &&
              myStopSeq === stopSeq &&
              myStartSeq === startSeq &&
              get().voiceEnabled
            ) {
              set({
                phase: "idle",
                vadActive: false,
                activeSessionId: null,
              });
            }
            throw deliveryFailure;
          }
          if (rSeq !== resetSeq) return false;
          return true;
        } catch (failure: unknown) {
          if (rSeq !== resetSeq || myStartSeq !== startSeq || !get().voiceEnabled) return false;
          set({
            phase: "idle",
            vadActive: false,
            activeSessionId: null,
            error: toVoiceErrorMessage(failure),
          });
          return false;
        } finally {
          if (inFlightStopToken === stopToken) {
            inFlightStopPromise = null;
          }
        }
      })();
      inFlightStopPromise = stopTask;
      return stopTask;
    },

    async toggleRecording(threadId) {
      if (get().phase === "listening") {
        return get().stopListening({ send: true });
      }
      return get().startListening(threadId);
    },

    async togglePill(threadId) {
      const state = get();
      if (!state.voiceEnabled || !canSendPersonKey()) return false;
      if (state.pillOpen && state.phase === "listening") {
        await get().pause();
        return false;
      }
      set({ pillOpen: true, paused: false });
      return get().startListening(threadId);
    },

    async pause() {
      const rSeq = resetSeq;
      const myStartSeq = ++startSeq;
      let needsDaemonStop = true;
      if (inFlightStartPromise) {
        stopAwaitingStart = true;
        pendingOrphanStop = false;
        try {
          await inFlightStartPromise.catch(() => undefined);
        } finally {
          stopAwaitingStart = false;
        }
        if (rSeq !== resetSeq) return;
        needsDaemonStop = pendingOrphanStop || get().activeSessionId !== null;
        pendingOrphanStop = false;
      }
      if (myStartSeq !== startSeq || !get().voiceEnabled) {
        if (needsDaemonStop) {
          await stopVoiceSession({ cancel: true }).catch(() => undefined);
        }
        return;
      }
      set({
        phase: "idle",
        paused: true,
        vadActive: false,
        activeSessionId: null,
      });
      if (!needsDaemonStop) return;
      try {
        await stopVoiceSession({ cancel: true });
      } catch (failure: unknown) {
        if (rSeq !== resetSeq || myStartSeq !== startSeq || !get().voiceEnabled) return;
        set({ error: toVoiceErrorMessage(failure) });
      }
    },

    async closePill() {
      const rSeq = resetSeq;
      startSeq += 1;
      const state = get();
      if (
        inFlightStartPromise ||
        inFlightStopPromise ||
        state.phase === "listening" ||
        state.activeSessionId !== null
      ) {
        await get().stopListening({ send: false, cancel: true });
      }
      if (rSeq !== resetSeq) return;
      set({
        pillOpen: false,
        phase: "idle",
        paused: false,
        vadActive: false,
        partialText: "",
        activeSessionId: null,
        error: null,
      });
    },

    async dismissTray() {
      const rSeq = resetSeq;
      startSeq += 1;
      const state = get();
      if (
        inFlightStartPromise ||
        inFlightStopPromise ||
        state.phase === "listening" ||
        state.activeSessionId !== null
      ) {
        await get().stopListening({ send: false, cancel: true });
      }
      if (rSeq !== resetSeq) return;
      set({
        phase: "idle",
        paused: false,
        vadActive: false,
        partialText: "",
        finalText: "",
        activeSessionId: null,
        error: null,
      });
    },

    toggleIncludeActiveWindow() {
      set((state) => ({
        includeActiveWindow: state.computerUseEnabled ? !state.includeActiveWindow : false,
      }));
    },

    setActiveWindow(activeWindow) {
      set({ activeWindow });
    },

    setActiveThreadId(activeThreadId) {
      set({ activeThreadId });
    },

    setPhase(phase) {
      set({ phase });
    },

    setError(error) {
      set({ error });
    },

    setOnTranscriptFinal(onTranscriptFinal) {
      set({ onTranscriptFinal });
    },

    handleTranscriptEvent(event) {
      set((state) =>
        reduceTranscriptEvent(state, event, (sessionId) => {
          lastDispatchedSessionId = sessionId;
        }),
      );
    },

    handleStatusEvent(status) {
      set((state) => reduceStatusEvent(state, status));
    },

    reset() {
      resetSeq += 1;
      bootstrapSeq += 1;
      startSeq += 1;
      stopSeq += 1;
      lastDispatchedSessionId = null;
      inFlightStartPromise = null;
      inFlightStartToken += 1;
      inFlightStopPromise = null;
      inFlightStopToken += 1;
      stopAwaitingStart = false;
      pendingOrphanStop = false;
      resetVoiceBridgeState();
      teardownStream();
      set({ ...INITIAL_VOICE_DATA });
    },
  };
});
