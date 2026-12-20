import { Mic, Square } from "lucide-react";
import { canSendPersonKey } from "../../../api/personKey";
import { IconButton } from "../../../ui/controls";
import { useVoiceStore } from "../state/voiceStore";
import "./voice.css";

const WAVE_BARS = [0, 1, 2, 3, 4] as const;

export interface ComposerVoiceButtonProps {
  threadId?: string;
  disabled?: boolean;
  /** Draws as a composer + menu row instead of a bar icon button. */
  menu?: boolean;
}

/** Subtle composer toolbar button to start or stop Streaming Voice to Chief of Staff. */
export function ComposerVoiceButton({ threadId, disabled, menu = false }: ComposerVoiceButtonProps) {
  const voiceEnabled = useVoiceStore((state) => state.voiceEnabled);
  const modelReady = useVoiceStore((state) => state.modelReady);
  const phase = useVoiceStore((state) => state.phase);
  const hotkey = useVoiceStore((state) => state.hotkey);
  const activeThreadId = useVoiceStore((state) => state.activeThreadId);
  const toggleRecording = useVoiceStore((state) => state.toggleRecording);
  const personAllowed = canSendPersonKey();

  if (!voiceEnabled || !modelReady) return null;

  const isListening =
    phase === "listening" && (!threadId || !activeThreadId || activeThreadId === threadId);
  const isDisabled = Boolean(disabled) || !personAllowed;
  const title = !personAllowed
    ? "Open the desktop app to use Streaming Voice"
    : `Talk to Chief of Staff (in-app shortcut: ${hotkey})`;

  if (menu) {
    return (
      <button
        type="button"
        role="menuitem"
        className="composer-plus-item"
        aria-label="Talk to Chief of Staff"
        title={title}
        data-listening={isListening ? "true" : "false"}
        disabled={isDisabled}
        onClick={() => {
          void toggleRecording(threadId);
        }}
      >
        {isListening ? <Square size={14} fill="currentColor" aria-hidden /> : <Mic size={17} aria-hidden />}
        <span className="composer-plus-label">Talk to Chief of Staff</span>
      </button>
    );
  }

  return (
    <IconButton
      label="Talk to Chief of Staff"
      pressed={isListening}
      title={title}
      className="voice-composer-btn"
      data-listening={isListening ? "true" : "false"}
      disabled={isDisabled}
      onClick={() => {
        void toggleRecording(threadId);
      }}
    >
      {isListening ? <Square size={12} fill="currentColor" aria-hidden /> : <Mic size={16} aria-hidden />}
    </IconButton>
  );
}

export interface ComposerVoiceTrayProps {
  threadId?: string;
}

/** Compact monochrome strip above the composer field showing live VAD, waveform, and transcript. */
export function ComposerVoiceTray({ threadId }: ComposerVoiceTrayProps) {
  const voiceEnabled = useVoiceStore((state) => state.voiceEnabled);
  const modelReady = useVoiceStore((state) => state.modelReady);
  const phase = useVoiceStore((state) => state.phase);
  const vadActive = useVoiceStore((state) => state.vadActive);
  const partialText = useVoiceStore((state) => state.partialText);
  const finalText = useVoiceStore((state) => state.finalText);
  const error = useVoiceStore((state) => state.error);
  const activeThreadId = useVoiceStore((state) => state.activeThreadId);
  const stopListening = useVoiceStore((state) => state.stopListening);
  const dismissTray = useVoiceStore((state) => state.dismissTray);

  const matchesThread = !threadId || !activeThreadId || activeThreadId === threadId;
  const visible =
    matchesThread &&
    voiceEnabled &&
    modelReady &&
    (phase !== "idle" || Boolean(partialText) || Boolean(finalText) || Boolean(error));
  if (!visible) return null;

  const hasSendableText = Boolean(partialText.trim() || finalText.trim());
  const canSend = phase === "listening" || hasSendableText;
  const primaryLabel = phase === "idle" ? "Send" : "Stop & send";

  return (
    <div className="voice-tray" role="status" aria-live="polite" aria-label="Streaming Voice capture">
      <div className="voice-tray-main">
        <span className="voice-vad-dot" data-vad={vadActive ? "true" : "false"} aria-hidden="true" />
        <span className="voice-wave" data-vad={vadActive ? "true" : undefined} aria-hidden="true">
          {WAVE_BARS.map((index) => (
            <span key={index} className="voice-wave-bar" />
          ))}
        </span>
        {error ? (
          <span className="voice-tray-caption voice-tray-error">{error}</span>
        ) : (
          <span className="voice-tray-caption">
            {partialText ||
              finalText ||
              (phase === "thinking" ? "Sending…" : "Listening for Chief of Staff…")}
          </span>
        )}
      </div>
      <div className="voice-tray-actions">
        <button
          type="button"
          className="voice-tray-btn voice-tray-btn-primary"
          disabled={phase === "thinking" || !canSend}
          onClick={() => {
            void stopListening({ send: true });
          }}
        >
          {primaryLabel}
        </button>
        <button
          type="button"
          className="voice-tray-btn"
          onClick={() => {
            void dismissTray();
          }}
        >
          Dismiss
        </button>
      </div>
    </div>
  );
}
