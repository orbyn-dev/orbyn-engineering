import { create } from "zustand";
import { canSendPersonKey } from "../../../api/personKey";
import { useLiveVoiceCallStore } from "./liveVoiceCallStore";
import { useVoiceStore } from "./voiceStore";

export type DictationMode = "idle" | "toggle" | "hold";

export interface DictationState {
  active: boolean;
  paused: boolean;
  mode: DictationMode;
  threadId: string | null;
  committedPrefix: string;
  interimText: string;
  error: string | null;
  usedVoiceStore: boolean;
  startDictation(threadId: string, mode?: "toggle" | "hold"): void;
  pauseDictation(): void;
  resumeDictation(): void;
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
  onerror: ((event?: { error?: string; message?: string }) => void) | null;
  onend: (() => void) | null;
  start(): void;
  stop(): void;
  abort(): void;
};

const BROWSER_RESTART_BASE_MS = 150;
const BROWSER_RESTART_MAX_MS = 2000;
const BROWSER_MAX_NON_PROGRESS_RESTARTS = 5;
const BROWSER_MAX_CONSECUTIVE_ABORTS = 3;

let activeRec: SpeechRec | null = null;
let restartTimer: ReturnType<typeof setTimeout> | null = null;
let nonProgressRestarts = 0;
let consecutiveAborts = 0;
let dictationSeq = 0;
let syncingVoiceCleanup = false;

export function joinDictationText(prefix: string, suffix: string): string {
  const left = prefix.trim();
  const right = suffix.trim();
  return !left ? right : !right ? left : `${left} ${right}`;
}

function clearBrowserRestartTimer(): void {
  if (restartTimer !== null) {
    clearTimeout(restartTimer);
    restartTimer = null;
  }
}

function fatalSpeechError(event?: { error?: string; message?: string }): string | null {
  const code = typeof event?.error === "string" ? event.error.trim().toLowerCase() : "";
  if (!code || code === "no-speech" || code === "aborted") return null;
  if (code === "not-allowed") return "Microphone permission denied. Allow microphone access to dictate.";
  if (code === "audio-capture") return "No microphone detected. Check your audio input device.";
  if (code === "service-not-allowed") return "Speech recognition service is not allowed in this browser.";
  return event?.message?.trim() || `Speech recognition error (${code}).`;
}

function stopBrowserRec(abort = false): void {
  clearBrowserRestartTimer();
  nonProgressRestarts = 0;
  consecutiveAborts = 0;
  if (!activeRec) return;
  const rec = activeRec;
  activeRec = null;
  rec.onresult = null;
  rec.onerror = null;
  rec.onend = null;
  try { if (abort) rec.abort(); else rec.stop(); } catch { /* ignore */ }
}

