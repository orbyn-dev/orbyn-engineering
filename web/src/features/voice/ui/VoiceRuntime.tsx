import { useEffect, useRef } from "react";
import { canSendPersonKey } from "../../../api/personKey";
import {
  DEFAULT_VOICE_HOTKEY,
  configureNativeVoiceHotkey,
  matchesVoiceHotkey,
  subscribeNativeVoiceHotkey,
} from "../api/voiceBridge";
import { useVoiceStore } from "../state/voiceStore";

export interface VoiceRuntimeProps {
  threadId?: string;
}

/** Headless voice runtime mounted alongside `FloatingVoicePill` in the app shell. */
export function VoiceRuntime({ threadId }: VoiceRuntimeProps = {}) {
  const bootstrap = useVoiceStore((state) => state.bootstrap);
  const subscribeStream = useVoiceStore((state) => state.subscribeStream);
  const voiceEnabled = useVoiceStore((state) => state.voiceEnabled);
  const hotkey = useVoiceStore((state) => state.hotkey);
  const voiceMode = useVoiceStore((state) => state.voiceMode);
  const threadIdRef = useRef(threadId);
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

  useEffect(() => {
    let active = true;
    const nextHotkey = voiceEnabled ? hotkey || DEFAULT_VOICE_HOTKEY : "";
    const pushToTalk = voiceMode === "push_to_talk";
    void configureNativeVoiceHotkey(nextHotkey, pushToTalk).then((registered) => {
      if (active) nativeHotkeyRegisteredRef.current = registered;
    });
    return () => {
      active = false;
      nativeHotkeyRegisteredRef.current = false;
      void configureNativeVoiceHotkey("", false);
    };
  }, [voiceEnabled, hotkey, voiceMode]);

  useEffect(() => {
    void bootstrap(threadIdRef.current);
    const stopStream = subscribeStream();
    const stopNativeHotkey = subscribeNativeVoiceHotkey((action) => {
      const state = useVoiceStore.getState();
      if (!state.voiceEnabled || !state.modelReady || !canSendPersonKey()) return;
      if (action === "press") {
        if (state.phase !== "listening") {
          void state.startListening(threadIdRef.current);
        }
      } else if (action === "release") {
        if (state.phase === "listening") {
          void state.stopListening({ send: true });
        }
      } else {
        void state.togglePill(threadIdRef.current);
      }
    });

    const onFocus = () => {
      if (typeof document !== "undefined" && document.visibilityState === "hidden") return;
      void bootstrap(threadIdRef.current);
    };
    const onPluginsUpdated = () => {
      void bootstrap(threadIdRef.current);
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.repeat || nativeHotkeyRegisteredRef.current) return;
      const state = useVoiceStore.getState();
      if (!state.voiceEnabled || !state.modelReady || !canSendPersonKey()) return;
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
