import { create } from "zustand";
import { ApiFailure, api } from "../../../api/client";
import type { LiveTalkerProvider, LiveTalkerStatus, LiveTalkerStreamEvent, VoiceCatalogPreset, VoiceEngineKind, VoiceTurnNoticeKind } from "../../../api/types";
import { CURATED_VOICE_PRESETS } from "../../../product/voice/voiceCatalog";
import type { BotState } from "../../crew";
import { isDesktopLiveCaptureAvailable, setDesktopLiveCaptureMuted, setDesktopLiveCaptureSpeaking, startDesktopLiveCapture, stopDesktopLiveCapture } from "../api/voiceBridgeDesktop";
import {
  VOICE_LANGUAGE_OPTIONS, VOICE_SPEED_MAX, VOICE_SPEED_MIN, VOICE_SPEED_STEP,
  clampVoiceSpeed, formatVoiceSpeed, languageLabelFor, localeForLanguage,
  readLiveVoicePrefs, writeLiveVoicePrefs, type StoredLiveVoicePrefs, type VoiceLanguageOption,
} from "./liveVoiceCallPrefs";
import { useLiveVoiceUiStore } from "./liveVoiceUiStore";
import { useVoiceStore } from "./voiceStore";

export {
  CURATED_VOICE_PRESETS, VOICE_LANGUAGE_OPTIONS, VOICE_SPEED_MAX, VOICE_SPEED_MIN, VOICE_SPEED_STEP,
  clampVoiceSpeed, formatVoiceSpeed, languageLabelFor, localeForLanguage, type VoiceLanguageOption,
};

export type LiveCallStatus = "idle" | "connecting" | "listening" | "waiting_for_more" | "thinking" | "working_in_background" | "speaking" | "error";

export interface LiveCallTurnNotice {
  kind: VoiceTurnNoticeKind;
  message: string;
}

export function botStateForLiveCall(status: LiveCallStatus, micMuted: boolean): BotState {
  if (status === "error") return "failed";
  if (micMuted) return "idle";
  if (status === "thinking") return "thinking";
  if (status === "speaking" || status === "working_in_background") return "working";
  return status === "listening" || status === "waiting_for_more" || status === "connecting" ? "waiting" : "idle";
}

function errorText(failure: unknown): string {
  if (failure instanceof ApiFailure && failure.message.trim()) return failure.message.trim();
  if (failure instanceof Error && failure.message.trim()) return failure.message.trim();
  if (typeof failure === "string" && failure.trim()) return failure.trim();
  return "Live voice session could not be started.";
}

let activeAudio: HTMLAudioElement | null = null;
let previewTimer: ReturnType<typeof setTimeout> | null = null;
let previewToken = 0;
let callSeq = 0;
let liveStatusSeq = 0;
let muteSeq = 0;
let mountedOverlays = 0;
let liveStreamAbort: AbortController | null = null;
let stopLiveStreamFn: (() => void) | null = null;
let assistantCaptionFinal = true;
let desktopCaptureActive = false;
let lastDesktopSpeaking = false;

function syncDesktopSpeaking(speaking: boolean): void {
  const next = desktopCaptureActive && speaking;
  if (next === lastDesktopSpeaking) return;
  lastDesktopSpeaking = next;
  if (isDesktopLiveCaptureAvailable()) void setDesktopLiveCaptureSpeaking(next).catch(() => undefined);
}
// Both stop commands are global. Never let a replacement start overtake one.
let pendingRelease: Promise<void> | null = null;
let pendingStart: Promise<void> | null = null;
function stopDesktopCaptureSafe(stopService = false): Promise<void> {
  desktopCaptureActive = false;
  lastDesktopSpeaking = false;
  if (!stopService && !isDesktopLiveCaptureAvailable()) return pendingRelease ?? Promise.resolve();
  const release = Promise.all([
    pendingRelease,
    isDesktopLiveCaptureAvailable() ? stopDesktopLiveCapture().catch(() => undefined) : null,
    stopService && typeof api.voiceLiveStop === "function" ? api.voiceLiveStop().catch(() => undefined) : null,
  ]).then(() => { if (pendingRelease === release) pendingRelease = null; });
  pendingRelease = release;
  return release;
}

