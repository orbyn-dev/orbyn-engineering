import { create } from "zustand";
import { ApiFailure, api } from "../../../api/client";
import type { LiveTalkerProvider, LiveTalkerStatus, VoiceCatalogPreset } from "../../../api/types";
import { CURATED_VOICE_PRESETS } from "../../../product/voice/voiceCatalog";
import type { BotState } from "../../crew";
import { useLiveVoiceUiStore } from "./liveVoiceUiStore";
import { useVoiceStore } from "./voiceStore";

export { CURATED_VOICE_PRESETS };

export type LiveCallStatus = "idle" | "connecting" | "listening" | "thinking" | "speaking" | "error";

export interface VoiceLanguageOption {
  value: string;
  label: string;
  locale?: string;
}

export const VOICE_SPEED_MIN = 0.75;
export const VOICE_SPEED_MAX = 1.5;
export const VOICE_SPEED_STEP = 0.05;

export const VOICE_LANGUAGE_OPTIONS: readonly VoiceLanguageOption[] = [
  { value: "auto", label: "Auto-detect" },
  { value: "en", label: "English", locale: "en-US" },
  { value: "vi", label: "Vietnamese", locale: "vi-VN" },
  { value: "ja", label: "Japanese", locale: "ja-JP" },
  { value: "es", label: "Spanish", locale: "es-ES" },
  { value: "fr", label: "French", locale: "fr-FR" },
  { value: "de", label: "German", locale: "de-DE" },
  { value: "ko", label: "Korean", locale: "ko-KR" },
  { value: "zh", label: "Chinese", locale: "zh-CN" },
];

const PREFS_KEY = "orbyn.voice.duplex.prefs";
interface StoredPrefs { voiceId?: string; speed?: number; language?: string; }

export function clampVoiceSpeed(value: number): number {
  if (!Number.isFinite(value)) return 1.0;
  const clamped = Math.min(VOICE_SPEED_MAX, Math.max(VOICE_SPEED_MIN, value));
  return Math.round(clamped / VOICE_SPEED_STEP) * VOICE_SPEED_STEP;
}

export function formatVoiceSpeed(speed: number): string {
  const rounded = Math.round(clampVoiceSpeed(speed) * 100) / 100;
  return `${Number.isInteger(rounded * 10) ? rounded.toFixed(1) : rounded.toFixed(2)}x`;
}

export const languageLabelFor = (code: string): string =>
  VOICE_LANGUAGE_OPTIONS.find((item) => item.value === code)?.label ?? "Auto-detect";

export const localeForLanguage = (code: string): string | undefined =>
  VOICE_LANGUAGE_OPTIONS.find((item) => item.value === code)?.locale;

export function botStateForLiveCall(status: LiveCallStatus, micMuted: boolean): BotState {
  if (status === "error") return "failed";
  if (micMuted) return "idle";
  if (status === "thinking") return "thinking";
  if (status === "speaking") return "working";
  return status === "listening" || status === "connecting" ? "waiting" : "idle";
}

function readPrefs(): StoredPrefs {
  if (typeof window === "undefined") return {};
  try {
    const raw = window.localStorage.getItem(PREFS_KEY);
    const parsed = raw ? (JSON.parse(raw) as Record<string, unknown>) : null;
    if (!parsed || typeof parsed !== "object") return {};
    return {
      voiceId: typeof parsed.voiceId === "string" ? parsed.voiceId : undefined,
      speed: typeof parsed.speed === "number" ? clampVoiceSpeed(parsed.speed) : undefined,
      language: typeof parsed.language === "string" ? parsed.language : undefined,
    };
  } catch { return {}; }
}

function writePrefs(prefs: StoredPrefs): void {
  if (typeof window === "undefined") return;
  try { window.localStorage.setItem(PREFS_KEY, JSON.stringify(prefs)); } catch { /* ignore */ }
}

function errorText(failure: unknown): string {
  if (failure instanceof ApiFailure && failure.message.trim()) return failure.message.trim();
  if (failure instanceof Error && failure.message.trim()) return failure.message.trim();
  return "Live voice session could not be started.";
}