function startBrowserRec(seq: number): void {
  if (typeof window === "undefined") return;
  const win = window as unknown as { SpeechRecognition?: new () => SpeechRec; webkitSpeechRecognition?: new () => SpeechRec };
  const Ctor = win.SpeechRecognition ?? win.webkitSpeechRecognition;
  if (!Ctor) return;
  try {
    const rec = new Ctor();
    rec.continuous = true;
    rec.interimResults = true;
    let runText = "";
    let fatal = false;
    let sawAbort = false;
    rec.onresult = (event) => {
      if (seq !== dictationSeq || activeRec !== rec) return;
      const parts: string[] = [];
      for (let i = 0; i < event.results.length; i += 1) {
        const chunk = event.results[i]?.[0]?.transcript?.trim();
        if (chunk) parts.push(chunk);
      }
      runText = parts.join(" ");
      if (runText) {
        nonProgressRestarts = 0;
        consecutiveAborts = 0;
      }
      const s = useDictationStore.getState();
      if (s.active && !s.paused) useDictationStore.setState({ interimText: joinDictationText(s.committedPrefix, runText) });
    };
    rec.onerror = (event) => {
      if (seq !== dictationSeq || activeRec !== rec) return;
      const code = typeof event?.error === "string" ? event.error.trim().toLowerCase() : "";
      if (code === "aborted") {
        sawAbort = true;
        consecutiveAborts += 1;
        if (consecutiveAborts < BROWSER_MAX_CONSECUTIVE_ABORTS) return;
        fatal = true;
        activeRec = null;
        rec.onresult = rec.onerror = rec.onend = null;
        useDictationStore.setState({ error: "Speech recognition aborted repeatedly. Check microphone access." });
        return;
      }
      const msg = fatalSpeechError(event);
      if (!msg) return;
      fatal = true;
      activeRec = null;
      rec.onresult = rec.onerror = rec.onend = null;
      useDictationStore.setState({ error: msg });
    };
    rec.onend = () => {
      if (seq !== dictationSeq || activeRec !== rec) return;
      activeRec = null;
      rec.onresult = rec.onerror = rec.onend = null;
      const s = useDictationStore.getState();
      if (fatal || !s.active || s.paused || s.error) return;
      if (runText) {
        const committed = joinDictationText(s.committedPrefix, runText);
        nonProgressRestarts = 0;
        consecutiveAborts = 0;
        if (committed !== s.committedPrefix || committed !== s.interimText) {
          useDictationStore.setState({ committedPrefix: committed, interimText: committed });
        }
      } else {
        if (!sawAbort) consecutiveAborts = 0;
        nonProgressRestarts += 1;
        if (nonProgressRestarts >= BROWSER_MAX_NON_PROGRESS_RESTARTS) {
          useDictationStore.setState({ error: "Speech recognition stopped responding. Tap the mic to try again." });
          return;
        }
      }
      const delay = runText
        ? BROWSER_RESTART_BASE_MS
        : Math.min(BROWSER_RESTART_BASE_MS * 2 ** Math.max(0, nonProgressRestarts - 1), BROWSER_RESTART_MAX_MS);
      clearBrowserRestartTimer();
      restartTimer = setTimeout(() => {
        restartTimer = null;
        if (seq !== dictationSeq) return;
        const cur = useDictationStore.getState();
        if (!cur.active || cur.paused || cur.error) return;
        startBrowserRec(seq);
      }, delay);
    };
    activeRec = rec;
    rec.start();
  } catch (err) {
    activeRec = null;
    clearBrowserRestartTimer();
    const detail = err instanceof Error && err.message.trim() ? err.message.trim() : "Speech recognition failed to start.";
    if (seq === dictationSeq && useDictationStore.getState().active) {
      useDictationStore.setState({ active: false, paused: false, mode: "idle", error: detail });
    }
  }
}

function startDaemonRec(threadId: string | null, seq: number): void {
  void useVoiceStore.getState().startListening(threadId === "new-thread" ? null : threadId, { autoDeliver: false, manualStop: true }).then((ok) => {
    if (ok || seq !== dictationSeq) return;
    const s = useDictationStore.getState();
    if (s.active && !s.paused && s.usedVoiceStore) {
      useDictationStore.setState({ error: useVoiceStore.getState().error || "Microphone capture stopped unexpectedly." });
    }
  });
}

function resolveTranscript(s: DictationState): string {
  if (s.usedVoiceStore && !s.paused) {
    const v = useVoiceStore.getState();
    const live = v.partialText.trim() || v.finalText.trim();
    if (live) return joinDictationText(s.committedPrefix, live);
  }
  return (s.interimText.trim() || s.committedPrefix.trim()).trim();
}

