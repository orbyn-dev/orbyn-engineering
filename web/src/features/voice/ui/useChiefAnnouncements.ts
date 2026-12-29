import { handoffPlayback } from "../state/chiefHandoff";
import { useCallback, useEffect, useRef, useState } from "react";
import { useLiveVoiceCallStore, type LiveVoiceCallState } from "../state/liveVoiceCallStore";
import { useLiveVoiceUiStore } from "../state/liveVoiceUiStore";

type State = NonNullable<LiveVoiceCallState["handoff"]>["state"];
const announcements: Partial<Record<State, string>> = {
  awaiting_approval: "Chief of Staff needs your approval.",
  completed: "Chief turn completed. Check chat for any delegated work.",
  failed: "The task failed. Check the run for details.",
  held: "The request is on hold.",
  interrupted: "The task was interrupted.",
};

function localVoice() {
  return window.speechSynthesis?.getVoices?.().find(v => v.localService && /^en(?:-|$)/i.test(v.lang));
}

export function useChiefAnnouncements() {
  const receipt = useLiveVoiceCallStore(s => s.handoff);
  // A replayed receipt must not run the cleanup that stops the current utterance.
  const receiptSession = receipt?.session_id;
  const request = receipt?.request_id;
  const state = receipt?.state;
  const session = useLiveVoiceCallStore(s => s.chiefChat && s.active ? s.sessionId : null);
  const busy = useLiveVoiceCallStore(s => s.partialSpeech || s.status === "waiting_for_more" || s.micMuted || s.changingModel || s.pickerOpen ||
    s.status === "error" || s.status === "speaking" || s.status === "thinking");
  const speakerMuted = useLiveVoiceUiStore(s => s.speakerMuted);
  const [enabledFor, enable] = useState<string | null>(null);
  const [available, setAvailable] = useState(false);
  const speaking = useLiveVoiceCallStore(s => s.announcing);
  const active = useRef<SpeechSynthesisUtterance | null>(null);
  const previous = useRef<string | null>(null);
  const enabled = !!session && session === enabledFor;
  const stop = useCallback(() => {
    if (!active.current) return false;
    active.current = null;
    useLiveVoiceCallStore.setState({ announcing: false });
    window.speechSynthesis.cancel();
    return true;
  }, []);

  useEffect(() => {
    if (!session || typeof SpeechSynthesisUtterance === "undefined") return;
    const update = () => setAvailable(!!localVoice());
    update();
    handoffPlayback.addEventListener("interrupt", stop);
    window.speechSynthesis?.addEventListener?.("voiceschanged", update);
    return () => {
      handoffPlayback.removeEventListener("interrupt", stop);
      window.speechSynthesis?.removeEventListener?.("voiceschanged", update);
    };
  }, [session, stop]);

  useEffect(() => {
    if (!session) enable(null);
    const key = state ? JSON.stringify([receiptSession, request, state]) : null;
    const changed = previous.current !== key;
    if (key || !session) previous.current = key;
    if (!changed || !state || !enabled || busy || speakerMuted || !available ||
        receiptSession !== session || window.speechSynthesis.speaking) return;
    const message = announcements[state];
    const voice = localVoice();
    if (!message || !voice) return;
    const utterance = new SpeechSynthesisUtterance(message);
    utterance.voice = voice;
    utterance.lang = voice.lang;
    utterance.onend = utterance.onerror = () => {
      if (active.current === utterance) {
        active.current = null;
        useLiveVoiceCallStore.setState({ announcing: false });
      }
    };
    active.current = utterance;
    useLiveVoiceCallStore.setState({ announcing: true });
    try { window.speechSynthesis.speak(utterance); } catch { stop(); }
    return () => { stop(); };
  }, [receiptSession, request, state, enabled, busy, speakerMuted, available, session, stop]);

  return { speaking, stop, enabled, available, toggle: () => enable(enabled ? null : session) };
}