let activeAudio: HTMLAudioElement | null = null;
let previewTimer: ReturnType<typeof setTimeout> | null = null;
let previewToken = 0;
let callSeq = 0;
let liveStatusSeq = 0;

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
  keyConfigured: boolean;
  micMuted: boolean;
  startedAt: number | null;
  voiceId: string;
  speed: number;
  language: string;
  userCaption: string;
  assistantCaption: string;
  error: string | null;
  pickerOpen: boolean;
  catalog: VoiceCatalogPreset[];
  catalogLoaded: boolean;
  previewingVoiceId: string | null;
  loadCatalog(): Promise<VoiceCatalogPreset[]>;
  refreshLiveStatus(expectedProvider?: LiveTalkerProvider): Promise<LiveTalkerStatus | null>;
  startCall(opts?: { threadId?: string; provider?: LiveTalkerProvider }): Promise<boolean>;
  stopCall(): Promise<void>;
  toggleMute(): void;
  interrupt(): void;
  setVoiceId(voiceId: string): void;
  setSpeed(speed: number): void;
  setLanguage(language: string): void;
  setProvider(provider: LiveTalkerProvider): void;
  setPickerOpen(open: boolean): void;
  setStatus(status: LiveCallStatus): void;
  setCaptions(patch: { user?: string; assistant?: string }): void;
  togglePreview(voiceId: string): Promise<void>;
  stopPreview(): void;
  reset(): void;
}

const baseState = (stored: StoredPrefs) => ({
  active: false,
  status: "idle" as LiveCallStatus,
  sessionId: null as string | null,
  threadId: null as string | null,
  provider: "local_hybrid" as LiveTalkerProvider,
  keyConfigured: false,
  micMuted: false,
  startedAt: null as number | null,
  voiceId: stored.voiceId ?? "sage",
  speed: stored.speed ?? 1.0,
  language: stored.language ?? "auto",
  userCaption: "",
  assistantCaption: "",
  error: null as string | null,
  pickerOpen: false,
  catalog: [...CURATED_VOICE_PRESETS],
  catalogLoaded: false,
  previewingVoiceId: null as string | null,
});

