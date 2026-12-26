import {
  ArrowUp,
  ChevronDown,
  ChevronUp,
  ExternalLink,
  Mic,
  MicOff,
  Volume2,
  VolumeX,
  X,
} from "lucide-react";
import { useEffect, useState, type JSX } from "react";
import {
  emitLivePillSync,
  formatElapsedTimer,
  invokeLivePillHide,
  invokeLivePillShow,
} from "../../live-pill";
import { useDictationStore } from "../state/dictationStore";
import { useLiveVoiceCallStore } from "../state/liveVoiceCallStore";
import { useLiveVoiceUiStore } from "../state/liveVoiceUiStore";
import { useVoiceStore } from "../state/voiceStore";
import "./liveVoiceHeader.css";

export interface LiveVoiceHeaderProps {
  threadId?: string;
}

function computeElapsedSeconds(startedAt: number | null, nowMs: number): number {
  if (startedAt === null) return 0;
  return Math.max(0, Math.floor((nowMs - startedAt) / 1000));
}

/**
 * Single unified Docked In-App Live Voice Header rendered above the main composer
 * whenever Streaming Voice is active, capturing, or holding finalized speech in `"main"`.
 * Auto-handoff to the native floating `live-pill` is owned exclusively by `LivePillCoordinator`.
 */
