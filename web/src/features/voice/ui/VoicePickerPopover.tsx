import { useEffect, useId, useRef, type JSX } from "react";
import { usePopover } from "../../../ui/usePopover";
import {
  VOICE_LANGUAGE_OPTIONS,
  VOICE_SPEED_MAX,
  VOICE_SPEED_MIN,
  VOICE_SPEED_STEP,
  formatVoiceSpeed,
  useLiveVoiceCallStore,
} from "../state/liveVoiceCallStore";
import "./voiceDuplex.css";

export interface VoicePickerContentProps {
  selectedVoiceId?: string;
  onSelectVoice?: (voiceId: string) => void;
  title?: string | null;
  className?: string;
  voiceEnabled?: boolean;
}

/** Curated 2-column Voice Picker with 0.75x–1.5x speed slider, 1-click preview toggle, and Language selector. */
export function VoicePickerContent({
  selectedVoiceId,
  onSelectVoice,
  title = "Voice Picker",
  className,
  voiceEnabled = true,
}: VoicePickerContentProps = {}): JSX.Element {
  const speedId = useId();
  const langId = useId();
  const catalog = useLiveVoiceCallStore((s) => s.catalog);
  const catalogLoaded = useLiveVoiceCallStore((s) => s.catalogLoaded);
  const storeVoiceId = useLiveVoiceCallStore((s) => s.voiceId);
  const speed = useLiveVoiceCallStore((s) => s.speed);
  const language = useLiveVoiceCallStore((s) => s.language);
  const previewingVoiceId = useLiveVoiceCallStore((s) => s.previewingVoiceId);
  const loadCatalog = useLiveVoiceCallStore((s) => s.loadCatalog);
  const setVoiceId = useLiveVoiceCallStore((s) => s.setVoiceId);
  const setSpeed = useLiveVoiceCallStore((s) => s.setSpeed);
  const setLanguage = useLiveVoiceCallStore((s) => s.setLanguage);
  const togglePreview = useLiveVoiceCallStore((s) => s.togglePreview);

  const activeVoiceId = selectedVoiceId ?? storeVoiceId;

  useEffect(() => {
    if (!catalogLoaded) void loadCatalog();
  }, [catalogLoaded, loadCatalog]);

  const handleSelect = (voiceId: string) => (onSelectVoice ? onSelectVoice(voiceId) : setVoiceId(voiceId));

  return (
    <div className={className ? `vp-panel ${className}` : "vp-panel"} data-voice-picker="2-col">
      <div className="vp-head">
        {title !== null ? <p className="vp-title">{title}</p> : <span />}
        <label className="vp-lang-wrap" htmlFor={langId} data-voice-lang={language}>
          <span className="vp-lang-prefix">Language:</span>
          <select id={langId} className="vp-lang-select" aria-label="Voice language" value={language} onChange={(e) => setLanguage(e.target.value)}>
            {VOICE_LANGUAGE_OPTIONS.map((opt) => <option key={opt.value} value={opt.value}>{opt.label}</option>)}
          </select>
          <span className="vp-lang-caret" aria-hidden="true">▾</span>
        </label>
      </div>

      <div className="vp-speed-row" data-speed-slider="0.75-1.5">
        <label className="vp-speed-label" htmlFor={speedId}>Speed</label>
        <input
          id={speedId} type="range" className="vp-speed-input"
          min={VOICE_SPEED_MIN} max={VOICE_SPEED_MAX} step={VOICE_SPEED_STEP} value={speed}
          aria-label="Voice speed" aria-valuetext={formatVoiceSpeed(speed)}
          onChange={(e) => setSpeed(Number(e.target.value))}
        />
        <span className="vp-speed-value" data-testid="voice-speed-readout">{formatVoiceSpeed(speed)}</span>
      </div>

      <div className="vp-grid" role="group" aria-label="Curated voices">
        {catalog.map((preset) => {
          const selected = preset.id === activeVoiceId;
          const previewing = preset.id === previewingVoiceId;
          return (
            <div key={preset.id} className="vp-card" data-voice-card={preset.id} data-selected={selected ? "true" : "false"}>
              <div className="vp-card-top">
                <button type="button" className="vp-card-select" aria-pressed={selected} onClick={() => handleSelect(preset.id)}>
                  <strong className="vp-card-name">{preset.name}</strong>
                  <span className="vp-card-tagline">{preset.tagline}</span>
                </button>
                <button
                  type="button" className="vp-preview-btn"
                  aria-label={previewing ? `Pause preview ${preset.name}` : `Preview ${preset.name}`}
                  aria-pressed={previewing} title={previewing ? `Pause ${preset.name}` : `Preview ${preset.name}`}
                  onClick={(e) => { e.stopPropagation(); void togglePreview(preset.id); }}
                >
                  {previewing ? "❚❚" : "▷"}
                </button>
              </div>
              <div className="vp-card-foot">
                {selected ? (
                  voiceEnabled ? (
                    <span className="vp-bot-badge" data-active-voice-badge="true">Active</span>
                  ) : (
                    <span className="vp-avail-label" data-active-voice-badge="false">Selected</span>
                  )
                ) : (
                  <span className="vp-avail-label">Available</span>
                )}
              </div>
            </div>
          );
        })}
      </div>
    </div>
  );
}

export interface VoicePickerPopoverProps extends VoicePickerContentProps {
  open: boolean;
  trigger: () => HTMLElement | null | undefined;
  onClose: () => void;
}

/** Anchored popover wrapper for `VoicePickerContent`. */
export function VoicePickerPopover({ open, trigger, onClose, ...contentProps }: VoicePickerPopoverProps): JSX.Element | null {
  const rootRef = useRef<HTMLDivElement>(null);
  usePopover({ kind: "fields", root: rootRef, trigger, active: open, onClose, resize: "keep" });
  if (!open) return null;
  return (
    <div ref={rootRef} className="vp-popover" role="dialog" aria-label="Voice Picker" data-testid="voice-picker-popover">
      <VoicePickerContent {...contentProps} />
    </div>
  );
}
