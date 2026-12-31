import { supportsVoiceFeature, VoicePickerContent, useLiveVoiceCallStore, validateVoiceHotkey } from "../../voice";
import { SmartDictationSettings } from "./SmartDictationSettings";
import { Loader2, RefreshCw } from "lucide-react";
import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState, type RefObject } from "react";
import type {
  LiveTalkerProvider,
  PluginDescriptor,
  VoiceConfig,
  VoiceEngineKind,
  VoiceInputMode,
  VoiceRoutingMode,
} from "../../../api/types";
import { routeHref } from "../../../product/state/route";
import { Button } from "../../../ui/controls";
import { NativeSelect, StatusPill, ToggleSwitch } from "../../../ui/native";
import { usePluginsStore } from "../state/pluginsStore";
import {
  buildLiveProviderOptions,
  DEFAULT_VOICE,
  deriveLiveVoiceStatus,
  deriveReadinessStatus,
  ENGINE_OPTIONS,
  MODE_OPTIONS,
  osVoiceCopy,
  ROUTING_MODE_OPTIONS,
  validateFastTalkerModel,
} from "../state/voiceConfigOptions";
import { InlineSaveErrorBanner } from "../ui/InlineSaveErrorBanner";
import { PluginDetailChrome, PluginErrorBanner } from "../ui/PluginDetailChrome";
import { useRetryRecoveryFocus } from "../ui/useRetryRecoveryFocus";
import { useVoiceSaveFlow, type VoiceSaveControl } from "../ui/useVoiceSaveFlow";
import { VoiceModelPacksSection } from "./VoiceModelPacksSection";

