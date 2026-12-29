import { create } from "zustand";
import { stopVoiceTts } from "../api/voiceBridge";

export interface LiveVoiceUiState {
  dockedExpanded: boolean;
  micMuted: boolean;
  speakerMuted: boolean;
  handedOffToPill: boolean;
  autoHandedOff: boolean;
  manualHandoffPending: boolean;
  mainWindowFocused: boolean;
  sessionStartedAt: number | null;

  toggleExpanded(): void;
  setMicMuted(muted: boolean): void;
  toggleSpeakerMuted(): void;
  setSpeakerMuted(muted: boolean): void;
  setMainWindowFocused(focused: boolean): void;
  handOffToPill(auto?: boolean): void;
  beginManualPopOut(): number | null;
  completeManualPopOut(token: number): boolean;
  failManualPopOut(token: number): boolean;
  cancelManualPopOut(): void;
  dockInApp(): void;
  ensureSessionStarted(now?: number): void;
  clearSession(): void;
  reset(): void;
}

function readInitialMainFocus(): boolean {
  if (typeof document === "undefined") return true;
  if (document.visibilityState === "hidden") return false;
  return typeof document.hasFocus === "function" ? document.hasFocus() : true;
}

const INITIAL_LIVE_VOICE_UI = {
  dockedExpanded: true,
  micMuted: false,
  speakerMuted: false,
  handedOffToPill: false,
  autoHandedOff: false,
  manualHandoffPending: false,
  sessionStartedAt: null as number | null,
};

let handoffSeq = 0;

/** Companion UI store for the docked `LiveVoiceHeader` and main <-> floating-pill handoff. */
export const useLiveVoiceUiStore = create<LiveVoiceUiState>((set, get) => ({
  ...INITIAL_LIVE_VOICE_UI,
  mainWindowFocused: readInitialMainFocus(),

  toggleExpanded() {
    set((state) => ({ dockedExpanded: !state.dockedExpanded }));
  },

  setMicMuted(micMuted) {
    set({ micMuted });
  },

  toggleSpeakerMuted() {
    set((state) => {
      const next = !state.speakerMuted;
      void stopVoiceTts(next);
      return { speakerMuted: next };
    });
  },

  setSpeakerMuted(speakerMuted) {
    set((state) => {
      if (speakerMuted !== state.speakerMuted) void stopVoiceTts(speakerMuted);
      return { speakerMuted };
    });
  },

  setMainWindowFocused(mainWindowFocused) {
    set({ mainWindowFocused });
  },

  handOffToPill(auto = false) { handoffSeq += 1; set({ handedOffToPill: true, autoHandedOff: auto, manualHandoffPending: false }); },
  beginManualPopOut() {
    if (get().manualHandoffPending || get().handedOffToPill) return null;
    handoffSeq += 1;
    set({ manualHandoffPending: true });
    return handoffSeq;
  },
  completeManualPopOut(token) {
    if (token !== handoffSeq || !get().manualHandoffPending) return false;
    handoffSeq += 1;
    set({ manualHandoffPending: false, handedOffToPill: true, autoHandedOff: false });
    return true;
  },
  failManualPopOut(token) {
    if (token !== handoffSeq || !get().manualHandoffPending) return false;
    handoffSeq += 1;
    set({ manualHandoffPending: false });
    return true;
  },
  cancelManualPopOut() {
    if (!get().manualHandoffPending) return;
    handoffSeq += 1;
    set({ manualHandoffPending: false });
  },
  dockInApp() { handoffSeq += 1; set({ handedOffToPill: false, autoHandedOff: false, manualHandoffPending: false }); },

  ensureSessionStarted(now = Date.now()) {
    set((state) =>
      state.sessionStartedAt === null ? { sessionStartedAt: now } : state,
    );
  },

  clearSession() {
    handoffSeq += 1;
    set({
      micMuted: false,
      handedOffToPill: false,
      autoHandedOff: false,
      manualHandoffPending: false,
      sessionStartedAt: null,
    });
  },

  reset() {
    handoffSeq += 1;
    set({ ...INITIAL_LIVE_VOICE_UI, mainWindowFocused: readInitialMainFocus() });
  },
}));
