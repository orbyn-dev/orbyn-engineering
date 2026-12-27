import { useEffect, useRef } from "react";
import { canSendPersonKey } from "../../../api/personKey";
import { invokeLivePillShow } from "../../live-pill";
import {
  DEFAULT_VOICE_HOTKEY,
  configureNativeVoiceHotkey,
  matchesVoiceHotkey,
  subscribeNativeVoiceHotkey,
} from "../api/voiceBridge";
import { useLiveVoiceCallStore } from "../state/liveVoiceCallStore";
import { useDictationStore } from "../state/dictationStore";
import { useLiveVoiceUiStore } from "../state/liveVoiceUiStore";
import {
  isNativeVoiceHotkeyRegistered,
  setNativeVoiceHotkeyRegistered,
  useVoiceStore,
  voiceCaptureRevision,
  voiceStopPending,
} from "../state/voiceStore";

export interface VoiceRuntimeProps {
  threadId?: string;
}

function isMainWindowUnfocused(): boolean {
  if (!useLiveVoiceUiStore.getState().mainWindowFocused) return true;
  if (typeof document !== "undefined" && document.visibilityState === "hidden") return true;
  return false;
}

function popOutVoicePillIfUnfocused(): void {
  if (!isMainWindowUnfocused()) return;
  const ui = useLiveVoiceUiStore.getState();
  ui.ensureSessionStarted(Date.now());
  if (!ui.handedOffToPill) {
    ui.handOffToPill(true);
    void invokeLivePillShow({ mode: "voice" });
  }
}

export { isNativeVoiceHotkeyRegistered };

