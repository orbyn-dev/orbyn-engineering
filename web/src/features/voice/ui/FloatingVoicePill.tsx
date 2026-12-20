import { X } from "lucide-react";
import { canSendPersonKey } from "../../../api/personKey";
import { BotFace } from "../../crew";
import { botStateForVoicePhase, useVoiceStore, type VoicePhase } from "../state/voiceStore";
import "./voice.css";

const WAVE_BARS = [0, 1, 2, 3, 4] as const;

const PHASE_TITLE: Record<VoicePhase, string> = {
  idle: "Voice ready",
  listening: "Listening",
  thinking: "Thinking",
  speaking: "Speaking",
  operating: "Operating",
};

/** Floating Chief of Staff Voice Pill mounted in the app shell. */
export function FloatingVoicePill() {
  const voiceEnabled = useVoiceStore((state) => state.voiceEnabled);
  const modelReady = useVoiceStore((state) => state.modelReady);
  const floatingPillEnabled = useVoiceStore((state) => state.floatingPillEnabled);
  const pillOpen = useVoiceStore((state) => state.pillOpen);
  const phase = useVoiceStore((state) => state.phase);
  const paused = useVoiceStore((state) => state.paused);
  const vadActive = useVoiceStore((state) => state.vadActive);
  const partialText = useVoiceStore((state) => state.partialText);
  const finalText = useVoiceStore((state) => state.finalText);
  const hotkey = useVoiceStore((state) => state.hotkey);
  const computerUseEnabled = useVoiceStore((state) => state.computerUseEnabled);
  const includeActiveWindow = useVoiceStore((state) => state.includeActiveWindow);
  const activeWindow = useVoiceStore((state) => state.activeWindow);
  const error = useVoiceStore((state) => state.error);
  const startListening = useVoiceStore((state) => state.startListening);
  const stopListening = useVoiceStore((state) => state.stopListening);
  const pause = useVoiceStore((state) => state.pause);
  const closePill = useVoiceStore((state) => state.closePill);
  const toggleIncludeActiveWindow = useVoiceStore((state) => state.toggleIncludeActiveWindow);

  const personAllowed = canSendPersonKey();
  if (!voiceEnabled || !modelReady || !floatingPillEnabled || !personAllowed || (!pillOpen && phase === "idle")) {
    return null;
  }

  const effectiveIncludeWindow = computerUseEnabled && includeActiveWindow;
  const captionText =
    partialText.trim() ||
    (paused
      ? `Paused — press ${hotkey} to resume`
      : phase === "listening"
        ? "Listening for Chief of Staff…"
        : finalText.trim() || "Ready for voice input");

  const windowChipTitle = computerUseEnabled
    ? effectiveIncludeWindow
      ? "Active window context will be attached"
      : "Attach active window context"
    : "Enable Computer Use (Beta) in Plugins to attach active window context";

  return (
    <section className="voice-pill" role="region" aria-label="Chief of Staff Voice">
      <div className="voice-pill-body">
        <div className="voice-pill-avatar">
          <BotFace
            role="chief_of_staff"
            faceStyle="mochi"
            size={32}
            state={botStateForVoicePhase(phase, vadActive)}
            label="Chief of Staff"
          />
        </div>

        <div className="voice-pill-center">
          <div className="voice-pill-head">
            <span className="voice-pill-phase">{PHASE_TITLE[phase]}</span>
            <kbd className="voice-hotkey">{hotkey}</kbd>
            <span
              className="voice-wave"
              data-vad={vadActive ? "true" : undefined}
              data-phase={phase}
              aria-hidden="true"
            >
              {WAVE_BARS.map((index) => (
                <span key={index} className="voice-wave-bar" />
              ))}
            </span>
          </div>

          {error ? (
            <p className="voice-pill-caption voice-pill-error" role="status">
              {error}
            </p>
          ) : (
            <p className="voice-pill-caption">{captionText}</p>
          )}
        </div>

        <button
          type="button"
          className="voice-pill-close"
          aria-label="Close"
          title="Close"
          onClick={() => {
            void closePill();
          }}
        >
          <X size={14} aria-hidden />
        </button>
      </div>

      <div className="voice-pill-footer">
        <button
          type="button"
          className="voice-window-chip"
          disabled={!computerUseEnabled}
          aria-pressed={effectiveIncludeWindow}
          title={windowChipTitle}
          onClick={() => toggleIncludeActiveWindow()}
        >
          <span>Include active window</span>
          {effectiveIncludeWindow && activeWindow?.app_name ? (
            <span className="mono">({activeWindow.app_name})</span>
          ) : null}
        </button>

        <div className="voice-pill-actions">
          {phase === "listening" ? (
            <button
              type="button"
              className="voice-pill-btn"
              onClick={() => {
                void pause();
              }}
            >
              Pause
            </button>
          ) : (
            <button
              type="button"
              className="voice-pill-btn"
              onClick={() => {
                void startListening();
              }}
            >
              Resume
            </button>
          )}
          <button
            type="button"
            className="voice-pill-btn voice-pill-btn-primary"
            disabled={phase === "idle" && !partialText.trim() && !finalText.trim()}
            onClick={() => {
              void stopListening({ send: true });
            }}
          >
            Stop
          </button>
        </div>
      </div>
    </section>
  );
}
