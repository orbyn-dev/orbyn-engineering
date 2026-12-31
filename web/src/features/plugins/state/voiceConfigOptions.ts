import type {
  LiveTalkerProvider,
  VoiceConfig,
  VoiceEngineKind,
  VoiceInputMode,
  VoiceRoutingMode,
  VoiceStatus,
} from "../../../api/types";
import { clientPlatform, isMacPlatform } from "../../../lib/platform";

export const DEFAULT_VOICE: VoiceConfig = {
  enabled: false,
  engine: "builtin_sherpa",
  hotkey: "Option+Shift+Space",
  floating_pill: true,
  tts_replies: false,
  include_active_window_default: false,
  mode: "dictation",
  live_provider: "local_hybrid",
};

export const MODE_OPTIONS: readonly { value: VoiceInputMode; label: string; description: string }[] = [
  {
    value: "dictation",
    label: "Dictation",
    description: "Press shortcut to start and automatically send when you pause.",
  },
  {
    value: "push_to_talk",
    label: "Push to talk",
    description: "Hold the global shortcut to speak and release to send.",
  },
  {
    value: "continuous",
    label: "Continuous hands-free",
    description: "Keep listening across utterances until you pause or stop.",
  },
];

export const ENGINE_OPTIONS: readonly { value: VoiceEngineKind; label: string; description: string }[] = [
  {
    value: "builtin_sherpa",
    label: "Built-in Sherpa Zipformer int8",
    description: "Offline streaming speech recognition bundled with Orbyn.",
  },
  {
    value: "os_native",
    label: "OS-native speech recognition",
    description: "Uses the operating system speech recognizer when available.",
  },
];

export const ROUTING_MODE_OPTIONS: readonly { value: VoiceRoutingMode; label: string; description: string }[] = [
  {
    value: "chief_chat",
    label: "Voice Agent",
    description: "Use the model selected in your Chief of Staff chat with Local Hybrid audio.",
  },
  {
    value: "fast_companion",
    label: "Fast Voice Companion (Recommended)",
    description: "Quick spoken replies under 1.5s; delegates coding and repo tasks to Chief of Staff in the background.",
  },
  {
    value: "direct_thread",
    label: "Direct to Thread",
    description: "Route every spoken utterance straight to the active Chief of Staff thread.",
  },
];

export function validateFastTalkerModel(raw: string): string | null {
  const trimmed = raw.trim();
  if (!trimmed) return null;
  if (trimmed.length > 128 || trimmed.includes("..")) {
    return "Model ID must be 1–128 safe ASCII characters without '..'.";
  }
  const token = trimmed.startsWith("models/") ? trimmed.slice("models/".length) : trimmed;
  if (!token || !/^[A-Za-z0-9._:-]+$/.test(token)) {
    return "Model ID may only use letters, digits, '.', '_', '-', ':', and an optional 'models/' prefix.";
  }
  return null;
}

export function osVoiceCopy(platform = clientPlatform()): {
  hotkeyPlaceholder: string;
  hotkeyExamples: string;
  keychainLabel: string;
  excludedContextNote: string;
} {
  if (isMacPlatform(platform) || /\bdarwin\b/i.test(platform)) {
    return {
      hotkeyPlaceholder: "Option+Shift+Space",
      hotkeyExamples: "Option+Shift+Space or Command+Shift+V",
      keychainLabel: "your macOS Keychain",
      excludedContextNote: "password managers, Keychain, Passwords, and auth dialogs",
    };
  }
  if (/\bwin(?:32|64|dows|ce|nt)?\b/i.test(platform)) {
    return {
      hotkeyPlaceholder: "Alt+Shift+Space",
      hotkeyExamples: "Alt+Shift+Space or Ctrl+Shift+V",
      keychainLabel: "Windows Credential Manager",
      excludedContextNote: "password managers, Credential Manager, and auth dialogs",
    };
  }
  return {
    hotkeyPlaceholder: "Alt+Shift+Space",
    hotkeyExamples: "Alt+Shift+Space or Ctrl+Shift+V",
    keychainLabel: "your system keyring",
    excludedContextNote: "password managers, system keyrings, and auth dialogs",
  };
}

