import { create } from "zustand";
import { canSendPersonKey } from "../../../api/personKey";
import { useLiveVoiceCallStore } from "./liveVoiceCallStore";
import { useVoiceStore } from "./voiceStore";

export type DictationMode = "idle" | "toggle" | "hold";

export interface DictationState {
  active: boolean;
  mode: DictationMode;
  threadId: string | null;
  interimText: string;
  error: string | null;
  usedVoiceStore: boolean;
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
let dictationSeq = 0;

function stopBrowserRec(abort = false): void {
  if (!activeRec) return;
  const rec = activeRec;
  activeRec = null;
  rec.onresult = null;
  rec.onerror = null;
  try { if (abort) rec.abort(); else rec.stop(); } catch { /* ignore */ }
}

function cleanupOwnedVoiceStore(seq: number): void {
  const voice = useVoiceStore.getState();
  const finish = () => {
    if (seq !== dictationSeq) return;
    const v = useVoiceStore.getState();
    if (v.autoDeliver && v.phase !== "idle") return;
    if (v.partialText || v.finalText || v.error || !v.autoDeliver || v.phase !== "idle") useVoiceStore.setState({ partialText: "", finalText: "", error: null, autoDeliver: true, phase: "idle", vadActive: false });
  };
  if (voice.phase === "listening" || voice.activeSessionId !== null) {
    useVoiceStore.setState({ partialText: "", finalText: "", error: null, autoDeliver: false });
    void voice.stopListening({ send: false, cancel: true }).then(finish, finish);
  } else finish();
}

const IDLE = { active: false, mode: "idle" as DictationMode, threadId: null as string | null, interimText: "", error: null as string | null, usedVoiceStore: false };

export const useDictationStore = create<DictationState>((set, get) => ({
  ...IDLE,

  startDictation(threadId, mode = "toggle") {
    if (useLiveVoiceCallStore.getState().active) return;
    dictationSeq += 1;
    stopBrowserRec(true);
    const voice = useVoiceStore.getState();
    const useDaemon = voice.voiceEnabled && voice.modelReady && canSendPersonKey();
    set({ active: true, mode, threadId, interimText: "", error: null, usedVoiceStore: useDaemon });
    if (useDaemon) {
      void voice.startListening(threadId === "new-thread" ? null : threadId, { autoDeliver: false });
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
    const seq = dictationSeq;
    const voice = useVoiceStore.getState();
    const transcript = (s.interimText.trim() || (s.usedVoiceStore ? voice.partialText.trim() || voice.finalText.trim() : "")).trim();
    stopBrowserRec(false);
    set(IDLE);
    if (s.usedVoiceStore) cleanupOwnedVoiceStore(seq);
    if (transcript) onInsert?.(transcript);
    return transcript;
  },

  cancelDictation() {
    const s = get();
    const seq = dictationSeq;
    stopBrowserRec(true);
    set(IDLE);
    if (s.usedVoiceStore) cleanupOwnedVoiceStore(seq);
  },

  reset() { dictationSeq += 1; stopBrowserRec(true); set(IDLE); },
}));

useLiveVoiceCallStore.subscribe((state, prev) => {
  if (state.active && !prev.active && useDictationStore.getState().active) useDictationStore.getState().cancelDictation();
});
