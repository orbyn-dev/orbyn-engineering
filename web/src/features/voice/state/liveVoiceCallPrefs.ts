export interface VoiceLanguageOption {
  value: string;
  label: string;
  locale?: string;
}

export interface StoredLiveVoicePrefs {
  voiceId?: string;
  speed?: number;
  language?: string;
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

export function readLiveVoicePrefs(): StoredLiveVoicePrefs {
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
  } catch {
    return {};
  }
}

export function writeLiveVoicePrefs(prefs: StoredLiveVoicePrefs): void {
  if (typeof window === "undefined") return;
  try {
    window.localStorage.setItem(PREFS_KEY, JSON.stringify(prefs));
  } catch {
    /* ignore */
  }
}