// Both Start commands replace the current owner. An old request can execute
// after hangup, so a redial must wait through its completion and cleanup.
// Bound the UI wait without granting ownership to an overlapping operation.
async function waitForPreviousCall(): Promise<boolean> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const timeout = new Promise<false>((resolve) => { timer = setTimeout(() => resolve(false), 15_000); });
  try {
    while (pendingStart || pendingRelease) {
      if (await Promise.race([pendingStart ?? pendingRelease, timeout]) === false) return false;
    }
    return true;
  } finally { clearTimeout(timer); }
}

async function resolvePersistedCapturePrefs(): Promise<{ engine: VoiceEngineKind | null; locale: string | null; turnEndSilenceMs: number | null }> {
  let { voiceEngine: engine, voiceLocale: locale, turnEndSilenceMs } = useVoiceStore.getState();
  if ((engine === null || turnEndSilenceMs === null) && typeof api.voiceConfig === "function") {
    try {
      const cfg = await api.voiceConfig();
      engine ??= cfg.engine ?? null;
      locale ??= cfg.locale ?? null;
      turnEndSilenceMs ??= cfg.turn_end_silence_ms ?? null;
    } catch { /* fallback to hydrated values */ }
  }
  return { engine, locale, turnEndSilenceMs };
}

function teardownLiveStream(): void {
  if (stopLiveStreamFn) { const stop = stopLiveStreamFn; stopLiveStreamFn = null; stop(); }
  if (liveStreamAbort) { liveStreamAbort.abort(); liveStreamAbort = null; }
  assistantCaptionFinal = true;
}

function clearLegacyVoiceArtifacts(): void {
  const voice = useVoiceStore.getState();
  if (voice.error || voice.partialText || voice.finalText || voice.phase !== "idle" || voice.paused || voice.pillOpen || !voice.autoDeliver) {
    useVoiceStore.setState({ pillOpen: false, phase: "idle", paused: false, vadActive: false, partialText: "", finalText: "", error: null, autoDeliver: true });
  }
}

function stopPreviewPlayback(): void {
  previewToken += 1;
  if (previewTimer !== null) { clearTimeout(previewTimer); previewTimer = null; }
  if (activeAudio) {
    try { activeAudio.pause(); activeAudio.currentTime = 0; } catch { /* ignore */ }
    activeAudio = null;
  }
  if (typeof window !== "undefined" && typeof window.speechSynthesis?.cancel === "function") {
    try { window.speechSynthesis.cancel(); } catch { /* ignore */ }
  }
}

export interface LiveVoiceCallState {
  active: boolean;
  status: LiveCallStatus;
  sessionId: string | null;
  threadId: string | null;
  provider: LiveTalkerProvider;
  providerExplicit: boolean;
  keyConfigured: boolean;
  liveStatusLoaded: boolean;
  liveStatusError: string | null;
  micMuted: boolean;
  startedAt: number | null;
  voiceId: string;
  speed: number;
  language: string;
  userCaption: string;
  assistantCaption: string;
  turnNotice: LiveCallTurnNotice | null;
  error: string | null;
  pickerOpen: boolean;
  catalog: VoiceCatalogPreset[];
  catalogLoaded: boolean;
  previewingVoiceId: string | null;
  loadCatalog(): Promise<VoiceCatalogPreset[]>;
  refreshLiveStatus(expectedProvider?: LiveTalkerProvider): Promise<LiveTalkerStatus | null>;
  startCall(opts?: { threadId?: string; provider?: LiveTalkerProvider }): Promise<boolean>;
  stopCall(): Promise<void>;
  toggleMute(): Promise<boolean>;
  interrupt(): Promise<boolean>;
  registerOverlayMount(): () => void;
  setVoiceId(voiceId: string): void;
  setSpeed(speed: number): void;
  setLanguage(language: string): void;
  hydrateProvider(provider: LiveTalkerProvider): void;
  setProvider(provider: LiveTalkerProvider): void;
  setPickerOpen(open: boolean): void;
  setStatus(status: LiveCallStatus): void;
  setCaptions(patch: { user?: string; assistant?: string }): void;
  togglePreview(voiceId: string): Promise<void>;
  stopPreview(): void;
  reset(): void;
}

