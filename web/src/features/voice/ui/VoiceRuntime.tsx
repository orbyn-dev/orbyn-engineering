import { useEffect, useRef } from "react";
import { canSendPersonKey } from "../../../api/personKey";
import { DEFAULT_VOICE_HOTKEY, matchesVoiceHotkey } from "../api/voiceBridge";
import { useVoiceStore } from "../state/voiceStore";

export interface VoiceRuntimeProps {
  threadId?: string;
}

/** Headless voice runtime mounted alongside `FloatingVoicePill` in the app shell. */
export function VoiceRuntime({ threadId }: VoiceRuntimeProps = {}) {
  const bootstrap = useVoiceStore((state) => state.bootstrap);
  const subscribeStream = useVoiceStore((state) => state.subscribeStream);
  const threadIdRef = useRef(threadId);
  const hadThreadRef = useRef(false);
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
    void bootstrap(threadIdRef.current);
    const stopStream = subscribeStream();

    const onFocus = () => {
      if (typeof document !== "undefined" && document.visibilityState === "hidden") return;
      void bootstrap(threadIdRef.current);
    };
    const onPluginsUpdated = () => {
      void bootstrap(threadIdRef.current);
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.repeat) return;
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
      stopStream();
    };
  }, [bootstrap, subscribeStream]);

  return null;
}
