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
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.repeat || nativeHotkeyRegisteredRef.current) return;
      const state = useVoiceStore.getState();
      if (useDictationStore.getState().active || !state.autoDeliver || !state.voiceEnabled || !state.modelReady || !canSendPersonKey()) return;
      if (!matchesVoiceHotkey(event, state.hotkey || DEFAULT_VOICE_HOTKEY)) return;
      event.preventDefault();
      void state.togglePill(threadIdRef.current);
    };

    window.addEventListener("focus", onFocus);
    window.addEventListener("orbyn:plugins-updated", onPluginsUpdated);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("focus", onFocus);
      window.removeEventListener("orbyn:plugins-updated", onPluginsUpdated);
      window.removeEventListener("keydown", onKeyDown);
      stopNativeHotkey();
      stopStream();
    };
  }, [bootstrap, subscribeStream]);

  return null;
}