const baseState = (stored: StoredLiveVoicePrefs) => ({
  active: false, status: "idle" as LiveCallStatus, sessionId: null as string | null, threadId: null as string | null,
  provider: "local_hybrid" as LiveTalkerProvider, providerExplicit: false, keyConfigured: false,
  liveStatusLoaded: false, liveStatusError: null as string | null, micMuted: false, startedAt: null as number | null,
  voiceId: stored.voiceId ?? "sage", speed: stored.speed ?? 1.0, language: stored.language ?? "auto",
  userCaption: "", assistantCaption: "", turnNotice: null as LiveCallTurnNotice | null, error: null as string | null,
  pickerOpen: false, catalog: [...CURATED_VOICE_PRESETS], catalogLoaded: false, previewingVoiceId: null as string | null,
});

function resetEndedCall(
  set: (partial: Partial<LiveVoiceCallState>) => void,
  extra?: Partial<LiveVoiceCallState>,
): void {
  teardownLiveStream();
  void stopDesktopCaptureSafe();
  useLiveVoiceUiStore.getState().clearSession();
  clearLegacyVoiceArtifacts();
  set({ active: false, status: "idle", sessionId: null, threadId: null, micMuted: false, startedAt: null, userCaption: "", assistantCaption: "", turnNotice: null, pickerOpen: false, previewingVoiceId: null, ...extra });
}

function applyLiveStreamEvent(
  event: LiveTalkerStreamEvent,
  set: (partial: Partial<LiveVoiceCallState> | ((s: LiveVoiceCallState) => Partial<LiveVoiceCallState> | LiveVoiceCallState)) => void,
  get: () => LiveVoiceCallState,
): void {
  if (event.type === "status") {
    const live = event.status;
    const cur = get();
    if (!live.active && !live.error && cur.active && cur.status !== "connecting" && cur.status !== "error") {
      resetEndedCall(set, { provider: live.provider, keyConfigured: live.key_configured, liveStatusLoaded: true, liveStatusError: null });
      return;
    }
    set((s) => ({
      provider: live.provider, keyConfigured: live.key_configured, liveStatusLoaded: true, liveStatusError: null,
      micMuted: live.active ? Boolean(live.muted) : s.micMuted,
      sessionId: live.active ? (live.session_id ?? s.sessionId) : s.sessionId,
      assistantCaption: !s.assistantCaption && live.last_announcement ? live.last_announcement : s.assistantCaption,
      status: live.error ? "error" : live.active && s.status === "connecting" ? "listening" : s.status,
      error: live.error ?? s.error,
      ...(live.error ? { turnNotice: null } : {}),
    }));
  } else if (event.type === "speaking") {
    set((s) => (s.active && s.status !== "error" ? { status: "speaking", turnNotice: null } : s));
  } else if (event.type === "listening") {
    set((s) => (s.active ? { status: "listening", error: null, turnNotice: null } : s));
  } else if (event.type === "user_transcript") {
    set((s) => (s.active ? { userCaption: event.text, status: !s.micMuted && s.status !== "error" ? (event.is_final ? "thinking" : "listening") : s.status } : s));
  } else if (event.type === "assistant_text") {
    set((s) => {
      if (!s.active) return s;
      const next = event.is_final ? event.text : assistantCaptionFinal ? event.text : `${s.assistantCaption}${event.text}`;
      assistantCaptionFinal = event.is_final;
      // Cloud transports keep their existing signal. Local captions can arrive
      // before synthesis or without an available audio output.
      const status = s.provider === "local_hybrid" || s.status === "error" ? s.status : "speaking";
      return { assistantCaption: next, status, ...(event.is_final ? { turnNotice: null } : {}) };
    });
  } else if (event.type === "turn_notice") {
    set((s) => {
      if (!s.active) return s;
      const msg = event.message.trim();
      const notice = msg ? { kind: event.kind, message: msg } : null;
      if (event.kind === "thinking") return { status: "thinking", error: null, turnNotice: null };
      if (event.kind === "waiting_for_more") return { status: "waiting_for_more", error: null };
      if (event.kind === "working_in_background") return { status: "working_in_background", turnNotice: notice, error: null };
      return { turnNotice: notice, error: null, status: s.status === "error" ? "listening" : s.status };
    });
  } else if (event.type === "barged_in" || event.type === "stopped_by_voice") {
    assistantCaptionFinal = true;
    set((s) => (s.active && s.status !== "error" ? { status: "listening", turnNotice: null } : s));
  } else if (event.type === "muted") {
    set((s) => (s.active ? { micMuted: event.muted, status: !event.muted && s.status === "idle" ? "listening" : s.status } : s));
  } else if (event.type === "error") {
    set((s) => (s.active ? { status: "error", error: event.message.trim() || "Live voice session error.", turnNotice: null } : s));
  } else if (event.type === "closed") {
    if (get().status === "error") { teardownLiveStream(); void stopDesktopCaptureSafe(); set({ sessionId: null }); }
    else resetEndedCall(set);
  }
}