export function StreamingVoicePage({ descriptor }: { descriptor?: PluginDescriptor | null }) {
  const voice = usePluginsStore((state) => state.overview?.voice ?? DEFAULT_VOICE);
  const overviewLoaded = usePluginsStore((state) => state.overview !== null);
  const voiceStatus = usePluginsStore((state) => state.voiceStatus);
  const voiceStatusError = usePluginsStore((state) => state.voiceStatusError);
  const saving = usePluginsStore((state) => state.savingIds.streaming_voice === true);
  const storeError = usePluginsStore((state) => state.error);
  const loadOverview = usePluginsStore((state) => state.loadOverview);
  const togglePlugin = usePluginsStore((state) => state.togglePlugin);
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
  const [fastModelDraft, setFastModelDraft] = useState(voice.fast_talker_model ?? "");
  const [fastModelError, setFastModelError] = useState<string | null>(null);
  const [retainedFailure, setRetainedFailure] = useState<string | null>(null);
  const [statusRefreshing, setStatusRefreshing] = useState(false);
  const statusSectionRef = useRef<HTMLElement>(null), statusHeadingRef = useRef<HTMLHeadingElement>(null), refreshStatusRef = useRef<HTMLButtonElement>(null);
  const liveSectionRef = useRef<HTMLElement>(null), liveHeadingRef = useRef<HTMLHeadingElement>(null);
  const behaviorSectionRef = useRef<HTMLElement>(null), behaviorHeadingRef = useRef<HTMLHeadingElement>(null);
  const engineSelectRef = useRef<HTMLButtonElement>(null), liveProviderSelectRef = useRef<HTMLButtonElement>(null), routingSelectRef = useRef<HTMLButtonElement>(null);
  const fastModelInputRef = useRef<HTMLInputElement>(null), saveModelBtnRef = useRef<HTMLButtonElement>(null);
  const modeSelectRef = useRef<HTMLButtonElement>(null), hotkeyInputRef = useRef<HTMLInputElement>(null), saveHotkeyBtnRef = useRef<HTMLButtonElement>(null);
  const floatingPillRef = useRef<HTMLButtonElement>(null), ttsRepliesRef = useRef<HTMLButtonElement>(null), activeWindowRef = useRef<HTMLButtonElement>(null);
  const liveFailureRef = useRef<string | null>(null);
  const hotkeyInputId = useId();
  const hotkeyHintId = useId();
  const fastModelInputId = useId();
  const fastModelHintId = useId();

  const controlRefFor = useCallback((control: VoiceSaveControl): RefObject<HTMLElement | null> => {
    const map: Record<VoiceSaveControl, RefObject<HTMLElement | null>> = {
      engine: engineSelectRef,
      live_provider: liveProviderSelectRef,
      routing_mode: routingSelectRef,
      fast_model: saveModelBtnRef,
      mode: modeSelectRef,
      hotkey: saveHotkeyBtnRef,
      floating_pill: floatingPillRef,
      tts_replies: ttsRepliesRef,
      include_active_window_default: activeWindowRef,
    };
    return map[control];
  }, []);

  const {
    saveFailure,
    retryingSave,
    voiceSavePending,
    pendingControl,
    suppressedStoreError,
    saveStatusNotice,
    executeVoiceSave,
    changeRouting,
    retrySaveFailure,
    dismissSaveFailure,
  } = useVoiceSaveFlow({ voice, saving, controlRefFor, refreshLiveStatus, setLiveProvider });

  const refreshStatus = useCallback(async () => {
    setRetainedFailure(liveFailureRef.current);
    setStatusRefreshing(true);
    const result = await loadVoiceStatus();
    // A superseded check (StrictMode's first effect or a newer Refresh) resolves undefined and owns no
    // status; only the latest call may mark failure, and a success clears any earlier failure.
    if (result === undefined) return;
    setStatusRefreshing(false);
    setRetainedFailure(result === null ? "Couldn’t check voice readiness." : null);
  }, [loadVoiceStatus]);

  useEffect(() => {
    setHotkeyDraft(voice.hotkey);
  }, [voice.hotkey]);

  useEffect(() => {
    setFastModelDraft(voice.fast_talker_model ?? "");
  }, [voice.fast_talker_model]);

  useEffect(() => {
    void refreshStatus();
  }, [refreshStatus]);

  useEffect(() => {
    if (!overviewLoaded) return;
    const provider: LiveTalkerProvider = voice.live_provider ?? "local_hybrid";
    hydrateLiveProvider(provider);
    void refreshLiveStatus(provider);
  }, [overviewLoaded, voice.live_provider, hydrateLiveProvider, refreshLiveStatus]);

  const updateField = (
    control: VoiceSaveControl,
    controlLabel: string,
    targetEl: HTMLElement | null,
    patch: Partial<VoiceConfig>,
  ) => {
    void executeVoiceSave({
      control,
      controlLabel,
      targetEl,
      buildPayload: (current) => ({ ...current, ...patch }),
    });
  };

  const handleHotkeySubmit = (event: React.FormEvent) => {
    event.preventDefault();
    if (saving || voiceSavePending || !overviewLoaded) return;
    const trimmed = hotkeyDraft.trim();
    const validationError = validateVoiceHotkey(trimmed);
    if (validationError) {
      setHotkeyError(validationError);
      return;
    }
    setHotkeyError(null);
    const targetEl = document.activeElement === hotkeyInputRef.current ? hotkeyInputRef.current : saveHotkeyBtnRef.current;
    void executeVoiceSave({
      control: "hotkey",
      controlLabel: "Global shortcut",
      targetEl,
      buildPayload: (current) => ({ ...current, hotkey: trimmed }),
    });
  };

  const handleFastModelSubmit = (event: React.FormEvent) => {
    event.preventDefault();
    if (saving || voiceSavePending || !overviewLoaded) return;
    const trimmed = fastModelDraft.trim();
    const validationError = validateFastTalkerModel(trimmed);
    if (validationError) {
      setFastModelError(validationError);
      return;
    }
    setFastModelError(null);
    const targetEl = document.activeElement === fastModelInputRef.current ? fastModelInputRef.current : saveModelBtnRef.current;
    void executeVoiceSave({
      control: "fast_model",
      controlLabel: "Fast companion model",
      targetEl,
      buildPayload: (current) => {
        const next: VoiceConfig = { ...current };
        if (trimmed) next.fast_talker_model = trimmed;
        else delete next.fast_talker_model;
        return next;
      },
    });
  };

  const renderSaveBanner = (
    control: VoiceSaveControl,
    targetLabel: string,
    containerRef: RefObject<HTMLElement | null>,
    fallbackRef: RefObject<HTMLHeadingElement | null>,
  ) => (
    <InlineSaveErrorBanner
      message={saveFailure?.control === control ? saveFailure.message : null}
      controlKey={control}
      targetLabel={targetLabel}
      retrying={retryingSave && saveFailure?.control === control}
      containerRef={containerRef}
      fallbackRef={fallbackRef}
      recoveryTargetRef={controlRefFor(control)}
      onRetry={retrySaveFailure}
      onDismiss={dismissSaveFailure}
    />
  );

  const statusFailureMessage =
    voiceStatusError?.message ?? (statusRefreshing || !voiceStatus ? retainedFailure : null);
  useLayoutEffect(() => { liveFailureRef.current = statusFailureMessage; }, [statusFailureMessage]);
  const statusRetry = useRetryRecoveryFocus({ isError: Boolean(statusFailureMessage), refreshing: statusRefreshing, containerRef: statusSectionRef, fallbackRef: statusHeadingRef, recoveryTargetRef: refreshStatusRef });

  const { tone: readinessTone, label: readinessLabel } = deriveReadinessStatus(
    statusFailureMessage,
    voiceStatus,
    voice.enabled,
  );

  const notLoaded = !overviewLoaded;
  const saveBusy = (saving || voiceSavePending) && overviewLoaded;
  const topStoreError =
    voiceSavePending || (storeError && storeError === suppressedStoreError)
      ? null
      : storeError;
  const activeLiveProvider: LiveTalkerProvider = voice.live_provider ?? "local_hybrid";
  const voiceCopy = osVoiceCopy();
  const liveProviderOptions = buildLiveProviderOptions();
  const canSpeak = !statusFailureMessage && supportsVoiceFeature(voiceStatus, "tts_replies");
  const spokenHint = canSpeak
    ? "Read completed assistant replies aloud when Streaming Voice is enabled."
    : statusFailureMessage ? "Couldn’t verify speech playback. Refresh status to try again."
      : !voiceStatus ? "Checking speech playback…"
        : "Unavailable. This service does not report a local speech synthesizer.";
  const effectiveLiveError = liveCallError ?? liveStatusError;

  const { badge: liveBadge, detail: liveProviderDetail } = deriveLiveVoiceStatus({
    activeLiveProvider,
    statusFailureMessage,
    voiceStatus,
    voiceEnabled: voice.enabled,
    effectiveLiveError,
    liveStatusError,
    liveStatusLoaded,
    liveKeyConfigured,
    keychainLabel: voiceCopy.keychainLabel,
  });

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
      saving={notLoaded}
      toggleAriaDisabled={saveBusy}
      toggleLabel="Enable Streaming Voice"
      onToggle={(next) => {
        void togglePlugin("streaming_voice", next);
      }}
    >
      {saveStatusNotice ? <span className="sr-only" role="status" aria-live="polite">{saveStatusNotice}</span> : null}
      <PluginErrorBanner message={topStoreError?.message} onRetry={() => void loadOverview()} />

      <section ref={statusSectionRef} className="plugins-detail-card" aria-label="Speech engine and readiness">
        <div className="plugins-card-head">
          <h2 ref={statusHeadingRef} tabIndex={-1}>Speech engine &amp; readiness</h2>
          <div className="plugins-grant-actions">
            <StatusPill tone={readinessTone} label={readinessLabel} />
            <Button
              ref={refreshStatusRef} small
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
              ref={engineSelectRef}
              id="voice-engine-select"
              ariaLabel="Speech engine"
              value={voice.engine}
              disabled={notLoaded}
              ariaDisabled={saveBusy}
              aria-busy={pendingControl === "engine" || undefined}
              options={ENGINE_OPTIONS}
              onChange={(next) => updateField("engine", "Speech engine", engineSelectRef.current, { engine: next as VoiceEngineKind })}
            />
          </div>
        </div>
        {renderSaveBanner("engine", "Speech engine", statusSectionRef, statusHeadingRef)}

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
            <Button small {...statusRetry.buttonProps("speech recognizer", refreshStatus)} />
          </div>
        ) : voiceStatus?.error ? (
          <div className="plugins-banner plugins-banner-err" role="alert">
            <span>{voiceStatus.error}</span>
          </div>
        ) : null}
      </section>

      {voice.enabled && !voiceStatusError && supportsVoiceFeature(voiceStatus, "smart_dictation")
        ? <SmartDictationSettings /> : null}

      <section ref={liveSectionRef} className="plugins-detail-card" aria-label="Full-duplex live voice and voice picker">
        <div className="plugins-card-head">
          <h2 ref={liveHeadingRef} tabIndex={-1}>Full-duplex live voice &amp; voice picker</h2>
          <StatusPill tone={liveBadge.tone} label={liveBadge.label} />
        </div>

        {voice.routing_mode !== "chief_chat" && <>
        <div className="plugins-form-row">
          <div className="plugins-field">
            <label htmlFor="voice-live-provider-select">Live provider</label>
            <NativeSelect
              ref={liveProviderSelectRef}
              id="voice-live-provider-select"
              ariaLabel="Live provider"
              value={activeLiveProvider}
              disabled={notLoaded}
              ariaDisabled={saveBusy}
              aria-busy={pendingControl === "live_provider" || undefined}
              options={liveProviderOptions}
              onChange={(next) => {
                const provider = next as LiveTalkerProvider;
                void executeVoiceSave({
                  control: "live_provider",
                  controlLabel: "Live provider",
                  buildPayload: (current) => ({ ...current, live_provider: provider }),
                  targetEl: liveProviderSelectRef.current,
                  onSuccess: (saved) => {
                    setLiveProvider(saved.live_provider);
                    void refreshLiveStatus(saved.live_provider);
                  },
                });
              }}
            />
          </div>
        </div>
        {renderSaveBanner("live_provider", "Live provider", liveSectionRef, liveHeadingRef)}

        <div className="voice-provider-status-row">
          <span>{liveProviderDetail}</span>
          <a className="voice-provider-link" href={routeHref({ name: "settings", section: "providers" })}>
            Settings → Providers
          </a>
        </div>

        </>}
        <div className="plugins-form-row">
          <div className="plugins-field">
            <label htmlFor="voice-routing-mode-select">Voice routing mode</label>
            <NativeSelect
              ref={routingSelectRef}
              id="voice-routing-mode-select"
              ariaLabel="Voice routing mode"
              value={voice.routing_mode ?? "fast_companion"}
              disabled={notLoaded}
              ariaDisabled={saveBusy}
              aria-busy={pendingControl === "routing_mode" || undefined}
              options={ROUTING_MODE_OPTIONS}
              onChange={(next) => void changeRouting(next as VoiceRoutingMode)}
            />
          </div>
        </div>
        {renderSaveBanner("routing_mode", "Voice routing mode", liveSectionRef, liveHeadingRef)}

        {voice.routing_mode === "chief_chat" ? (
          <p className="field-hint">Voice Agent uses the model selected in your Chief of Staff chat.</p>
        ) : <>
        <form className="plugins-form-row" onSubmit={handleFastModelSubmit}>
          <div className="plugins-field">
            <label htmlFor={fastModelInputId}>Fast companion model</label>
            <input
              ref={fastModelInputRef}
              id={fastModelInputId}
              className="mono"
              type="text"
              value={fastModelDraft}
              disabled={notLoaded}
              readOnly={saveBusy}
              aria-disabled={saveBusy || undefined}
              aria-describedby={fastModelHintId}
              aria-invalid={fastModelError ? true : undefined}
              placeholder="Auto (fastest connected model)"
              onChange={(event) => {
                setFastModelDraft(event.target.value);
                if (fastModelError) setFastModelError(null);
              }}
            />
          </div>
          <Button
            ref={saveModelBtnRef}
            type="submit"
            tone="primary"
            small
            icon={pendingControl === "fast_model" ? <Loader2 size={16} className="spin" aria-hidden /> : undefined}
            aria-disabled={saveBusy || undefined}
            aria-busy={pendingControl === "fast_model" || undefined}
            disabled={notLoaded}
          >
            Save model
          </Button>
        </form>
        <p id={fastModelHintId} className="field-hint">
          Optional lightweight model override (for example gpt-4o-mini, claude-haiku-4-5, or
          gemini-2.5-flash). Leave blank to auto-pick from your connected provider.
        </p>
        {fastModelError ? (
          <p className="field-error" role="alert">
            {fastModelError}
          </p>
        ) : null}
        {renderSaveBanner("fast_model", "Fast companion model", liveSectionRef, liveHeadingRef)}

        </>}
        <VoicePickerContent title="Curated voices" voiceEnabled={voice.enabled} />
      </section>

      <VoiceModelPacksSection />

      <section ref={behaviorSectionRef} className="plugins-detail-card" aria-label="Shortcut and behavior">
        <h2 ref={behaviorHeadingRef} tabIndex={-1}>Shortcut &amp; capture behavior</h2>
        <div className="plugins-form-row">
          <div className="plugins-field">
            <label htmlFor="voice-mode-select">Voice mode</label>
            <NativeSelect
              ref={modeSelectRef}
              id="voice-mode-select"
              ariaLabel="Voice mode"
              value={voice.mode ?? "dictation"}
              disabled={notLoaded}
              ariaDisabled={saveBusy}
              aria-busy={pendingControl === "mode" || undefined}
              options={MODE_OPTIONS}
              onChange={(next) => updateField("mode", "Voice mode", modeSelectRef.current, { mode: next as VoiceInputMode })}
            />
          </div>
        </div>
        {renderSaveBanner("mode", "Voice mode", behaviorSectionRef, behaviorHeadingRef)}
        <form className="plugins-form-row" onSubmit={handleHotkeySubmit}>
          <div className="plugins-field">
            <label htmlFor={hotkeyInputId}>Global &amp; in-app shortcut</label>
            <input
              ref={hotkeyInputRef}
              id={hotkeyInputId}
              className="mono"
              type="text"
              value={hotkeyDraft}
              disabled={notLoaded}
              readOnly={saveBusy}
              aria-disabled={saveBusy || undefined}
              aria-describedby={hotkeyHintId}
              aria-invalid={hotkeyError ? true : undefined}
              placeholder={voiceCopy.hotkeyPlaceholder}
              onChange={(event) => {
                setHotkeyDraft(event.target.value);
                if (hotkeyError) setHotkeyError(null);
              }}
            />
          </div>
          <Button
            ref={saveHotkeyBtnRef}
            type="submit"
            tone="primary"
            small
            icon={pendingControl === "hotkey" ? <Loader2 size={16} className="spin" aria-hidden /> : undefined}
            aria-disabled={saveBusy || undefined}
            aria-busy={pendingControl === "hotkey" || undefined}
            disabled={notLoaded}
          >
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
        {renderSaveBanner("hotkey", "Global shortcut", behaviorSectionRef, behaviorHeadingRef)}

        <div className="setting-list">
          <div className="setting-line">
            <ToggleSwitch
              ref={floatingPillRef}
              className="pg-toggle-row"
              label="Floating Voice Pill"
              description="Show the compact floating voice indicator while dictating."
              checked={voice.floating_pill}
              disabled={notLoaded}
              ariaDisabled={saveBusy}
              onChange={(checked) => updateField("floating_pill", "Floating Voice Pill", floatingPillRef.current, { floating_pill: checked })}
            />
          </div>
          {renderSaveBanner("floating_pill", "Floating Voice Pill", behaviorSectionRef, behaviorHeadingRef)}
          <div className="setting-line">
            <ToggleSwitch
              ref={ttsRepliesRef}
              className="pg-toggle-row"
              label="Spoken replies"
              description={spokenHint}
              checked={voice.tts_replies}
              disabled={notLoaded || (pendingControl !== "tts_replies" && !canSpeak && !voice.tts_replies)}
              ariaDisabled={saveBusy}
              onChange={(checked) => updateField("tts_replies", "Spoken replies", ttsRepliesRef.current, { tts_replies: checked })}
            />
          </div>
          {renderSaveBanner("tts_replies", "Spoken replies", behaviorSectionRef, behaviorHeadingRef)}
          <div className="setting-line">
            <ToggleSwitch
              ref={activeWindowRef}
              className="pg-toggle-row"
              label="Include active window by default"
              description={`Attach the frontmost app and window name as context (${voiceCopy.excludedContextNote} are always excluded).`}
              checked={voice.include_active_window_default}
              disabled={notLoaded}
              ariaDisabled={saveBusy}
              onChange={(checked) => updateField("include_active_window_default", "Include active window by default", activeWindowRef.current, { include_active_window_default: checked })}
            />
          </div>
          {renderSaveBanner("include_active_window_default", "Include active window by default", behaviorSectionRef, behaviorHeadingRef)}
        </div>
      </section>
    </PluginDetailChrome>
  );
}