function cleanupOwnedVoiceStore(seq: number): void {
  const voice = useVoiceStore.getState();
  const patchVoice = (patch: Partial<ReturnType<typeof useVoiceStore.getState>>) => {
    syncingVoiceCleanup = true;
    try { useVoiceStore.setState(patch); } finally { syncingVoiceCleanup = false; }
  };
  const finish = () => {
    if (seq !== dictationSeq) return;
    const v = useVoiceStore.getState();
    if (v.autoDeliver && v.phase !== "idle") return;
    if (v.partialText || v.finalText || v.error || !v.autoDeliver || v.phase !== "idle") patchVoice({ partialText: "", finalText: "", error: null, autoDeliver: true, phase: "idle", vadActive: false, sessionContinuous: false });
  };
  if (voice.phase === "listening" || voice.activeSessionId !== null) {
    patchVoice({ partialText: "", finalText: "", error: null, autoDeliver: false });
    void voice.stopListening({ send: false, cancel: true }).then(finish, finish);
  } else finish();
}

const IDLE = { active: false, paused: false, mode: "idle" as DictationMode, threadId: null as string | null, committedPrefix: "", interimText: "", error: null as string | null, usedVoiceStore: false };

export const useDictationStore = create<DictationState>((set, get) => ({
  ...IDLE,

  startDictation(threadId, mode = "toggle") {
    if (useLiveVoiceCallStore.getState().active) return;
    const seq = ++dictationSeq;
    stopBrowserRec(true);
    const voice = useVoiceStore.getState();
    const useDaemon = voice.voiceEnabled && voice.modelReady && canSendPersonKey();
    set({ active: true, paused: false, mode, threadId, committedPrefix: "", interimText: "", error: null, usedVoiceStore: useDaemon });
    if (useDaemon) startDaemonRec(threadId, seq);
    else startBrowserRec(seq);
  },

  pauseDictation() {
    const s = get();
    if (!s.active || s.paused) return;
    const seq = ++dictationSeq;
    const committed = resolveTranscript(s);
    stopBrowserRec(false);
    set({ paused: true, committedPrefix: committed, interimText: committed, error: null });
    if (s.usedVoiceStore) cleanupOwnedVoiceStore(seq);
  },

  resumeDictation() {
    const s = get();
    if (!s.active || !s.paused) return;
    if (useLiveVoiceCallStore.getState().active) { get().cancelDictation(); return; }
    const seq = ++dictationSeq;
    stopBrowserRec(true);
    const voice = useVoiceStore.getState();
    const useDaemon = voice.voiceEnabled && voice.modelReady && canSendPersonKey();
    set({ paused: false, error: null, usedVoiceStore: useDaemon, interimText: s.committedPrefix });
    if (useDaemon) startDaemonRec(s.threadId, seq);
    else startBrowserRec(seq);
  },

  promoteToHold() { set((s) => (s.active ? { mode: "hold" } : s)); },
  setInterimText(interimText) { set({ interimText }); },

  stopDictation(onInsert) {
    const s = get();
    const seq = ++dictationSeq;
    const transcript = resolveTranscript(s);
    stopBrowserRec(false);
    set(IDLE);
    if (s.usedVoiceStore) cleanupOwnedVoiceStore(seq);
    if (transcript) onInsert?.(transcript);
    return transcript;
  },

  cancelDictation() {
    const s = get();
    const seq = ++dictationSeq;
    stopBrowserRec(true);
    set(IDLE);
    if (s.usedVoiceStore) cleanupOwnedVoiceStore(seq);
  },

  reset() { dictationSeq += 1; stopBrowserRec(true); set(IDLE); },
}));

useVoiceStore.subscribe((voice, prev) => {
  if (syncingVoiceCleanup) return;
  const d = useDictationStore.getState();
  if (!d.active || !d.usedVoiceStore || d.paused) return;
  if (voice.partialText !== prev.partialText || voice.finalText !== prev.finalText) {
    const combined = joinDictationText(d.committedPrefix, voice.partialText.trim() || voice.finalText.trim());
    if (combined && combined !== d.interimText) useDictationStore.setState({ interimText: combined });
  }
  if (voice.error && voice.error !== d.error) useDictationStore.setState({ error: voice.error });
});

useLiveVoiceCallStore.subscribe((state, prev) => {
  if (state.active && !prev.active && useDictationStore.getState().active) useDictationStore.getState().cancelDictation();
});