export function buildLiveProviderOptions() {
  return [
    { value: "openai_realtime" as const, label: "OpenAI Realtime", description: "Low-latency full-duplex speech-to-speech via OpenAI Realtime API." },
    { value: "gemini_live" as const, label: "Gemini Live", description: "Streaming bidirectional voice session via Gemini Live." },
    { value: "local_hybrid" as const, label: "Local Speech", description: "On-device recognition with local playback when available." },
  ];
}

export function deriveReadinessStatus(
  statusFailureMessage: string | null,
  voiceStatus: VoiceStatus | null,
  voiceEnabled: boolean,
): { tone: "done" | "waiting" | "failed" | "idle"; label: string } {
  if (statusFailureMessage) return { tone: "failed", label: "Check failed" };
  if (!voiceStatus) return { tone: "idle", label: "Checking…" };
  if (voiceStatus.ready) return { tone: "done", label: "Ready" };
  if (voiceStatus.error) return { tone: "failed", label: "Unavailable" };
  if (voiceEnabled) return voiceStatus.model_installed ? { tone: "waiting", label: "Model unavailable" } : { tone: "failed", label: "Model unavailable" };
  return { tone: "idle", label: "Paused" };
}

export function deriveLiveVoiceStatus(params: {
  activeLiveProvider: LiveTalkerProvider;
  statusFailureMessage: string | null;
  voiceStatus: VoiceStatus | null;
  voiceEnabled: boolean;
  effectiveLiveError: string | null;
  liveStatusError: string | null;
  liveStatusLoaded: boolean;
  liveKeyConfigured: boolean;
  keychainLabel: string;
}): {
  badge: { tone: "done" | "waiting" | "failed" | "idle"; label: string };
  detail: string;
} {
  const {
    activeLiveProvider,
    statusFailureMessage,
    voiceStatus,
    voiceEnabled,
    effectiveLiveError,
    liveStatusError,
    liveStatusLoaded,
    liveKeyConfigured,
    keychainLabel,
  } = params;
  const localRecognizerUnavailable = Boolean(voiceStatus && !voiceStatus.ready && voiceStatus.error);
  const localModelMissing = Boolean(voiceStatus && !voiceStatus.ready && !voiceStatus.error && !voiceStatus.model_installed);

  const badge: { tone: "done" | "waiting" | "failed" | "idle"; label: string } =
    activeLiveProvider === "local_hybrid"
      ? statusFailureMessage ? { tone: "failed", label: "Local · Check failed" }
        : !voiceStatus ? { tone: "idle", label: "Local · Checking…" }
          : effectiveLiveError || localRecognizerUnavailable ? { tone: "failed", label: "Local · Unavailable" }
            : localModelMissing ? { tone: "failed", label: "Local · Setup needed" }
              : !voiceEnabled ? { tone: "idle", label: "Local · Disabled" }
                : voiceStatus.ready ? { tone: "done", label: "Local · Ready" }
                  : { tone: "failed", label: "Local · Setup needed" }
      : liveStatusError && !liveStatusLoaded ? { tone: "failed", label: "Check failed" }
        : !liveKeyConfigured ? { tone: "waiting", label: "API key needed" }
          : effectiveLiveError ? { tone: "failed", label: "Unavailable" }
            : !voiceEnabled ? { tone: "idle", label: "Key configured · Disabled" }
              : { tone: "done", label: "Key configured" };

  const detail =
    activeLiveProvider === "local_hybrid"
      ? statusFailureMessage ??
        (!voiceStatus ? "Checking local speech engine readiness…"
          : effectiveLiveError ??
            (localRecognizerUnavailable ? voiceStatus.error!
              : localModelMissing ? "Local speech model is missing — install or configure a speech engine above."
                : !voiceEnabled ? "Enable Streaming Voice above to use local full-duplex voice (no cloud API key required)."
                  : !voiceStatus.ready ? "Local speech recognition is not ready yet — configure a speech engine above."
                    : "Runs locally with no cloud API key required."))
      : liveStatusError && !liveStatusLoaded ? liveStatusError
        : !liveKeyConfigured ? "Add a provider API key in Settings to use cloud full-duplex voice."
          : effectiveLiveError ??
            (!voiceEnabled ? "Enable Streaming Voice above to use cloud full-duplex voice."
              : `Provider API key is stored securely in ${keychainLabel}.`);

  return { badge, detail };
}
