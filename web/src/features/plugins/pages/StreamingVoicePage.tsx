import { RefreshCw } from "lucide-react";
import { useCallback, useEffect, useId, useState } from "react";
import type {
  LiveTalkerProvider,
  PluginDescriptor,
  VoiceConfig,
  VoiceEngineKind,
  VoiceInputMode,
} from "../../../api/types";
import { clientPlatform, isMacPlatform } from "../../../lib/platform";
import { VoicePickerContent, useLiveVoiceCallStore, validateVoiceHotkey } from "../../voice";
import { routeHref } from "../../../product/state/route";
import { Button } from "../../../ui/controls";
import { NativeSelect, StatusPill, ToggleSwitch } from "../../../ui/native";
import type { ApiFailure } from "../api";
import { usePluginsStore } from "../state/pluginsStore";
import { PluginDetailChrome } from "../ui/PluginDetailChrome";

const DEFAULT_VOICE: VoiceConfig = {
  enabled: false,
  engine: "builtin_sherpa",
  hotkey: "Option+Shift+Space",
  floating_pill: true,
  tts_replies: false,
  include_active_window_default: false,
  mode: "dictation",
  live_provider: "local_hybrid",
};

const MODE_OPTIONS: readonly { value: VoiceInputMode; label: string; description: string }[] = [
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

const ENGINE_OPTIONS: readonly { value: VoiceEngineKind; label: string; description: string }[] = [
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

function osVoiceCopy(platform = clientPlatform()): {
  localLabel: string;
  localDescription: string;
  ttsDescription: string;
  hotkeyPlaceholder: string;
  hotkeyExamples: string;
  keychainLabel: string;
  excludedContextNote: string;
} {
  if (isMacPlatform(platform) || /\bdarwin\b/i.test(platform)) {
    return {
      localLabel: "Local Speech + Apple Speech",
      localDescription: "100% local speech recognition paired with native Apple speech synthesis.",
      ttsDescription: "Read completed assistant replies aloud via in-process Apple AVSpeechSynthesizer. Speaking immediately interrupts playback.",
      hotkeyPlaceholder: "Option+Shift+Space",
      hotkeyExamples: "Option+Shift+Space or Command+Shift+V",
      keychainLabel: "your macOS Keychain",
      excludedContextNote: "password managers, Keychain, Passwords, and auth dialogs",
    };
  }
  if (/\bwin(?:32|64|dows|ce|nt)?\b/i.test(platform)) {
    return {
      localLabel: "Local Speech + Windows Speech",
      localDescription: "100% local speech recognition paired with native Windows speech synthesis.",
      ttsDescription: "Read completed assistant replies aloud via native Windows Speech (SAPI). Speaking immediately interrupts playback.",
      hotkeyPlaceholder: "Alt+Shift+Space",
      hotkeyExamples: "Alt+Shift+Space or Ctrl+Shift+V",
      keychainLabel: "Windows Credential Manager",
      excludedContextNote: "password managers, Credential Manager, and auth dialogs",
    };
  }
  return {
    localLabel: "Local Speech + System Speech",
    localDescription: "100% local speech recognition paired with native OS speech synthesis.",
    ttsDescription: "Read completed assistant replies aloud via the operating system speech synthesizer. Speaking immediately interrupts playback.",
    hotkeyPlaceholder: "Alt+Shift+Space",
    hotkeyExamples: "Alt+Shift+Space or Ctrl+Shift+V",
    keychainLabel: "your system keyring",
    excludedContextNote: "password managers, system keyrings, and auth dialogs",
  };
}

function buildLiveProviderOptions(copy: ReturnType<typeof osVoiceCopy>) {
  return [
    { value: "openai_realtime" as const, label: "OpenAI Realtime", description: "Low-latency full-duplex speech-to-speech via OpenAI Realtime API." },
    { value: "gemini_live" as const, label: "Gemini Live", description: "Streaming bidirectional voice session via Gemini Live." },
    { value: "local_hybrid" as const, label: copy.localLabel, description: copy.localDescription },
  ];
}

export function StreamingVoicePage({ descriptor }: { descriptor?: PluginDescriptor | null }) {
  const voice = usePluginsStore((state) => state.overview?.voice ?? DEFAULT_VOICE);
  const overviewLoaded = usePluginsStore((state) => state.overview !== null);
  const voiceStatus = usePluginsStore((state) => state.voiceStatus);
  const voiceStatusError = usePluginsStore(
    (state) => (state as { voiceStatusError?: ApiFailure | null }).voiceStatusError ?? null,
  );
  const saving = usePluginsStore((state) => state.savingIds.streaming_voice === true);
  const storeError = usePluginsStore((state) => state.error);
  const loadOverview = usePluginsStore((state) => state.loadOverview);
  const togglePlugin = usePluginsStore((state) => state.togglePlugin);
  const saveVoiceConfig = usePluginsStore((state) => state.saveVoiceConfig);
  const loadVoiceStatus = usePluginsStore((state) => state.loadVoiceStatus);
  const liveKeyConfigured = useLiveVoiceCallStore((state) => state.keyConfigured);
  const liveStatusLoaded = useLiveVoiceCallStore((state) => state.liveStatusLoaded);
  const liveStatusError = useLiveVoiceCallStore((state) => state.liveStatusError);
  const liveCallError = useLiveVoiceCallStore((state) => state.error);
  const refreshLiveStatus = useLiveVoiceCallStore((state) => state.refreshLiveStatus);
  const hydrateLiveProvider = useLiveVoiceCallStore((state) => state.hydrateProvider);
  const setLiveProvider = useLiveVoiceCallStore((state) => state.setProvider);

  const [hotkeyDraft, setHotkeyDraft] = useState(voice.hotkey);
  const [hotkeyError, setHotkeyError] = useState<string | null>(null);
  const [statusCheckFailed, setStatusCheckFailed] = useState(false);
  const hotkeyInputId = useId();
  const hotkeyHintId = useId();

  const refreshStatus = useCallback(async () => {
    setStatusCheckFailed(false);
    const result = await loadVoiceStatus();
    // A superseded check (StrictMode's first effect or a newer Refresh) resolves undefined and owns no
    // status; only the latest call may mark failure, and a success clears any earlier failure.
    if (result === undefined) return;
    setStatusCheckFailed(result === null);
  }, [loadVoiceStatus]);

  useEffect(() => {
    setHotkeyDraft(voice.hotkey);
  }, [voice.hotkey]);

  useEffect(() => {
    void refreshStatus();
  }, [refreshStatus]);

  useEffect(() => {
    if (!overviewLoaded) return;
    const provider: LiveTalkerProvider = voice.live_provider ?? "local_hybrid";
    hydrateLiveProvider(provider);
    void refreshLiveStatus(provider);
  }, [overviewLoaded, voice.live_provider, hydrateLiveProvider, refreshLiveStatus]);

  const updateField = (patch: Partial<VoiceConfig>) => {
    void saveVoiceConfig({ ...voice, ...patch });
  };

  const handleHotkeySubmit = (event: React.FormEvent) => {
    event.preventDefault();
    const trimmed = hotkeyDraft.trim();
    const validationError = validateVoiceHotkey(trimmed);
    if (validationError) {
      setHotkeyError(validationError);
      return;
    }
    setHotkeyError(null);
    void saveVoiceConfig({ ...voice, hotkey: trimmed });
  };

  const statusFailureMessage =
    voiceStatusError?.message ?? (statusCheckFailed && !voiceStatus ? "Couldn’t check voice readiness." : null);

  const readinessTone = statusFailureMessage
    ? "failed"
    : !voiceStatus
      ? "idle"
      : voiceStatus.ready
        ? "done"
        : voiceStatus.error
          ? "failed"
          : voice.enabled
            ? voiceStatus.model_installed
              ? "waiting"
              : "failed"
            : "idle";
  const readinessLabel = statusFailureMessage
    ? "Check failed"
    : !voiceStatus
      ? "Checking…"
      : voiceStatus.ready
        ? "Ready"
        : voiceStatus.error
          ? "Unavailable"
          : voice.enabled
            ? "Model unavailable"
            : "Paused";

  const controlsDisabled = saving || !overviewLoaded;
  const activeLiveProvider: LiveTalkerProvider = voice.live_provider ?? "local_hybrid";
  const voiceCopy = osVoiceCopy();
  const liveProviderOptions = buildLiveProviderOptions(voiceCopy);
  const effectiveLiveError = liveCallError ?? liveStatusError;

  const liveBadge: { tone: "done" | "waiting" | "failed" | "idle"; label: string } =
    activeLiveProvider === "local_hybrid"
      ? statusFailureMessage ? { tone: "failed", label: "Local · Check failed" }
        : !voiceStatus ? { tone: "idle", label: "Local · Checking…" }
          : effectiveLiveError ? { tone: "failed", label: "Local · Unavailable" }
            : !voice.enabled ? { tone: "idle", label: "Local · Disabled" }
              : voiceStatus.ready ? { tone: "done", label: "Local · Ready" }
                : voiceStatus.error ? { tone: "failed", label: "Local · Unavailable" }
                  : { tone: "failed", label: "Local · Setup needed" }
      : liveStatusError && !liveStatusLoaded ? { tone: "failed", label: "Check failed" }
        : !liveKeyConfigured ? { tone: "waiting", label: "API key needed" }
          : effectiveLiveError ? { tone: "failed", label: "Unavailable" }
            : !voice.enabled ? { tone: "idle", label: "Key configured · Disabled" }
              : { tone: "done", label: "Key configured" };

  const liveProviderDetail =
    activeLiveProvider === "local_hybrid"
      ? statusFailureMessage ??
        (!voiceStatus ? "Checking local speech engine readiness…"
          : effectiveLiveError ??
            (!voice.enabled ? "Enable Streaming Voice above to use local full-duplex voice (no cloud API key required)."
              : !voiceStatus.ready ? voiceStatus.error ?? "Local speech recognition is not ready yet — configure a speech engine above."
                : "Runs locally with no cloud API key required."))
      : liveStatusError && !liveStatusLoaded ? liveStatusError
        : !liveKeyConfigured ? "Add a provider API key in Settings to use cloud full-duplex voice."
          : effectiveLiveError ??
            (!voice.enabled ? "Enable Streaming Voice above to use cloud full-duplex voice."
              : `Provider API key is stored securely in ${voiceCopy.keychainLabel}.`);

  return (
    <PluginDetailChrome
      pluginId="streaming_voice"
      title={descriptor?.name ?? "Streaming Voice"}
      description={
        descriptor?.description ??
        "Speech-to-Chief-of-Staff capture from built-in or OS-native engines."
      }
      badge="Built-in"
      descriptor={descriptor}
      enabled={voice.enabled}
      saving={controlsDisabled}
      toggleLabel="Enable Streaming Voice"
      onToggle={(next) => {
        void togglePlugin("streaming_voice", next);
      }}
    >
      <div className="plugins-banner" role="status">
        <span>
          Streaming Voice is off by default and decoupled from Computer Use (Beta) — enabling or
          disabling one never changes the other.
        </span>
      </div>

      {storeError ? (
        <div className="plugins-banner plugins-banner-err" role="alert">
          <span>{storeError.message}</span>
          <Button small onClick={() => void loadOverview()}>
            Retry
          </Button>
        </div>
      ) : null}

      <section className="plugins-detail-card" aria-label="Speech engine and readiness">
        <div className="plugins-card-head">
          <h2>Speech engine &amp; readiness</h2>
          <div className="plugins-grant-actions">
            <StatusPill tone={readinessTone} label={readinessLabel} />
            <Button
              small
              icon={<RefreshCw size={13} aria-hidden />}
              onClick={() => void refreshStatus()}
            >
              Refresh status
            </Button>
          </div>
        </div>

        <div className="plugins-form-row">
          <div className="plugins-field">
            <label htmlFor="voice-engine-select">Speech engine</label>
            <NativeSelect
              id="voice-engine-select"
              ariaLabel="Speech engine"
              value={voice.engine}
              disabled={controlsDisabled}
              options={ENGINE_OPTIONS}
              onChange={(next) => updateField({ engine: next as VoiceEngineKind })}
            />
          </div>
        </div>

        <div className="plugins-kv-grid">
          <div className="plugins-kv-item">
            <span>Ready</span>
            <strong>
              {statusFailureMessage
                ? "Failed to load"
                : voiceStatus
                  ? voiceStatus.ready
                    ? "Yes"
                    : "No"
                  : "Checking…"}
            </strong>
          </div>
          <div className="plugins-kv-item">
            <span>Model installed</span>
            <strong>
              {statusFailureMessage
                ? "Failed to load"
                : voiceStatus
                  ? voiceStatus.model_installed
                    ? "Installed"
                    : "Missing"
                  : "Checking…"}
            </strong>
          </div>
          <div className="plugins-kv-item">
            <span>Listening</span>
            <strong>
              {statusFailureMessage
                ? "Unavailable"
                : voiceStatus?.listening
                  ? "Active"
                  : "Idle"}
            </strong>
          </div>
        </div>

        {voiceStatus?.model_name ? (
          <details className="plugins-diagnostics">
            <summary>Diagnostics</summary>
            <div className="plugins-diagnostics-body">
              <span>Model</span>
              <code className="mono">{voiceStatus.model_name}</code>
            </div>
          </details>
        ) : null}

        {statusFailureMessage ? (
          <div className="plugins-banner plugins-banner-err" role="alert">
            <span>{statusFailureMessage}</span>
            <Button small onClick={() => void refreshStatus()}>
              Retry
            </Button>
          </div>
        ) : voiceStatus?.error ? (
          <div className="plugins-banner plugins-banner-err" role="alert">
            <span>{voiceStatus.error}</span>
          </div>
        ) : null}
      </section>

      <section className="plugins-detail-card" aria-label="Full-duplex live voice and voice picker">
        <div className="plugins-card-head">
          <h2>Full-duplex live voice &amp; voice picker</h2>
          <StatusPill tone={liveBadge.tone} label={liveBadge.label} />
        </div>

        <div className="plugins-form-row">
          <div className="plugins-field">
            <label htmlFor="voice-live-provider-select">Live provider</label>
            <NativeSelect
              id="voice-live-provider-select"
              ariaLabel="Live provider"
              value={activeLiveProvider}
              disabled={controlsDisabled}
              options={liveProviderOptions}
              onChange={(next) => {
                const provider = next as LiveTalkerProvider;
                setLiveProvider(provider);
                void saveVoiceConfig({ ...voice, live_provider: provider }).then((saved) => {
                  if (saved) void refreshLiveStatus(saved.live_provider);
                });
              }}
            />
          </div>
        </div>

        <div className="voice-provider-status-row">
          <span>{liveProviderDetail}</span>
          <a className="voice-provider-link" href={routeHref({ name: "settings", section: "providers" })}>
            Settings → Providers
          </a>
        </div>

        <VoicePickerContent title="Curated voices" voiceEnabled={voice.enabled} />
      </section>

      <section className="plugins-detail-card" aria-label="Shortcut and behavior">
        <h2>Shortcut &amp; capture behavior</h2>
        <div className="plugins-form-row">
          <div className="plugins-field">
            <label htmlFor="voice-mode-select">Voice mode</label>
            <NativeSelect
              id="voice-mode-select"
              ariaLabel="Voice mode"
              value={voice.mode ?? "dictation"}
              disabled={controlsDisabled}
              options={MODE_OPTIONS}
              onChange={(next) => updateField({ mode: next as VoiceInputMode })}
            />
          </div>
        </div>
        <form className="plugins-form-row" onSubmit={handleHotkeySubmit}>
          <div className="plugins-field">
            <label htmlFor={hotkeyInputId}>Global &amp; in-app shortcut</label>
            <input
              id={hotkeyInputId}
              className="mono"
              type="text"
              value={hotkeyDraft}
              disabled={controlsDisabled}
              aria-describedby={hotkeyHintId}
              aria-invalid={hotkeyError ? true : undefined}
              placeholder={voiceCopy.hotkeyPlaceholder}
              onChange={(event) => {
                setHotkeyDraft(event.target.value);
                if (hotkeyError) setHotkeyError(null);
              }}
            />
          </div>
          <Button type="submit" tone="primary" small busy={saving} disabled={!overviewLoaded}>
            Save shortcut
          </Button>
        </form>
        <p id={hotkeyHintId} className="field-hint">
          Works globally on desktop (including Push to talk press/release) and while an Orbyn
          window is focused. Use modifiers plus one key, such as {voiceCopy.hotkeyExamples}.
        </p>
        {hotkeyError ? (
          <p className="field-error" role="alert">
            {hotkeyError}
          </p>
        ) : null}

        <div className="setting-list">
          <div className="setting-line">
            <ToggleSwitch
              className="pg-toggle-row"
              label="Floating Voice Pill"
              description="Show the compact floating voice indicator while dictating."
              checked={voice.floating_pill}
              disabled={controlsDisabled}
              onChange={(checked) => updateField({ floating_pill: checked })}
            />
          </div>
          <div className="setting-line">
            <ToggleSwitch
              className="pg-toggle-row"
              label="Spoken replies (OS TTS)"
              description={voiceCopy.ttsDescription}
              checked={voice.tts_replies}
              disabled={controlsDisabled}
              onChange={(checked) => updateField({ tts_replies: checked })}
            />
          </div>
          <div className="setting-line">
            <ToggleSwitch
              className="pg-toggle-row"
              label="Include active window by default"
              description={`Attach the frontmost app and window name as context (${voiceCopy.excludedContextNote} are always excluded).`}
              checked={voice.include_active_window_default}
              disabled={controlsDisabled}
              onChange={(checked) => updateField({ include_active_window_default: checked })}
            />
          </div>
        </div>
      </section>
    </PluginDetailChrome>
  );
}
