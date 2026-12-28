import { create } from "zustand";
import { canSendPersonKey } from "../../../api/personKey";
import { useLiveVoiceCallStore } from "./liveVoiceCallStore";
import { useVoiceStore } from "./voiceStore";

export type DictationMode = "idle" | "toggle" | "hold";

export interface DictationState {
  active: boolean;
  starting: boolean;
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
  stopDictation(onInsert?: (text: string) => void): void;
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
const INTERRUPTED_CAPTURE = "Microphone capture was interrupted. Check the text before inserting it.";

let activeRec: SpeechRec | null = null;
let releasePermissionListener: (() => void) | null = null;
let restartTimer: ReturnType<typeof setTimeout> | null = null;
let nonProgressRestarts = 0;
let consecutiveAborts = 0;
let dictationSeq = 0;
let syncingVoiceCleanup = false;
let switchingToDictation = false;
let switchSeq = 0;

export async function switchLiveCallToDictation(threadId: string): Promise<void> {
  if (switchingToDictation) return;
  switchingToDictation = true;
  const seq = ++switchSeq;
  const startHash = typeof window !== "undefined" ? window.location.hash : null;
  try {
    await useLiveVoiceCallStore.getState().stopCall();
  } catch {
    return;
  } finally {
    if (seq === switchSeq) switchingToDictation = false;
  }
  if (seq !== switchSeq) return;
  if (typeof window !== "undefined" && window.location.hash !== startHash) return;
  if (useLiveVoiceCallStore.getState().active) return;
  useDictationStore.getState().startDictation(threadId);
}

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

function detachBrowserRec(rec: SpeechRec): void {
  releasePermissionListener?.();
  releasePermissionListener = null;
  activeRec = null;
  rec.onresult = rec.onerror = rec.onend = null;
}

function stopBrowserRec(abort = false): void {
  clearBrowserRestartTimer();
  nonProgressRestarts = 0;
  consecutiveAborts = 0;
  if (!activeRec) return;
  const rec = activeRec;
  detachBrowserRec(rec);
  try { if (abort) rec.abort(); else rec.stop(); } catch { /* ignore */ }
}

function failBrowserRec(error: string): void {
  stopBrowserRec(true);
  if (pending) pending.complete(error);
  else useDictationStore.setState({ active: false, paused: false, mode: "idle", error });
}

// Some browsers never report a recognition error for a blocked microphone.
// Check after synchronous start so the user gesture still reaches the recognizer.
async function checkBrowserPermission(seq: number, rec: SpeechRec): Promise<void> {
  let permission: PermissionStatus | undefined;
  try {
    permission = await navigator.permissions?.query({ name: "microphone" });
  } catch {
    return; // The browser may support recognition but not this permission query.
  }
  if (!permission || seq !== dictationSeq || activeRec !== rec) return;
  // The prompt can still be open when query resolves, or access may be revoked mid-draft.
  const check = () => {
    if (permission.state === "denied" && seq === dictationSeq && activeRec === rec) {
      rec.onerror?.({ error: "not-allowed" });
    }
  };
  if (permission.state !== "denied" && typeof permission.addEventListener === "function") {
    permission.addEventListener("change", check);
    releasePermissionListener = () => permission.removeEventListener("change", check);
  }
  check();
}

function startBrowserRec(seq: number): void {
  if (typeof window === "undefined") return;
  const win = window as unknown as { SpeechRecognition?: new () => SpeechRec; webkitSpeechRecognition?: new () => SpeechRec };
  const Ctor = win.SpeechRecognition ?? win.webkitSpeechRecognition;
  if (!Ctor) {
    useDictationStore.setState({ active: false, paused: false, mode: "idle", error: "Speech recognition is unavailable in this browser." });
    return;
  }
  try {
    const rec = new Ctor();
    rec.continuous = true;
    rec.interimResults = true;
    let runText = "";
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
        if (pending) {
          failBrowserRec(INTERRUPTED_CAPTURE);
          return;
        }
        sawAbort = true;
        consecutiveAborts += 1;
        if (consecutiveAborts < BROWSER_MAX_CONSECUTIVE_ABORTS) return;
        failBrowserRec("Speech recognition aborted repeatedly. Check microphone access.");
        return;
      }
      const msg = fatalSpeechError(event);
      if (msg) failBrowserRec(msg);
    };
    rec.onend = () => {
      if (seq !== dictationSeq || activeRec !== rec) return;
      detachBrowserRec(rec);
      const s = useDictationStore.getState();
      if (pending) { pending.complete(sawAbort ? INTERRUPTED_CAPTURE : undefined); return; }
      if (!s.active || s.paused || s.error) return;
      // The recognizer can end before the user releases the shortcut. An aborted
      // segment must not become a committed prefix on the next automatic restart.
      if (sawAbort && runText) { failBrowserRec(INTERRUPTED_CAPTURE); return; }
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
          failBrowserRec("Speech recognition stopped responding. Check your microphone.");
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
    void checkBrowserPermission(seq, rec);
  } catch (err) {
    const detail = err instanceof Error && err.message.trim() ? err.message.trim() : "Speech recognition failed to start.";
    if (seq === dictationSeq && useDictationStore.getState().active) {
      failBrowserRec(detail);
    }
  }
}