function attachLiveStream(
  seq: number,
  set: (partial: Partial<LiveVoiceCallState> | ((s: LiveVoiceCallState) => Partial<LiveVoiceCallState> | LiveVoiceCallState)) => void,
  get: () => LiveVoiceCallState,
): void {
  teardownLiveStream();
  if (typeof api.subscribeVoiceLiveStream !== "function") return;
  const controller = new AbortController();
  liveStreamAbort = controller;
  stopLiveStreamFn = api.subscribeVoiceLiveStream(
    {
      onEvent: (event) => { if (seq === callSeq && liveStreamAbort === controller) applyLiveStreamEvent(event, set, get); },
      onError: (failure) => { if (seq === callSeq && !controller.signal.aborted) set((s) => (s.active ? { status: "error", error: errorText(failure), turnNotice: null } : s)); },
      onClose: () => {
        if (seq !== callSeq || controller.signal.aborted) return;
        if (liveStreamAbort === controller) { liveStreamAbort = null; stopLiveStreamFn = null; }
        void get().refreshLiveStatus().then((live) => {
          if (seq !== callSeq) return;
          const cur = get();
          if (!cur.active || cur.status === "error") return;
          if (!live || !live.active) {
            resetEndedCall(set, live?.error ? { active: true, status: "error", error: live.error } : undefined);
          }
        });
      },
    },
    controller.signal,
  );
}

