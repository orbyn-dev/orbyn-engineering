import { RefreshCw } from "lucide-react";
import { useCallback, useEffect, useId, useState } from "react";
import type {
  LiveTalkerProvider,
  PluginDescriptor,
  VoiceConfig,
  VoiceEngineKind,
  VoiceInputMode,
} from "../../../api/types";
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

const LIVE_PROVIDER_OPTIONS: readonly { value: LiveTalkerProvider; label: string; description: string }[] = [
  {
    value: "openai_realtime",
    label: "OpenAI Realtime",
    description: "Low-latency full-duplex speech-to-speech via OpenAI Realtime API.",
  },
  {
    value: "gemini_live",
    label: "Gemini Live",
    description: "Streaming bidirectional voice session via Gemini Live.",
  },
  {
    value: "local_hybrid",
    label: "Local Whisper + macOS Voice",
    description: "100% local speech recognition paired with native macOS voice playback.",
  },
];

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
  const refreshLiveStatus = useLiveVoiceCallStore((state) => state.refreshLiveStatus);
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
    setLiveProvider(provider);
    void refreshLiveStatus(provider);
  }, [overviewLoaded, voice.live_provider, setLiveProvider, refreshLiveStatus]);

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
  const liveProviderReady = activeLiveProvider === "local_hybrid" || liveKeyConfigured;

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
            <span>Model name</span>
            <strong className="mono">{voiceStatus?.model_name ?? "—"}</strong>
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
          <StatusPill
            tone={liveProviderReady ? "done" : "waiting"}
            label={
              activeLiveProvider === "local_hybrid"
                ? "Local · Ready"
                : liveKeyConfigured
                  ? "Key configured"
                  : "API key needed"
            }
          />
        </div>

        <div className="plugins-form-row">
          <div className="plugins-field">
            <label htmlFor="voice-live-provider-select">Live provider</label>
            <NativeSelect
              id="voice-live-provider-select"
              ariaLabel="Live provider"
              value={activeLiveProvider}
              disabled={controlsDisabled}
              options={LIVE_PROVIDER_OPTIONS}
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
          <span>
            {activeLiveProvider === "local_hybrid"
              ? "Runs locally with no cloud API key required."
              : liveKeyConfigured
                ? "Provider API key is stored securely in your OS Keychain."
                : "Add a provider API key in Settings to use cloud full-duplex voice."}
          </span>
          <a className="voice-provider-link" href={routeHref({ name: "settings", section: "providers" })}>
            Settings → Providers
          </a>
        </div>

        <VoicePickerContent title="Curated voices" />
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
              placeholder="Option+Shift+Space"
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
          window is focused. Use modifiers plus one key, such as Option+Shift+Space or
          Command+Shift+V.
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
              description="Read completed assistant replies aloud via in-process macOS AVSpeechSynthesizer. Speaking immediately interrupts playback."
              checked={voice.tts_replies}
              disabled={controlsDisabled}
              onChange={(checked) => updateField({ tts_replies: checked })}
            />
          </div>
          <div className="setting-line">
            <ToggleSwitch
              className="pg-toggle-row"
              label="Include active window by default"
              description="Attach the frontmost app and window name as context (password managers, Keychain, Passwords, and auth dialogs are always excluded)."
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
