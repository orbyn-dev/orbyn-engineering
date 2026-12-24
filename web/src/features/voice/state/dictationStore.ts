import { create } from "zustand";
import { canSendPersonKey } from "../../../api/personKey";
import { useVoiceStore } from "./voiceStore";

export type DictationMode = "idle" | "toggle" | "hold";

export interface DictationState {
  active: boolean;
  mode: DictationMode;
  threadId: string | null;
  interimText: string;
  error: string | null;
  startDictation(threadId: string, mode?: "toggle" | "hold"): void;
  promoteToHold(): void;
  setInterimText(text: string): void;
  stopDictation(onInsert?: (text: string) => void): string;
  cancelDictation(): void;
  reset(): void;
}

type SpeechRec = {
  continuous: boolean;
  interimResults: boolean;
  onresult: ((event: { results: ArrayLike<{ 0?: { transcript?: string } }> }) => void) | null;
  onerror: (() => void) | null;
  start(): void;
  stop(): void;
  abort(): void;
};

let activeRec: SpeechRec | null = null;

function stopBrowserRec(abort = false): void {
  if (!activeRec) return;
  const rec = activeRec;
  activeRec = null;
  rec.onresult = null;
  rec.onerror = null;
  try { if (abort) rec.abort(); else rec.stop(); } catch { /* ignore */ }
}

const IDLE = { active: false, mode: "idle" as DictationMode, threadId: null as string | null, interimText: "", error: null as string | null };

export const useDictationStore = create<DictationState>((set, get) => ({
  ...IDLE,

  startDictation(threadId, mode = "toggle") {
    stopBrowserRec(true);
    set({ active: true, mode, threadId, interimText: "", error: null });
    const voice = useVoiceStore.getState();
    if (voice.voiceEnabled && voice.modelReady && canSendPersonKey()) {
      void voice.startListening(threadId === "new-thread" ? undefined : threadId, { autoDeliver: false });
      return;
    }
    if (typeof window === "undefined") return;
    const win = window as unknown as { SpeechRecognition?: new () => SpeechRec; webkitSpeechRecognition?: new () => SpeechRec };
    const Ctor = win.SpeechRecognition ?? win.webkitSpeechRecognition;
    if (!Ctor) return;
    try {
      const rec = new Ctor();
      rec.continuous = true;
      rec.interimResults = true;
      rec.onresult = (event) => {
        const parts: string[] = [];
        for (let i = 0; i < event.results.length; i += 1) {
          const chunk = event.results[i]?.[0]?.transcript?.trim();
          if (chunk) parts.push(chunk);
        }
        if (get().active) set({ interimText: parts.join(" ") });
      };
      rec.onerror = () => undefined;
      activeRec = rec;
      rec.start();
    } catch { activeRec = null; }
  },

  promoteToHold() { set((s) => (s.active ? { mode: "hold" } : s)); },
  setInterimText(interimText) { set({ interimText }); },

  stopDictation(onInsert) {
    const s = get();
    const voice = useVoiceStore.getState();
    const transcript = (s.interimText.trim() || voice.partialText.trim() || voice.finalText.trim()).trim();
    stopBrowserRec(false);
    set(IDLE);
    if (voice.phase === "listening" || voice.activeSessionId !== null) {
      void voice.stopListening({ send: false, cancel: true });
    }
    if (voice.partialText || voice.finalText || !voice.autoDeliver || voice.error) {
      useVoiceStore.setState({ partialText: "", finalText: "", autoDeliver: true, error: null });
    }
    if (transcript) onInsert?.(transcript);
    return transcript;
  },

  cancelDictation() {
    stopBrowserRec(true);
    set(IDLE);
    const voice = useVoiceStore.getState();
    if (voice.phase === "listening" || voice.activeSessionId !== null) {
      void voice.stopListening({ send: false, cancel: true });
    }
    if (voice.partialText || voice.finalText || !voice.autoDeliver || voice.error) {
      useVoiceStore.setState({ partialText: "", finalText: "", autoDeliver: true, error: null });
    }
  },

  reset() { stopBrowserRec(true); set(IDLE); },
}));
