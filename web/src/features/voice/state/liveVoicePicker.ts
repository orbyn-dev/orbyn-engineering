import type { VoiceCatalogPreset } from "../../../api/types";
import { api } from "../../../api/client";
import { CURATED_VOICE_PRESETS } from "../../../product/voice/voiceCatalog";
import { VOICE_LANGUAGE_OPTIONS, clampVoiceSpeed, localeForLanguage, writeLiveVoicePrefs } from "./liveVoiceCallPrefs";


let activeAudio: HTMLAudioElement | null = null;
let previewTimer: ReturnType<typeof setTimeout> | null = null;
let previewToken = 0;

export function stopPreviewPlayback(): void {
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

export interface VoicePickerState {
  voiceId: string;
  speed: number;
  language: string;
  catalog: VoiceCatalogPreset[];
  catalogLoaded: boolean;
  previewingVoiceId: string | null;
  loadCatalog(): Promise<VoiceCatalogPreset[]>;
  setVoiceId(voiceId: string): void;
  setSpeed(speed: number): void;
  setLanguage(language: string): void;
  togglePreview(voiceId: string): Promise<void>;
  stopPreview(): void;
}

type PickerActions = Pick<VoicePickerState,
  "loadCatalog" | "setVoiceId" | "setSpeed" | "setLanguage" | "togglePreview" | "stopPreview">;

export function createVoicePicker(
  set: (patch: Partial<VoicePickerState> | ((state: VoicePickerState) => Partial<VoicePickerState>)) => void,
  get: () => VoicePickerState,
): PickerActions {
  return {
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
  };
}