let daemonStart: Promise<boolean> | null = null;

function startDaemonRec(seq: number): void {
  // A thread_id asks Core to route final speech to a run. The composer alone owns the draft.
  daemonStart = useVoiceStore.getState().startListening(null, { autoDeliver: false, manualStop: true });
  void daemonStart.then((ok) => {
    if (seq !== dictationSeq) return;
    daemonStart = null;
    if (ok) {
      useDictationStore.setState({ starting: false });
      return;
    }
    const s = useDictationStore.getState();
    if (s.active && !s.paused && s.usedVoiceStore) {
      // A rejected draft belongs to the inline bar, not the shared live header.
      const voice = useVoiceStore.getState();
      const error = voice.error || "Microphone capture stopped unexpectedly.";
      if (voice.phase === "idle" && voice.error) voice.setError(null);
      if (pending) pending.complete(error);
      else useDictationStore.setState({ active: false, starting: false, mode: "idle", usedVoiceStore: false, error });
    }
  });
}

function resolveTranscript(s: DictationState): string {
  if (s.usedVoiceStore && !s.paused) {
    const v = useVoiceStore.getState();
    const live = !v.autoDeliver && (v.partialText.trim() || v.finalText.trim());
    if (live) return joinDictationText(s.committedPrefix, live);
  }
  return (s.interimText.trim() || s.committedPrefix.trim()).trim();
}

function cleanupOwnedVoiceStore(seq: number): void {
  const voice = useVoiceStore.getState();
  if (voice.autoDeliver) return;
  const patchVoice = (patch: Partial<ReturnType<typeof useVoiceStore.getState>>) => {
    syncingVoiceCleanup = true;
    try { useVoiceStore.setState(patch); } finally { syncingVoiceCleanup = false; }
  };
  const finish = () => {
    if (seq !== dictationSeq) return;
    const v = useVoiceStore.getState();
    if (v.autoDeliver) return;
    patchVoice({ partialText: "", finalText: "", error: null, autoDeliver: true, phase: "idle", vadActive: false, sessionContinuous: false });
  };
  if (voice.phase === "listening" || voice.activeSessionId !== null) {
    patchVoice({ partialText: "", finalText: "", error: null, autoDeliver: false });
    void voice.stopListening({ send: false, cancel: true }).then(finish, finish);
  } else finish();
}

// Core allows 3.5 seconds for final recognition. Leave room for transport and
// keep the last usable text available for explicit insertion if it never returns.
const FINISH_TIMEOUT_MS = 5000;
type Finish = {
  pause: boolean;
  insert?: (text: string) => void;
  complete(error?: string): void;
  timer?: ReturnType<typeof setTimeout>;
};
let pending: Finish | null = null;

function discardPending(): void {
  if (pending) clearTimeout(pending.timer);
  pending = null;
}