export function LiveVoiceHeader({
  threadId,
}: LiveVoiceHeaderProps = {}): JSX.Element | null {
  const voiceEnabled = useVoiceStore((state) => state.voiceEnabled);
  const modelReady = useVoiceStore((state) => state.modelReady);
  const autoDeliver = useVoiceStore((state) => state.autoDeliver);
  const phase = useVoiceStore((state) => state.phase);
  const paused = useVoiceStore((state) => state.paused);
  const vadActive = useVoiceStore((state) => state.vadActive);
  const partialText = useVoiceStore((state) => state.partialText);
  const finalText = useVoiceStore((state) => state.finalText);
  const pillOpen = useVoiceStore((state) => state.pillOpen);
  const error = useVoiceStore((state) => state.error);
  const activeThreadId = useVoiceStore((state) => state.activeThreadId);
  const startListening = useVoiceStore((state) => state.startListening);
  const pause = useVoiceStore((state) => state.pause);
  const stopListening = useVoiceStore((state) => state.stopListening);
  const closePill = useVoiceStore((state) => state.closePill);

  const dockedExpanded = useLiveVoiceUiStore((state) => state.dockedExpanded);
  const micMuted = useLiveVoiceUiStore((state) => state.micMuted);
  const speakerMuted = useLiveVoiceUiStore((state) => state.speakerMuted);
  const handedOffToPill = useLiveVoiceUiStore((state) => state.handedOffToPill);
  const sessionStartedAt = useLiveVoiceUiStore((state) => state.sessionStartedAt);
  const toggleExpanded = useLiveVoiceUiStore((state) => state.toggleExpanded);
  const setMicMuted = useLiveVoiceUiStore((state) => state.setMicMuted);
  const setSpeakerMuted = useLiveVoiceUiStore((state) => state.setSpeakerMuted);
  const handOffToPill = useLiveVoiceUiStore((state) => state.handOffToPill);
  const ensureSessionStarted = useLiveVoiceUiStore((state) => state.ensureSessionStarted);
  const clearSession = useLiveVoiceUiStore((state) => state.clearSession);

  const liveCallActive = useLiveVoiceCallStore((state) => state.active || state.status !== "idle");
  const dictationActive = useDictationStore((state) => state.active);
  const suppressedByOverlay = liveCallActive || dictationActive;

  const [nowMs, setNowMs] = useState(() => Date.now());

  const matchesThread = !threadId || !activeThreadId || activeThreadId === threadId;
  const hasCapturedText = Boolean(partialText.trim() || finalText.trim());
  const isLiveSession = !suppressedByOverlay && matchesThread && voiceEnabled && modelReady && autoDeliver && (phase !== "idle" || paused || micMuted);
  const isVisible = !suppressedByOverlay && matchesThread && voiceEnabled && modelReady && autoDeliver && (isLiveSession || hasCapturedText || Boolean(error && (pillOpen || sessionStartedAt !== null)));

  useEffect(() => {
    if (isLiveSession) {
      ensureSessionStarted(Date.now());
      setNowMs(Date.now());
    } else if (!isVisible) {
      clearSession();
    }
  }, [isLiveSession, isVisible, ensureSessionStarted, clearSession]);

  useEffect(() => {
    if (!isLiveSession || sessionStartedAt === null) return;
    const id = setInterval(() => {
      setNowMs(Date.now());
    }, 1000);
    return () => clearInterval(id);
  }, [isLiveSession, sessionStartedAt]);

  const elapsedSec = computeElapsedSeconds(sessionStartedAt, nowMs);

  if (suppressedByOverlay || !isVisible || handedOffToPill) {
    return null;
  }

  const effectiveMuted = micMuted || paused;
  const subtitle = error
    ? error
    : partialText.trim() ||
      finalText.trim() ||
      (effectiveMuted
        ? "Microphone muted"
        : phase === "thinking"
          ? "Sending…"
          : phase === "speaking"
            ? "Speaking…"
            : "Listening. Ask anything.");

  const showSendButton = !error && (phase === "listening" || phase === "thinking" || hasCapturedText);
  const canSend = phase !== "thinking" && (phase === "listening" || hasCapturedText);
  const sendLabel = phase === "idle" ? "Send" : "Stop & send";

  const handleToggleMic = () => {
    if (effectiveMuted) {
      setMicMuted(false);
      void startListening(threadId);
    } else {
      setMicMuted(true);
      void pause();
    }
  };

  const handleToggleSpeaker = () => {
    setSpeakerMuted(!speakerMuted);
  };

  const handlePopOut = () => {
    handOffToPill(false);
    void invokeLivePillShow({ mode: "voice" });
    void emitLivePillSync({
      mode: "voice",
      voicePhase: phase,
      voiceMuted: effectiveMuted,
      speakerMuted,
      voiceElapsedSec: elapsedSec,
      voiceCaption: partialText || finalText || "",
      vadActive,
    });
  };

  const handleSend = () => {
    void stopListening({ send: true });
  };

  const handleEnd = () => {
    clearSession();
    void closePill();
    void invokeLivePillHide();
  };

  return (
    <section
      className="lvh-header"
      data-testid="live-voice-header"
      data-collapsed={dockedExpanded ? "false" : "true"}
      role="region"
      aria-label="Orbyn Live voice"
    >
      <div className="lvh-bar">
        <div className="lvh-identity">
          <span
            className="lvh-dots"
            data-active={!effectiveMuted && phase !== "idle" ? "true" : "false"}
            data-muted={effectiveMuted ? "true" : "false"}
            aria-hidden="true"
          >
            <span className="lvh-dot" />
            <span className="lvh-dot" />
            <span className="lvh-dot" />
          </span>
          <span className="lvh-title">Orbyn Live</span>
          <span className="lvh-timer" data-testid="live-voice-timer">
            {formatElapsedTimer(elapsedSec)}
          </span>
        </div>

        <div className="lvh-controls">
          <button
            type="button"
            className="lvh-icon-btn"
            aria-label={effectiveMuted ? "Unmute microphone" : "Mute microphone"}
            aria-pressed={effectiveMuted}
            title={effectiveMuted ? "Unmute microphone" : "Mute microphone"}
            onClick={handleToggleMic}
          >
            {effectiveMuted ? <MicOff size={14} aria-hidden /> : <Mic size={14} aria-hidden />}
          </button>

          <button
            type="button"
            className="lvh-icon-btn"
            aria-label={speakerMuted ? "Unmute speaker" : "Mute speaker"}
            aria-pressed={speakerMuted}
            title={speakerMuted ? "Unmute speaker" : "Mute speaker"}
            onClick={handleToggleSpeaker}
          >
            {speakerMuted ? <VolumeX size={14} aria-hidden /> : <Volume2 size={14} aria-hidden />}
          </button>

          <button
            type="button"
            className="lvh-icon-btn"
            aria-label="Pop out to floating pill"
            title="Pop out to floating pill"
            onClick={handlePopOut}
          >
            <ExternalLink size={14} aria-hidden />
          </button>

          <button
            type="button"
            className="lvh-icon-btn"
            aria-label={dockedExpanded ? "Collapse live voice details" : "Expand live voice details"}
            aria-expanded={dockedExpanded}
            title={dockedExpanded ? "Collapse" : "Expand"}
            onClick={toggleExpanded}
          >
            {dockedExpanded ? <ChevronUp size={14} aria-hidden /> : <ChevronDown size={14} aria-hidden />}
          </button>

          {showSendButton ? (
            <button
              type="button"
              className="lvh-send-btn"
              disabled={!canSend}
              onClick={handleSend}
            >
              <ArrowUp size={13} aria-hidden />
              <span>{sendLabel}</span>
            </button>
          ) : null}

          <button
            type="button"
            className="lvh-end-btn"
            aria-label="End live voice"
            onClick={handleEnd}
          >
            <X size={13} aria-hidden />
            <span>End</span>
          </button>
        </div>
      </div>

      {dockedExpanded || error ? (
        <p
          className={error ? "lvh-subtitle lvh-subtitle-error" : "lvh-subtitle"}
          role={error ? "alert" : "status"}
          aria-live={error ? "assertive" : "polite"}
        >
          {subtitle}
        </p>
      ) : null}
    </section>
  );
}
