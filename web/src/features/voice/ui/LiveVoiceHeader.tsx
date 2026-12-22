import {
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
  LIVE_PILL_ACTION_EVENT,
  emitLivePillSync,
  formatElapsedTimer,
  invokeLivePillHide,
  invokeLivePillShow,
  listenLivePillEvent,
  type LivePillActionPayload,
} from "../../live-pill";
import { useLiveVoiceUiStore } from "../state/liveVoiceUiStore";
import { useVoiceStore } from "../state/voiceStore";
import "./liveVoiceHeader.css";

export interface LiveVoiceHeaderProps {
  threadId?: string;
  /** Disable window blur/visibility automatic handoff (useful for isolated tests/previews). */
  disableAutoHandoff?: boolean;
}

function computeElapsedSeconds(startedAt: number | null, nowMs: number): number {
  if (startedAt === null) return 0;
  return Math.max(0, Math.floor((nowMs - startedAt) / 1000));
}

function isLivePillAction(value: unknown): value is LivePillActionPayload {
  return typeof value === "object" && value !== null && "kind" in value;
}

/**
 * Docked In-App Live Voice Header (Antigravity layout) rendered cleanly above the main composer
 * when Streaming Voice is active in `"main"`. Hands off to the native floating `live-pill` when
 * the user clicks pop-out or switches away from the main window.
 */
export function LiveVoiceHeader({
  threadId,
  disableAutoHandoff = false,
}: LiveVoiceHeaderProps = {}): JSX.Element | null {
  const voiceEnabled = useVoiceStore((state) => state.voiceEnabled);
  const modelReady = useVoiceStore((state) => state.modelReady);
  const phase = useVoiceStore((state) => state.phase);
  const paused = useVoiceStore((state) => state.paused);
  const vadActive = useVoiceStore((state) => state.vadActive);
  const partialText = useVoiceStore((state) => state.partialText);
  const finalText = useVoiceStore((state) => state.finalText);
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
  const toggleSpeakerMuted = useLiveVoiceUiStore((state) => state.toggleSpeakerMuted);
  const handOffToPill = useLiveVoiceUiStore((state) => state.handOffToPill);
  const dockInApp = useLiveVoiceUiStore((state) => state.dockInApp);
  const ensureSessionStarted = useLiveVoiceUiStore((state) => state.ensureSessionStarted);
  const clearSession = useLiveVoiceUiStore((state) => state.clearSession);

  const [nowMs, setNowMs] = useState(() => Date.now());

  const matchesThread = !threadId || !activeThreadId || activeThreadId === threadId;
  const isLiveSession =
    matchesThread && voiceEnabled && modelReady && (phase !== "idle" || paused || micMuted);

  useEffect(() => {
    if (isLiveSession) {
      ensureSessionStarted(Date.now());
      setNowMs(Date.now());
    } else {
      clearSession();
    }
  }, [isLiveSession, ensureSessionStarted, clearSession]);

  useEffect(() => {
    if (!isLiveSession || sessionStartedAt === null) return;
    const id = setInterval(() => {
      setNowMs(Date.now());
    }, 1000);
    return () => clearInterval(id);
  }, [isLiveSession, sessionStartedAt]);

  const elapsedSec = computeElapsedSeconds(sessionStartedAt, nowMs);

  // Push live state snapshots to the native floating pill while handed off.
  useEffect(() => {
    if (!isLiveSession || !handedOffToPill) return;
    void emitLivePillSync({
      mode: "voice",
      voicePhase: phase,
      voiceMuted: micMuted || paused,
      speakerMuted,
      voiceElapsedSec: elapsedSec,
      voiceCaption: partialText || finalText || "",
      vadActive,
    });
  }, [
    isLiveSession,
    handedOffToPill,
    phase,
    micMuted,
    paused,
    speakerMuted,
    elapsedSec,
    partialText,
    finalText,
    vadActive,
  ]);

  // Listen for actions emitted from the floating pill back into main.
  useEffect(() => {
    if (!isLiveSession) return;
    return listenLivePillEvent(LIVE_PILL_ACTION_EVENT, (payload) => {
      if (!isLivePillAction(payload)) return;
      if (payload.kind === "voice_end") {
        clearSession();
        void stopListening({ send: false, cancel: true });
        void closePill();
      } else if (payload.kind === "voice_toggle_mute") {
        setMicMuted(payload.muted);
        if (payload.muted) {
          void pause();
        } else {
          void startListening(threadId);
        }
      } else if (payload.kind === "speaker_toggle_mute") {
        useLiveVoiceUiStore.getState().setSpeakerMuted(payload.muted);
      } else if (payload.kind === "dock_in_app") {
        dockInApp();
        void invokeLivePillHide();
      }
    });
  }, [isLiveSession, threadId, clearSession, closePill, dockInApp, pause, setMicMuted, startListening, stopListening]);

  // Hand off cleanly to the floating pill when the user switches away from `"main"`.
  useEffect(() => {
    if (!isLiveSession || disableAutoHandoff) return;

    const handleLeaveMain = () => {
      const ui = useLiveVoiceUiStore.getState();
      if (!ui.handedOffToPill) {
        ui.handOffToPill(true);
        void invokeLivePillShow({ mode: "voice" });
      }
    };

    const handleReturnToMain = () => {
      const ui = useLiveVoiceUiStore.getState();
      if (ui.handedOffToPill && ui.autoHandedOff) {
        ui.dockInApp();
        void invokeLivePillHide();
      }
    };

    const onVisibilityChange = () => {
      if (document.visibilityState === "hidden") {
        handleLeaveMain();
      } else {
        handleReturnToMain();
      }
    };

    window.addEventListener("blur", handleLeaveMain);
    window.addEventListener("focus", handleReturnToMain);
    document.addEventListener("visibilitychange", onVisibilityChange);
    return () => {
      window.removeEventListener("blur", handleLeaveMain);
      window.removeEventListener("focus", handleReturnToMain);
      document.removeEventListener("visibilitychange", onVisibilityChange);
    };
  }, [isLiveSession, disableAutoHandoff]);

  if (!isLiveSession || handedOffToPill) {
    return null;
  }

  const effectiveMuted = micMuted || paused;
  const subtitle = error
    ? error
    : effectiveMuted
      ? "Microphone muted"
      : partialText.trim() ||
        finalText.trim() ||
        (phase === "thinking"
          ? "Thinking…"
          : phase === "speaking"
            ? "Speaking…"
            : "Listening. Ask anything.");

  const handleToggleMic = () => {
    if (effectiveMuted) {
      setMicMuted(false);
      void startListening(threadId);
    } else {
      setMicMuted(true);
      void pause();
    }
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

  const handleEnd = () => {
    clearSession();
    void stopListening({ send: false, cancel: true });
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
            onClick={toggleSpeakerMuted}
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

      {dockedExpanded ? (
        <p
          className={error ? "lvh-subtitle lvh-subtitle-error" : "lvh-subtitle"}
          role="status"
          aria-live="polite"
        >
          {subtitle}
        </p>
      ) : null}
    </section>
  );
}
