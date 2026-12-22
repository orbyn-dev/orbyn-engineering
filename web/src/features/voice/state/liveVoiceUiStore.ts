import { create } from "zustand";

export interface LiveVoiceUiState {
  dockedExpanded: boolean;
  micMuted: boolean;
  speakerMuted: boolean;
  handedOffToPill: boolean;
  autoHandedOff: boolean;
  sessionStartedAt: number | null;

  toggleExpanded(): void;
  setMicMuted(muted: boolean): void;
  toggleSpeakerMuted(): void;
  setSpeakerMuted(muted: boolean): void;
  handOffToPill(auto?: boolean): void;
  dockInApp(): void;
  ensureSessionStarted(now?: number): void;
  clearSession(): void;
  reset(): void;
}

const INITIAL_LIVE_VOICE_UI = {
  dockedExpanded: true,
  micMuted: false,
  speakerMuted: false,
  handedOffToPill: false,
  autoHandedOff: false,
  sessionStartedAt: null as number | null,
};

/** Companion UI store for the docked `LiveVoiceHeader` and main <-> floating-pill handoff. */
export const useLiveVoiceUiStore = create<LiveVoiceUiState>((set) => ({
  ...INITIAL_LIVE_VOICE_UI,

  toggleExpanded() {
    set((state) => ({ dockedExpanded: !state.dockedExpanded }));
  },

  setMicMuted(micMuted) {
    set({ micMuted });
  },

  toggleSpeakerMuted() {
    set((state) => ({ speakerMuted: !state.speakerMuted }));
  },

  setSpeakerMuted(speakerMuted) {
    set({ speakerMuted });
  },

  handOffToPill(auto = false) {
    set({ handedOffToPill: true, autoHandedOff: auto });
  },

  dockInApp() {
    set({ handedOffToPill: false, autoHandedOff: false });
  },

  ensureSessionStarted(now = Date.now()) {
    set((state) =>
      state.sessionStartedAt === null ? { sessionStartedAt: now } : state,
    );
  },

  clearSession() {
    set({
      micMuted: false,
      handedOffToPill: false,
      autoHandedOff: false,
      sessionStartedAt: null,
    });
  },

  reset() {
    set({ ...INITIAL_LIVE_VOICE_UI });
  },
}));