export const useLiveVoiceCallStore = create<LiveVoiceCallState>((set, get) => ({
  ...baseState(readPrefs()),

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
    if (typeof api.voiceLiveStatus !== "function") return null;
    const seq = ++liveStatusSeq;
    try {
      const live = await api.voiceLiveStatus();
      if (seq !== liveStatusSeq) return null;
      if (expectedProvider && live.provider !== expectedProvider) return null;
      set((s) => {
        if (!live.active && !expectedProvider && live.provider !== s.provider) return s;
        return {
          provider: live.provider,
          keyConfigured: live.key_configured,
          active: live.active || s.active,
          sessionId: live.active ? (live.session_id ?? s.sessionId) : s.active ? s.sessionId : null,
          threadId: live.active ? (live.thread_id ?? s.threadId) : s.threadId,
          status: live.active ? (s.status === "idle" ? "listening" : s.status) : s.active ? s.status : "idle",
          assistantCaption: live.last_announcement ?? s.assistantCaption,
          error: live.error ?? (live.active ? null : s.error),
        };
      });
      return live;
    } catch { return null; }
  },

  async startCall(opts) {
    const seq = ++callSeq;
    const s = get();
    const provider = opts?.provider ?? s.provider;
    const threadId = opts?.threadId?.trim() || undefined;
    const locale = localeForLanguage(s.language);
    set({ active: true, status: "connecting", threadId: threadId ?? null, provider, micMuted: false, error: null, startedAt: s.startedAt ?? Date.now(), userCaption: "" });
    const voice = useVoiceStore.getState();
    if (voice.phase !== "idle" || voice.activeSessionId !== null || voice.paused || voice.error || voice.pillOpen) {
      await voice.closePill().catch(() => undefined);
      if (seq !== callSeq) return false;
    }
    if (typeof api.voiceLiveStart !== "function") {
      if (seq !== callSeq) return false;
      set({ status: "listening", sessionId: "local-preview", error: null });
      return true;
    }
    try {
      const res = await api.voiceLiveStart({ provider, ...(threadId ? { thread_id: threadId } : {}), ...(locale ? { locale } : {}), voice_name: s.voiceId, tts_rate: s.speed });
      if (seq !== callSeq) {
        if (res.active && typeof api.voiceLiveStop === "function") void api.voiceLiveStop().catch(() => undefined);
        return false;
      }
      set({
        active: true, status: res.error ? "error" : "listening", sessionId: res.session_id ?? "live-session",
        provider: res.provider, keyConfigured: res.key_configured, assistantCaption: res.last_announcement ?? s.assistantCaption,
        error: res.error ?? null, startedAt: get().startedAt ?? Date.now(),
      });
      return !res.error;
    } catch (failure: unknown) {
      if (seq !== callSeq) return false;
      if (failure instanceof ApiFailure && failure.status === 404) {
        set({ active: true, status: "listening", sessionId: "local-preview", error: null });
        return true;
      }
      set({ active: true, status: "error", sessionId: null, error: errorText(failure) });
      return false;
    }
  },

  async stopCall() {
    callSeq += 1;
    stopPreviewPlayback();
    useLiveVoiceUiStore.getState().clearSession();
    const closeLegacy = useVoiceStore.getState().closePill().catch(() => undefined);
    const voice = useVoiceStore.getState();
    if (voice.error || voice.partialText || voice.finalText || voice.phase !== "idle" || voice.paused || voice.pillOpen || !voice.autoDeliver) {
      useVoiceStore.setState({ pillOpen: false, phase: "idle", paused: false, vadActive: false, partialText: "", finalText: "", error: null, autoDeliver: true });
    }
    set({ active: false, status: "idle", sessionId: null, threadId: null, micMuted: false, startedAt: null, userCaption: "", assistantCaption: "", error: null, pickerOpen: false, previewingVoiceId: null });
    await Promise.all([closeLegacy, typeof api.voiceLiveStop === "function" ? api.voiceLiveStop().catch(() => undefined) : Promise.resolve()]);
  },

  toggleMute() {
    set((s) => ({ micMuted: !s.micMuted, status: s.micMuted && s.active && s.status !== "error" ? "listening" : s.status }));
  },

  interrupt() {
    stopPreviewPlayback();
    if (typeof api.voiceStopTts === "function") void api.voiceStopTts().catch(() => undefined);
    set((s) => ({ previewingVoiceId: null, status: s.active && !s.micMuted ? "listening" : s.status }));
  },

  setVoiceId(voiceId) {
    const trimmed = voiceId.trim();
    if (!trimmed) return;
    set((s) => { writePrefs({ voiceId: trimmed, speed: s.speed, language: s.language }); return { voiceId: trimmed }; });
  },

  setSpeed(speed) {
    const clamped = clampVoiceSpeed(speed);
    set((s) => { writePrefs({ voiceId: s.voiceId, speed: clamped, language: s.language }); return { speed: clamped }; });
  },

  setLanguage(language) {
    const valid = VOICE_LANGUAGE_OPTIONS.some((opt) => opt.value === language) ? language : "auto";
    set((s) => { writePrefs({ voiceId: s.voiceId, speed: s.speed, language: valid }); return { language: valid }; });
  },

  setProvider(provider) {
    liveStatusSeq += 1;
    set({ provider, keyConfigured: provider === "local_hybrid" });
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
  reset() { callSeq += 1; liveStatusSeq += 1; stopPreviewPlayback(); set(baseState({})); },
}));

if (typeof window !== "undefined") {
  window.addEventListener("orbyn:live-voice-prefs", (e: Event) => {
    const d = (e as CustomEvent<StoredPrefs>).detail;
    if (d && typeof d === "object") useLiveVoiceCallStore.setState((s) => ({ voiceId: typeof d.voiceId === "string" && d.voiceId.trim() ? d.voiceId.trim() : s.voiceId, speed: typeof d.speed === "number" ? clampVoiceSpeed(d.speed) : s.speed, language: typeof d.language === "string" && VOICE_LANGUAGE_OPTIONS.some((o) => o.value === d.language) ? d.language : s.language }));
  });
}