function finishSegment(pause: boolean, insert?: (text: string) => void): void {
  if (pending) {
    if (pending.pause && !pause) {
      pending.pause = false;
      pending.insert = insert;
    }
    return;
  }
  const state = useDictationStore.getState();
  if (!state.threadId) return;
  const seq = dictationSeq;
  clearBrowserRestartTimer();
  let final = "";
  const complete = (error?: string) => {
    if (seq !== dictationSeq || !pending) return;
    const request = pending;
    discardPending();
    const current = useDictationStore.getState();
    const text = final ? joinDictationText(state.committedPrefix, final) : current.interimText.trim() || resolveTranscript(current);
    dictationSeq += 1;
    stopBrowserRec(true);
    if (state.usedVoiceStore && !state.paused) cleanupOwnedVoiceStore(dictationSeq);
    if (error) {
      useDictationStore.setState({ ...IDLE, threadId: state.threadId, interimText: text, error });
    } else if (request.pause) {
      useDictationStore.setState({ paused: true, usedVoiceStore: false, committedPrefix: text, interimText: text });
    } else {
      useDictationStore.setState(IDLE);
      if (text) request.insert?.(text);
    }
  };
  const deadline = () => setTimeout(() => complete("Dictation timed out. Check the text before inserting it."), FINISH_TIMEOUT_MS);
  pending = { pause, insert, complete, timer: state.starting ? undefined : deadline() };
  if (state.paused || state.error) complete();
  else if (state.usedVoiceStore) {
    const stop = async () => {
      if (daemonStart) await daemonStart;
      if (seq !== dictationSeq || !pending) return;
      pending.timer ??= deadline();
      const voice = useVoiceStore.getState();
      if (voice.autoDeliver || (voice.phase !== "listening" && !voice.activeSessionId)) { complete(voice.error ?? undefined); return; }
      const ok = await voice.stopListening({ send: false, onDraftFinal: (text) => { final = text; } });
      const error = useVoiceStore.getState().error;
      if (!ok || error) complete(error || "Dictation could not finish.");
      else complete(final ? undefined : "No final transcript arrived. Check the text before inserting it.");
    };
    void stop();
  } else if (activeRec) {
    try { activeRec.stop(); } catch { complete("Dictation could not finish."); }
  } else complete();
}

const IDLE = { active: false, starting: false, paused: false, mode: "idle" as DictationMode, threadId: null as string | null, committedPrefix: "", interimText: "", error: null as string | null, usedVoiceStore: false };

export const useDictationStore = create<DictationState>((set, get) => ({
  ...IDLE,

  startDictation(threadId, mode = "toggle") {
    if (useLiveVoiceCallStore.getState().active) return;
    if (get().active) get().cancelDictation();
    const seq = ++dictationSeq;
    stopBrowserRec(true);
    const voice = useVoiceStore.getState();
    const useDaemon = voice.voiceEnabled && voice.modelReady && canSendPersonKey();
    set({ active: true, paused: false, mode, threadId, committedPrefix: "", interimText: "", error: null, starting: useDaemon, usedVoiceStore: useDaemon });
    if (useDaemon) startDaemonRec(seq);
    else startBrowserRec(seq);
  },

  pauseDictation() {
    const s = get();
    if (!s.active || s.paused) return;
    finishSegment(true);
  },

  resumeDictation() {
    const s = get();
    if (!s.active || !s.paused) return;
    if (useLiveVoiceCallStore.getState().active) { get().cancelDictation(); return; }
    const seq = ++dictationSeq;
    stopBrowserRec(true);
    const voice = useVoiceStore.getState();
    const useDaemon = voice.voiceEnabled && voice.modelReady && canSendPersonKey();
    set({ paused: false, error: null, starting: useDaemon, usedVoiceStore: useDaemon, interimText: s.committedPrefix });
    if (useDaemon) startDaemonRec(seq);
    else startBrowserRec(seq);
  },

  promoteToHold() { set((s) => (s.active ? { mode: "hold" } : s)); },
  setInterimText(interimText) { set({ interimText }); },

  stopDictation(onInsert) { finishSegment(false, onInsert); },

  cancelDictation() {
    discardPending();
    const s = get();
    const seq = ++dictationSeq;
    stopBrowserRec(true);
    set(IDLE);
    if (s.usedVoiceStore) cleanupOwnedVoiceStore(seq);
  },

  reset() { discardPending(); dictationSeq += 1; switchSeq += 1; switchingToDictation = false; stopBrowserRec(true); set(IDLE); },
}));

useVoiceStore.subscribe((voice, prev) => {
  if (syncingVoiceCleanup || voice.autoDeliver) return;
  const d = useDictationStore.getState();
  if (!d.active || !d.usedVoiceStore || d.paused) return;
  if (voice.partialText !== prev.partialText || voice.finalText !== prev.finalText) {
    const segment = voice.partialText.trim() || voice.finalText.trim();
    if (segment) useDictationStore.setState({ interimText: joinDictationText(d.committedPrefix, segment) });
  }
  if (voice.error && voice.error !== d.error) useDictationStore.setState({ error: voice.error });
});

useLiveVoiceCallStore.subscribe((state, prev) => {
  if (state.active && !prev.active && useDictationStore.getState().active) useDictationStore.getState().cancelDictation();
});