export const useLiveVoiceCallStore = create<LiveVoiceCallState>((set, get) => ({
  ...baseState(readLiveVoicePrefs()),

  async loadCatalog() {
    if (typeof api.voiceCatalog !== "function") {
      set({ catalog: [...CURATED_VOICE_PRESETS], catalogLoaded: true });
      return [...CURATED_VOICE_PRESETS];
    }
    try {
      const res = await api.voiceCatalog();
      const voices = Array.isArray(res?.voices) && res.voices.length > 0 ? res.voices : [...CURATED_VOICE_PRESETS];
      set({ catalog: voices, catalogLoaded: true });
      return voices;
    } catch {
      const fallback = [...CURATED_VOICE_PRESETS];
      set({ catalog: fallback, catalogLoaded: true });
      return fallback;
    }
  },

  async refreshLiveStatus(expectedProvider) {
    if (get().status === "connecting" || pendingStart) return null;
    const seq = ++liveStatusSeq;
    if (pendingRelease) await pendingRelease;
    if (seq !== liveStatusSeq) return null;
    if (typeof api.voiceLiveStatus !== "function") {
      if (typeof api.voiceConfig === "function") {
        try {
          const cfg = await api.voiceConfig();
          if (seq === liveStatusSeq && cfg.live_provider && (!expectedProvider || cfg.live_provider === expectedProvider)) {
            set((s) => (s.active || (s.providerExplicit && !expectedProvider) ? s : { provider: cfg.live_provider, keyConfigured: cfg.live_provider === "local_hybrid" }));
          }
        } catch { /* ignore */ }
      }
      return null;
    }
    try {
      const live = await api.voiceLiveStatus();
      if (seq !== liveStatusSeq) return null;
      if (expectedProvider && live.provider !== expectedProvider) return null;
      set((s) => {
        if (!live.active && !expectedProvider && s.providerExplicit && live.provider !== s.provider) return s;
        return {
          provider: live.provider,
          providerExplicit: expectedProvider ? false : s.providerExplicit,
          keyConfigured: live.key_configured,
          liveStatusLoaded: true,
          liveStatusError: live.error ?? null,
          active: live.active || s.active,
          micMuted: live.active ? Boolean(live.muted) : s.micMuted,
          sessionId: live.active ? (live.session_id ?? s.sessionId) : s.active ? s.sessionId : null,
          threadId: live.active ? (live.thread_id ?? s.threadId) : s.threadId,
          status: live.error ? "error" : live.active ? (s.status === "idle" ? "listening" : s.status) : s.active ? s.status : "idle",
          assistantCaption: live.last_announcement ?? s.assistantCaption,
          error: live.error ?? (live.active ? null : s.error),
        };
      });
      return live;
    } catch (failure: unknown) {
      if (seq === liveStatusSeq) set({ liveStatusError: errorText(failure) });
      return null;
    }
  },

  async startCall(opts) {
    const seq = ++callSeq;
    liveStatusSeq += 1;
    muteSeq += 1;
    teardownLiveStream();
    const s = get();
    const explicitProvider = opts?.provider ?? (s.providerExplicit ? s.provider : undefined);
    const threadId = opts?.threadId?.trim() || undefined;
    const locale = localeForLanguage(s.language);
    set({ active: true, status: "connecting", sessionId: null, threadId: threadId ?? null, ...(explicitProvider ? { provider: explicitProvider } : {}), micMuted: false, turnNotice: null, error: null, startedAt: s.startedAt ?? Date.now(), userCaption: "", assistantCaption: "" });
    const voice = useVoiceStore.getState();
    if (voice.phase !== "idle" || voice.activeSessionId !== null || voice.paused || voice.error || voice.pillOpen) {
      await voice.closePill().catch(() => undefined);
    }
    if (seq !== callSeq) return false;
    if (typeof api.voiceLiveStart !== "function") {
      set({ active: true, status: "error", sessionId: null, error: "Live voice endpoint is unavailable." });
      return false;
    }
    let endStart: (() => void) | undefined;
    try {
      const desktopCapture = isDesktopLiveCaptureAvailable();
      const persisted = desktopCapture ? await resolvePersistedCapturePrefs() : null;
      if (seq !== callSeq) return false;
      if ((pendingStart || pendingRelease) && !await waitForPreviousCall()) {
        if (seq === callSeq) set({ status: "error", error: "The previous call is still closing. Try again shortly." });
        return false;
      }
      if (seq !== callSeq) return false;
      pendingStart = new Promise<void>((resolve) => { endStart = resolve; });
      const res = await api.voiceLiveStart({ ...(explicitProvider ? { provider: explicitProvider } : {}), ...(threadId ? { thread_id: threadId } : {}), ...(locale ? { locale } : {}), voice_name: s.voiceId, tts_rate: s.speed, ...(desktopCapture ? { external_audio: true } : {}) });
      if (seq !== callSeq) {
        if (res.active) void stopDesktopCaptureSafe(true);
        return false;
      }
      if (!res.active || res.error) {
        void stopDesktopCaptureSafe(res.active);
        set({ active: true, status: "error", sessionId: null, provider: res.provider, keyConfigured: res.key_configured, micMuted: false, error: res.error ?? "Live voice session could not be started." });
        return false;
      }
      const sessionId = res.session_id ?? "live-session";
      if (desktopCapture) {
        try {
          desktopCaptureActive = true;
          lastDesktopSpeaking = false;
          await startDesktopLiveCapture({ sessionId, provider: res.provider, engine: persisted?.engine ?? null, locale: locale ?? res.locale ?? persisted?.locale ?? null, turnEndSilenceMs: persisted?.turnEndSilenceMs ?? null });
        } catch (captureErr: unknown) {
          void stopDesktopCaptureSafe(true);
          if (seq !== callSeq) return false;
          set({ active: true, status: "error", sessionId: null, provider: res.provider, keyConfigured: res.key_configured, micMuted: false, error: errorText(captureErr) });
          return false;
        }
        if (seq !== callSeq) {
          void stopDesktopCaptureSafe(true);
          return false;
        }
      }
      set({
        active: true, status: "listening", sessionId,
        provider: res.provider, keyConfigured: res.key_configured, liveStatusLoaded: true, liveStatusError: null,
        micMuted: Boolean(res.muted), assistantCaption: res.last_announcement ?? "", turnNotice: null,
        error: null, startedAt: get().startedAt ?? Date.now(),
      });
      attachLiveStream(seq, set, get);
      return true;
    } catch (failure: unknown) {
      // Start can take effect even when its reply is lost. Register cleanup
      // before releasing the start barrier, including after a local hangup.
      if (endStart) void stopDesktopCaptureSafe(true);
      if (seq !== callSeq) return false;
      teardownLiveStream();
      set({ active: true, status: "error", sessionId: null, error: errorText(failure) });
      return false;
    } finally {
      if (endStart) { pendingStart = null; endStart(); }
    }
  },

  async stopCall() {
    callSeq += 1;
    liveStatusSeq += 1;
    muteSeq += 1;
    teardownLiveStream();
    stopPreviewPlayback();
    useLiveVoiceUiStore.getState().clearSession();
    const closeLegacy = useVoiceStore.getState().closePill().catch(() => undefined);
    clearLegacyVoiceArtifacts();
    const release = stopDesktopCaptureSafe(true);
    set({ active: false, status: "idle", sessionId: null, threadId: null, micMuted: false, startedAt: null, userCaption: "", assistantCaption: "", turnNotice: null, error: null, pickerOpen: false, previewingVoiceId: null });
    await Promise.all([closeLegacy, release]);
  },

  async toggleMute() {
    const s = get();
    if (!s.active) return false;
    const prevMuted = s.micMuted;
    const nextMuted = !prevMuted;
    const seq = callSeq;
    const mSeq = ++muteSeq;
    set({ micMuted: nextMuted, error: s.status === "error" ? s.error : null });
    if (typeof api.voiceLiveMute !== "function") {
      set({ micMuted: prevMuted, error: "Live mute endpoint is unavailable." });
      return false;
    }
    const desktopCapture = isDesktopLiveCaptureAvailable();
    if (desktopCapture) void setDesktopLiveCaptureMuted(nextMuted).catch(() => undefined);
    try {
      const res = await api.voiceLiveMute({ muted: nextMuted });
      if (seq !== callSeq || mSeq !== muteSeq) return false;
      if (desktopCapture && res.muted !== nextMuted) void setDesktopLiveCaptureMuted(res.muted).catch(() => undefined);
      set({ micMuted: res.muted });
      return true;
    } catch (failure: unknown) {
      if (seq !== callSeq || mSeq !== muteSeq) return false;
      if (desktopCapture) void setDesktopLiveCaptureMuted(prevMuted).catch(() => undefined);
      set({ micMuted: prevMuted, error: errorText(failure) });
      return false;
    }
  },

  async interrupt() {
    stopPreviewPlayback();
    const s = get();
    set((cur) => ({ previewingVoiceId: null, turnNotice: null, status: cur.active && !cur.micMuted && cur.status !== "error" ? "listening" : cur.status }));
    if (!s.active) {
      if (typeof api.voiceStopTts === "function") void api.voiceStopTts().catch(() => undefined);
      return true;
    }
    const seq = callSeq;
    if (typeof api.voiceLiveInterrupt !== "function") {
      set({ error: "Live interrupt endpoint is unavailable." });
      return false;
    }
    try {
      await api.voiceLiveInterrupt();
      if (seq !== callSeq) return false;
      assistantCaptionFinal = true;
      set((cur) => ({ status: cur.active && !cur.micMuted && cur.status !== "error" ? "listening" : cur.status }));
      return true;
    } catch (failure: unknown) {
      if (seq !== callSeq) return false;
      set({ error: errorText(failure) });
      return false;
    }
  },

  registerOverlayMount() {
    mountedOverlays += 1;
    const cur = get();
    if (cur.active && cur.status !== "connecting" && cur.status !== "error" && !liveStreamAbort) attachLiveStream(callSeq, set, get);
    return () => {
      mountedOverlays = Math.max(0, mountedOverlays - 1);
      if (mountedOverlays === 0) teardownLiveStream();
    };
  },

  setVoiceId(voiceId) {
    const trimmed = voiceId.trim();
    if (!trimmed) return;
    set((s) => { writeLiveVoicePrefs({ voiceId: trimmed, speed: s.speed, language: s.language }); return { voiceId: trimmed }; });
  },

  setSpeed(speed) {
    const clamped = clampVoiceSpeed(speed);
    set((s) => { writeLiveVoicePrefs({ voiceId: s.voiceId, speed: clamped, language: s.language }); return { speed: clamped }; });
  },

  setLanguage(language) {
    const valid = VOICE_LANGUAGE_OPTIONS.some((opt) => opt.value === language) ? language : "auto";
    set((s) => { writeLiveVoicePrefs({ voiceId: s.voiceId, speed: s.speed, language: valid }); return { language: valid }; });
  },

  hydrateProvider(provider) {
    set((s) => (s.active || s.providerExplicit || s.provider === provider ? s : { provider, keyConfigured: provider === "local_hybrid" }));
  },
  setProvider(provider) {
    liveStatusSeq += 1;
    set({ provider, providerExplicit: true, keyConfigured: provider === "local_hybrid" });
  },
  setPickerOpen(pickerOpen) { set({ pickerOpen }); },
  setStatus(status) { set({ status }); },
  setCaptions(patch) {
    set((s) => ({ userCaption: patch.user ?? s.userCaption, assistantCaption: patch.assistant ?? s.assistantCaption }));
  },

  async togglePreview(voiceId) {
    if (get().previewingVoiceId === voiceId) {
      stopPreviewPlayback();
      set({ previewingVoiceId: null });
      return;
    }
    stopPreviewPlayback();
    const token = ++previewToken;
    const s = get();
    const preset = s.catalog.find((item) => item.id === voiceId);
    const text = preset?.sample_text ?? `Hello, I am ${preset?.name ?? voiceId}.`;
    set({ previewingVoiceId: voiceId });

    const done = () => { if (previewToken === token && get().previewingVoiceId === voiceId) set({ previewingVoiceId: null }); };
    const speechFallback = () => {
      if (typeof window !== "undefined" && typeof window.speechSynthesis?.speak === "function" && typeof SpeechSynthesisUtterance !== "undefined") {
        try {
          const u = new SpeechSynthesisUtterance(text);
          u.rate = s.speed;
          const locale = localeForLanguage(s.language);
          if (locale) u.lang = locale;
          u.onend = done;
          u.onerror = done;
          window.speechSynthesis.speak(u);
          return;
        } catch { /* fall through */ }
      }
      previewTimer = setTimeout(done, 4000);
    };

    if (typeof api.voicePreview !== "function") { speechFallback(); return; }
    try {
      const res = await api.voicePreview({ voice_id: voiceId, speed: s.speed, language: s.language, text });
      if (previewToken !== token) return;
      if (res.audio_base64 && typeof Audio !== "undefined") {
        const audio = new Audio(`data:${res.mime_type || "audio/mpeg"};base64,${res.audio_base64}`);
        audio.playbackRate = s.speed;
        activeAudio = audio;
        audio.onended = done;
        audio.onerror = done;
        await audio.play().catch(() => {
          if (previewToken === token) speechFallback();
        });
      } else if (res.spoken) {
        previewTimer = setTimeout(done, 3000);
      } else {
        speechFallback();
      }
    } catch {
      if (previewToken === token) speechFallback();
    }
  },

  stopPreview() { stopPreviewPlayback(); set({ previewingVoiceId: null }); },
  reset() { callSeq += 1; liveStatusSeq += 1; muteSeq += 1; mountedOverlays = 0; teardownLiveStream(); if (desktopCaptureActive) void stopDesktopCaptureSafe(); stopPreviewPlayback(); set(baseState({})); },
}));

if (typeof window !== "undefined") {
  useLiveVoiceCallStore.subscribe((s) => syncDesktopSpeaking(s.active && !s.micMuted && s.status === "speaking"));
  window.addEventListener("orbyn:live-voice-prefs", (e: Event) => {
    const d = (e as CustomEvent<StoredLiveVoicePrefs>).detail;
    if (d && typeof d === "object") useLiveVoiceCallStore.setState((s) => ({ voiceId: typeof d.voiceId === "string" && d.voiceId.trim() ? d.voiceId.trim() : s.voiceId, speed: typeof d.speed === "number" ? clampVoiceSpeed(d.speed) : s.speed, language: typeof d.language === "string" && VOICE_LANGUAGE_OPTIONS.some((o) => o.value === d.language) ? d.language : s.language }));
  });
}