/** Headless voice runtime mounted alongside `FloatingVoicePill` in the app shell. */
export function VoiceRuntime({ threadId }: VoiceRuntimeProps = {}) {
  const bootstrap = useVoiceStore((state) => state.bootstrap);
  const subscribeStream = useVoiceStore((state) => state.subscribeStream);
  const voiceEnabled = useVoiceStore((state) => state.voiceEnabled);
  const hotkey = useVoiceStore((state) => state.hotkey);
  const voiceMode = useVoiceStore((state) => state.voiceMode);
  const phase = useVoiceStore((state) => state.phase);
  const speakerMuted = useLiveVoiceUiStore((state) => state.speakerMuted);
  const threadIdRef = useRef(threadId);
  const bound = useLiveVoiceCallStore(state => state.chiefChat && state.active ? state.threadId : null);
  useEffect(() => {
    if (bound && bound !== threadId) void useLiveVoiceCallStore.getState().pauseChief();
  }, [bound, threadId]);
  const hadThreadRef = useRef(false);
  const nativeHotkeyRegisteredRef = useRef(false);
  threadIdRef.current = threadId;

  useEffect(() => {
    if (threadId !== undefined) {
      hadThreadRef.current = true;
      useVoiceStore.getState().setActiveThreadId(threadId);
    } else if (hadThreadRef.current) {
      useVoiceStore.getState().setActiveThreadId(null);
    }
  }, [threadId]);

  // Suppress browser speechSynthesis and speaking phase while speaker mute is active.
  // Backend TTS stop (`api.voiceStopTts`) is fired once on mute transition by `useLiveVoiceUiStore`.
  useEffect(() => {
    if (!speakerMuted) return;
    if (typeof window !== "undefined" && typeof window.speechSynthesis?.cancel === "function") {
      try {
        window.speechSynthesis.cancel();
      } catch {
        // Ignore browser speechSynthesis errors.
      }
    }
    if (phase === "speaking") {
      useVoiceStore.getState().setPhase("idle");
    }
  }, [speakerMuted, phase]);

  useEffect(() => {
    let active = true;
    const nextHotkey = voiceEnabled ? hotkey || DEFAULT_VOICE_HOTKEY : "";
    const pushToTalk = voiceMode === "push_to_talk";
    void configureNativeVoiceHotkey(nextHotkey, pushToTalk).then((registered) => {
      if (active) {
        nativeHotkeyRegisteredRef.current = registered;
        setNativeVoiceHotkeyRegistered(registered);
      }
    });
    return () => {
      active = false;
      nativeHotkeyRegisteredRef.current = false;
      setNativeVoiceHotkeyRegistered(false);
      void configureNativeVoiceHotkey("", false);
    };
  }, [voiceEnabled, hotkey, voiceMode]);

  useEffect(() => {
    void bootstrap(threadIdRef.current);
    void useLiveVoiceCallStore.getState().refreshLiveStatus();
    const stopStream = subscribeStream();
    const stopNativeHotkey = subscribeNativeVoiceHotkey((action) => {
      const state = useVoiceStore.getState();
      if (useDictationStore.getState().active || !state.autoDeliver || !state.voiceEnabled || !state.modelReady || !canSendPersonKey()) return;
      if (action === "press") {
        if (state.phase !== "listening") {
          void state.startListening(threadIdRef.current).then((started) => {
            if (started) popOutVoicePillIfUnfocused();
          });
        }
      } else if (action === "release") {
        if (state.phase === "listening") {
          void state.stopListening({ send: true });
        }
      } else {
        void state.togglePill(threadIdRef.current).then((started) => {
          if (started) popOutVoicePillIfUnfocused();
        });
      }
    });

    const onFocus = () => {
      if (typeof document !== "undefined" && document.visibilityState === "hidden") return;
      void bootstrap(threadIdRef.current);
    };
    const onPluginsUpdated = () => {
      const call = useLiveVoiceCallStore.getState();
      if (call.chiefChat) void call.stopCall();
      void bootstrap(threadIdRef.current);
      void useLiveVoiceCallStore.getState().refreshLiveStatus();
    };
    let hold: { key: string; revision: number } | null = null;
    let pendingRelease: number | null = null;
    const finishHold = (send: boolean) => {
      const held = hold;
      hold = null;
      const state = useVoiceStore.getState();
      if (!held || held.revision !== voiceCaptureRevision() || state.phase !== "listening" || !state.autoDeliver) return;
      const deliver = send && canSendPersonKey() && !useDictationStore.getState().active;
      const stopping = state.stopListening(deliver ? { send: true } : { cancel: true });
      if (deliver && !state.activeSessionId) {
        // A quick release can still be waiting for microphone permission.
        const revision = voiceCaptureRevision();
        pendingRelease = revision;
        void stopping.finally(() => { if (pendingRelease === revision) pendingRelease = null; });
      }
    };
    const cancelHold = () => {
      if (pendingRelease === voiceCaptureRevision() && voiceStopPending()) {
        void useVoiceStore.getState().stopListening({ cancel: true });
      }
      pendingRelease = null;
      finishHold(false);
    };
    const onVisibility = () => { if (document.hidden) cancelHold(); };
    const onHeldRepeat = (event: KeyboardEvent) => {
      if (event.repeat && hold && (event.code || event.key.toLowerCase()) === hold.key) {
        event.preventDefault();
        event.stopPropagation();
      }
    };
    const onKeyUp = (event: KeyboardEvent) => {
      if (hold && (event.code || event.key.toLowerCase()) === hold.key) finishHold(true);
    };
    const stopTracking = useVoiceStore.subscribe((state, previous) => {
      if (!hold) return;
      if (hold.revision !== voiceCaptureRevision() || state.phase !== "listening" || !state.autoDeliver) hold = null;
      else if (state.activeThreadId !== previous.activeThreadId || state.voiceMode !== "push_to_talk" ||
        state.hotkey !== previous.hotkey || !state.voiceEnabled) cancelHold();
    });
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.repeat || nativeHotkeyRegisteredRef.current) return;
      const state = useVoiceStore.getState();
      if (useDictationStore.getState().active || !state.autoDeliver || !state.voiceEnabled || !state.modelReady || !canSendPersonKey()) return;
      if (!matchesVoiceHotkey(event, state.hotkey || DEFAULT_VOICE_HOTKEY)) return;
      event.preventDefault();
      if (state.voiceMode === "push_to_talk") {
        if (hold || state.phase === "listening" || voiceStopPending()) return;
        void state.startListening(threadIdRef.current, { manualStop: true });
        if (useVoiceStore.getState().phase === "listening") {
          hold = { key: event.code || event.key.toLowerCase(), revision: voiceCaptureRevision() };
        }
        return;
      }
      void state.togglePill(threadIdRef.current);
    };

    window.addEventListener("focus", onFocus);
    window.addEventListener("orbyn:plugins-updated", onPluginsUpdated);
    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("keydown", onHeldRepeat, true);
    window.addEventListener("keyup", onKeyUp, true);
    window.addEventListener("blur", cancelHold);
    document.addEventListener("visibilitychange", onVisibility);
    return () => {
      window.removeEventListener("focus", onFocus);
      window.removeEventListener("orbyn:plugins-updated", onPluginsUpdated);
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("keydown", onHeldRepeat, true);
      window.removeEventListener("keyup", onKeyUp, true);
      window.removeEventListener("blur", cancelHold);
      document.removeEventListener("visibilitychange", onVisibility);
      stopTracking();
      cancelHold();
      stopNativeHotkey();
      stopStream();
    };
  }, [bootstrap, subscribeStream]);

  return null;
}
