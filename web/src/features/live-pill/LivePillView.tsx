import {
  GripVertical,
  Mic,
  MicOff,
  Monitor,
  Pause,
  Play,
  ShieldAlert,
  Volume2,
  VolumeX,
  X,
} from "lucide-react";
import { useEffect, useRef, useState, type JSX, type MouseEvent } from "react";
import {
  emitLivePillAction,
  invokeLivePillHide,
  invokeLivePillSetBounds,
  invokeLivePillState,
  invokePillComputerPanicStop,
  invokePillComputerSafetyStop,
  releaseLivePillFocus,
  startLivePillDrag,
  subscribeLivePillEvents,
} from "./livePillBridge";
import {
  INITIAL_LIVE_PILL_SNAPSHOT,
  formatElapsedTimer,
  formatShortcutBadge,
  parseInitialModeFromHash,
  pillDimensionsForMode,
  resolveEffectivePillMode,
  type LivePillApprovalDecision,
  type LivePillSnapshot,
} from "./livePillModel";
import "./livePill.css";

export interface LivePillViewProps {
  /** Optional initial state override (used in unit tests and visual previews). */
  initialState?: Partial<LivePillSnapshot>;
  /** Disable native Tauri IPC / event listeners (for isolated tests and previews). */
  disableBridge?: boolean;
  onControlComputer?: () => void;
  onStartVoice?: () => void;
  onEndVoice?: () => void;
  onToggleMute?: (muted: boolean) => void;
  onToggleSpeaker?: (muted: boolean) => void;
  onDecideApproval?: (approvalId: string, decision: LivePillApprovalDecision) => void;
  onPanicStop?: () => void;
  onPauseToggle?: (paused: boolean) => void;
  onDismiss?: () => void;
}

function buildInitialSnapshot(override?: Partial<LivePillSnapshot>): LivePillSnapshot {
  const hashMode =
    typeof window !== "undefined" ? parseInitialModeFromHash(window.location.hash) : null;
  return {
    ...INITIAL_LIVE_PILL_SNAPSHOT,
    ...(hashMode ? { mode: hashMode } : {}),
    ...(hashMode === "voice"
      ? {
          voicePhase: "listening",
          voiceCaption: "Listening. Ask anything.",
        }
      : {}),
    ...(hashMode === "approval"
      ? {
          computerActive: true,
          computerAppName: "Terminal",
          pendingApproval: {
            id: "preview-approval",
            appName: "Terminal",
            actionSummary: "Run pytest tests/unit",
          },
        }
      : {}),
    ...override,
  };
}

/**
 * Always-on-top non-activating Floating Pill rendered at `#/live-pill`.
 * Supports three frosted-glass states: Skydive Ready, Live Voice Orb, and Floating Approval / Takeover.
 * All voice capture and approval persistence stay owned by `"main"` via typed `live_pill_action` / `live_pill_sync`.
 */
export function LivePillView({
  initialState,
  disableBridge = false,
  onControlComputer,
  onStartVoice,
  onEndVoice,
  onToggleMute,
  onToggleSpeaker,
  onDecideApproval,
  onPanicStop,
  onPauseToggle,
  onDismiss,
}: LivePillViewProps = {}): JSX.Element {
  const [state, setState] = useState<LivePillSnapshot>(() => buildInitialSnapshot(initialState));
  const [busyApprovalId, setBusyApprovalId] = useState<string | null>(null);
  const hasLiveUpdateRef = useRef(false);

  const effectiveMode = resolveEffectivePillMode(state);
  const isVoiceRunning =
    effectiveMode === "voice" && state.voicePhase !== "idle" && !state.voiceMuted;
  const decisionBusy =
    busyApprovalId !== null && state.pendingApproval?.id === busyApprovalId;

  useEffect(() => {
    if (disableBridge) return;
    let active = true;
    void invokeLivePillState().then((nativeState) => {
      if (!active || !nativeState || hasLiveUpdateRef.current) return;
      setState((prev) => ({
        ...prev,
        mode: nativeState.mode,
        ...(nativeState.mode === "voice" && prev.voicePhase === "idle"
          ? { voicePhase: "listening" }
          : {}),
      }));
    });

    const unsub = subscribeLivePillEvents({
      onNativeState: (nativeState) => {
        hasLiveUpdateRef.current = true;
        setState((prev) => ({
          ...prev,
          mode: nativeState.mode,
          ...(nativeState.mode === "voice" && prev.voicePhase === "idle"
            ? { voicePhase: "listening" }
            : {}),
        }));
      },
      onSync: (patch) => {
        hasLiveUpdateRef.current = true;
        setState((prev) => ({ ...prev, ...patch }));
        if ("pendingApproval" in patch || "decisionError" in patch) {
          setBusyApprovalId(null);
        }
      },
      onTranscript: (event) => {
        hasLiveUpdateRef.current = true;
        setState((prev) => ({
          ...prev,
          voiceCaption: event.text || prev.voiceCaption,
          vadActive: event.vadActive,
          audioLevel: event.audioLevel,
        }));
      },
      onPausedByHuman: (message) => {
        hasLiveUpdateRef.current = true;
        setState((prev) => ({
          ...prev,
          mode: "approval",
          computerActive: true,
          computerPaused: true,
          pauseReason: message ?? "Paused — you took control",
        }));
      },
      onAborted: () => {
        hasLiveUpdateRef.current = true;
        setBusyApprovalId(null);
        setState((prev) => ({
          ...prev,
          mode: prev.voicePhase !== "idle" ? "voice" : "ready",
          computerActive: false,
          computerPaused: false,
          pendingApproval: null,
          decisionError: null,
          pauseReason: null,
        }));
      },
      onInterrupted: () => {
        hasLiveUpdateRef.current = true;
        setState((prev) => ({
          ...prev,
          pauseReason: "Current step interrupted",
        }));
      },
    });
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented || event.metaKey || event.ctrlKey || event.altKey) return;
      (document.activeElement as HTMLElement | null)?.blur?.();
      void releaseLivePillFocus().catch(() => undefined);
    };
    window.addEventListener("keydown", onKeyDown);
    return () => { active = false; window.removeEventListener("keydown", onKeyDown); unsub(); };
  }, [disableBridge]);

  useEffect(() => {
    if (disableBridge) return;
    const dims = pillDimensionsForMode(effectiveMode);
    void invokeLivePillSetBounds(dims);
  }, [disableBridge, effectiveMode]);

  useEffect(() => {
    if (!isVoiceRunning) return;
    const interval = setInterval(() => {
      setState((prev) => ({ ...prev, voiceElapsedSec: prev.voiceElapsedSec + 1 }));
    }, 1000);
    return () => clearInterval(interval);
  }, [isVoiceRunning]);

  const handleDragMouseDown = (event: MouseEvent<HTMLButtonElement>) => {
    if (event.button !== 0) return;
    event.preventDefault();
    if (!disableBridge) {
      startLivePillDrag();
    }
  };

  const sendAction = (action: Parameters<typeof emitLivePillAction>[0]) => {
    void emitLivePillAction(action).catch(() => undefined);
  };

  const handleControlComputer = () => {
    hasLiveUpdateRef.current = true;
    setState((prev) => ({ ...prev, mode: "approval", computerActive: true }));
    onControlComputer?.();
    if (!disableBridge) {
      sendAction({ kind: "control_computer" });
    }
  };

  const handleStartVoice = () => {
    hasLiveUpdateRef.current = true;
    setState((prev) => ({
      ...prev,
      mode: "voice",
      voicePhase: "listening",
      voiceMuted: false,
      voiceElapsedSec: 0,
      voiceCaption: "",
    }));
    onStartVoice?.();
    if (!disableBridge) {
      sendAction({ kind: "voice_start" });
    }
  };

  const handleToggleMute = () => {
    hasLiveUpdateRef.current = true;
    const nextMuted = !state.voiceMuted;
    setState((prev) => ({ ...prev, voiceMuted: nextMuted }));
    onToggleMute?.(nextMuted);
    if (!disableBridge) {
      sendAction({ kind: "voice_toggle_mute", muted: nextMuted });
    }
  };

  const handleToggleSpeaker = () => {
    hasLiveUpdateRef.current = true;
    const nextMuted = !state.speakerMuted;
    setState((prev) => ({ ...prev, speakerMuted: nextMuted }));
    onToggleSpeaker?.(nextMuted);
    if (!disableBridge) {
      sendAction({ kind: "speaker_toggle_mute", muted: nextMuted });
    }
  };

  const handleEndVoice = () => {
    hasLiveUpdateRef.current = true;
    setState((prev) => ({
      ...prev,
      mode: "ready",
      voicePhase: "idle",
      voiceMuted: false,
      vadActive: false,
      voiceElapsedSec: 0,
      voiceCaption: "",
    }));
    onEndVoice?.();
    if (!disableBridge) {
      sendAction({ kind: "voice_end" });
    }
  };

  const handleDismiss = () => {
    hasLiveUpdateRef.current = true;
    onDismiss?.();
    if (!disableBridge) {
      sendAction({ kind: "dismiss" });
      void invokeLivePillHide();
    }
  };

  const handleApproval = (decision: LivePillApprovalDecision) => {
    const approval = state.pendingApproval;
    if (!approval || decisionBusy) return;
    hasLiveUpdateRef.current = true;
    setBusyApprovalId(approval.id);
    setState((prev) => ({ ...prev, decisionError: null }));
    onDecideApproval?.(approval.id, decision);
    if (!disableBridge) {
      void emitLivePillAction({
        kind: "approval_decide",
        approvalId: approval.id,
        decision,
        appId: approval.appId ?? null,
        bundleOrAumid: approval.bundleOrAumid ?? null,
        displayName: approval.appName,
      }).catch(() => {
        setBusyApprovalId((current) => (current === approval.id ? null : current));
        setState((prev) =>
          prev.pendingApproval?.id === approval.id
            ? { ...prev, decisionError: "Couldn't send decision to Orbyn. Try again." }
            : prev,
        );
      });
    }
  };

  const handlePanicStop = () => {
    hasLiveUpdateRef.current = true;
    setBusyApprovalId(null);
    onPanicStop?.();
    setState((prev) => ({
      ...prev,
      mode: prev.voicePhase !== "idle" ? "voice" : "ready",
      computerActive: false,
      computerPaused: false,
      pendingApproval: null,
      decisionError: null,
      pauseReason: null,
    }));
    if (!disableBridge) {
      void invokePillComputerPanicStop().catch(() => {
        setState((prev) => ({
          ...prev,
          mode: "approval",
          computerActive: true,
          decisionError: "Couldn't send panic stop. Try pressing Esc twice.",
        }));
      });
      sendAction({ kind: "computer_panic_stop" });
    }
  };

  const handlePauseToggle = () => {
    hasLiveUpdateRef.current = true;
    const nextPaused = !state.computerPaused;
    setState((prev) => ({
      ...prev,
      computerPaused: nextPaused,
      pauseReason: nextPaused ? "Paused — you took control" : null,
    }));
    onPauseToggle?.(nextPaused);
    if (!disableBridge) {
      if (nextPaused) {
        void invokePillComputerSafetyStop().catch(() => undefined);
        sendAction({ kind: "computer_pause" });
      } else {
        sendAction({ kind: "computer_resume" });
      }
    }
  };

  const isMac =
    typeof navigator === "undefined" || /mac/i.test(navigator.platform || "Mac");
  const shortcutBadge = formatShortcutBadge(state.shortcut, isMac);

  return (
    <div className="lp-viewport" data-testid="live-pill-viewport">
      <section
        className="lp-pill"
        data-testid="live-pill"
        data-mode={effectiveMode}
        role="region"
        aria-label="Orbyn Live floating pill"
      >
        {effectiveMode === "ready" ? (
          <>
            <button
              type="button"
              className="lp-drag-handle"
              aria-label="Move floating pill"
              title="Drag to move"
              onMouseDown={handleDragMouseDown}
            >
              <GripVertical size={14} aria-hidden />
            </button>
            <button
              type="button"
              className="lp-ready-cta"
              onClick={handleControlComputer}
            >
              <Monitor size={14} aria-hidden />
              <span>Control computer</span>
            </button>
            <button
              type="button"
              className="lp-icon-btn"
              aria-label="Start Live Voice"
              title={`Start Live Voice (${shortcutBadge})`}
              onClick={handleStartVoice}
            >
              <Mic size={15} aria-hidden />
            </button>
            <kbd className="lp-shortcut" aria-label={`Shortcut ${shortcutBadge}`}>
              {shortcutBadge}
            </kbd>
            <button
              type="button"
              className="lp-dismiss"
              aria-label="Dismiss floating pill"
              title="Dismiss"
              onClick={handleDismiss}
            >
              <X size={14} aria-hidden />
            </button>
          </>
        ) : null}

        {effectiveMode === "voice" ? (
          <>
            <button
              type="button"
              className="lp-drag-handle"
              aria-label="Move floating pill"
              title="Drag to move"
              onMouseDown={handleDragMouseDown}
            >
              <GripVertical size={14} aria-hidden />
            </button>
            <span
              className="lp-orb"
              data-testid="live-pill-orb"
              data-active={isVoiceRunning ? "true" : "false"}
              data-muted={state.voiceMuted ? "true" : "false"}
              aria-hidden="true"
            />
            <div className="lp-voice-meta">
              <div className="lp-voice-top">
                <span className="lp-voice-title">Orbyn Live</span>
                <span className="lp-timer" data-testid="live-pill-timer">
                  {formatElapsedTimer(state.voiceElapsedSec)}
                </span>
              </div>
              <p className="lp-caption" role="status" aria-live="polite">
                {state.voiceMuted
                  ? "Microphone muted"
                  : state.voiceCaption.trim() || "Listening. Ask anything."}
              </p>
            </div>
            <div className="lp-voice-controls">
              <button
                type="button"
                className="lp-icon-btn"
                aria-label={state.voiceMuted ? "Unmute microphone" : "Mute microphone"}
                aria-pressed={state.voiceMuted}
                title={state.voiceMuted ? "Unmute microphone" : "Mute microphone"}
                onClick={handleToggleMute}
              >
                {state.voiceMuted ? <MicOff size={15} aria-hidden /> : <Mic size={15} aria-hidden />}
              </button>
              <button
                type="button"
                className="lp-icon-btn"
                aria-label={state.speakerMuted ? "Unmute speaker" : "Mute speaker"}
                aria-pressed={state.speakerMuted}
                title={state.speakerMuted ? "Unmute speaker" : "Mute speaker"}
                onClick={handleToggleSpeaker}
              >
                {state.speakerMuted ? (
                  <VolumeX size={15} aria-hidden />
                ) : (
                  <Volume2 size={15} aria-hidden />
                )}
              </button>
              <button
                type="button"
                className="lp-end-btn"
                aria-label="End live voice"
                onClick={handleEndVoice}
              >
                <X size={13} aria-hidden />
                <span>End</span>
              </button>
            </div>
          </>
        ) : null}

        {effectiveMode === "approval" ? (
          <>
            <div className="lp-approval-head">
              <div className="lp-approval-identity">
                <button
                  type="button"
                  className="lp-drag-handle"
                  aria-label="Move floating pill"
                  title="Drag to move"
                  onMouseDown={handleDragMouseDown}
                >
                  <GripVertical size={14} aria-hidden />
                </button>
                <span
                  className="lp-status-dot"
                  data-paused={state.computerPaused ? "true" : "false"}
                  aria-hidden="true"
                />
                <span className="lp-approval-title">
                  {state.computerPaused
                    ? "Paused"
                    : state.pendingApproval
                      ? "Approve computer action"
                      : "Controlling computer"}
                </span>
                {state.pendingApproval?.appName || state.computerAppName ? (
                  <span className="lp-app-badge">
                    {state.pendingApproval?.appName ?? state.computerAppName}
                  </span>
                ) : null}
              </div>
              <div className="lp-approval-group">
                <button
                  type="button"
                  className="lp-action-btn"
                  aria-label={state.computerPaused ? "Resume computer control" : "Pause computer control"}
                  onClick={handlePauseToggle}
                >
                  {state.computerPaused ? (
                    <>
                      <Play size={12} aria-hidden />
                      <span>Resume</span>
                    </>
                  ) : (
                    <>
                      <Pause size={12} aria-hidden />
                      <span>Pause</span>
                    </>
                  )}
                </button>
                <button
                  type="button"
                  className="lp-action-btn lp-action-btn-danger"
                  aria-label="Esc×2 Stop — stop computer use"
                  onClick={handlePanicStop}
                >
                  <ShieldAlert size={12} aria-hidden />
                  <span>Esc×2 Stop</span>
                </button>
              </div>
            </div>

            {state.pendingApproval ? (
              <p className="lp-approval-summary" title={state.pendingApproval.actionSummary}>
                {state.pendingApproval.actionSummary}
              </p>
            ) : (
              <p className="lp-approval-summary">
                {state.pauseReason ?? "Human takeover active — move or press Esc×2 to stop"}
              </p>
            )}

            {state.decisionError ? (
              <p className="lp-approval-error" role="alert">
                {state.decisionError}
              </p>
            ) : null}

            {state.pendingApproval ? (
              <div className="lp-approval-actions">
                <div className="lp-approval-group">
                  <button
                    type="button"
                    className="lp-action-btn"
                    disabled={decisionBusy}
                    onClick={() => handleApproval("reject")}
                  >
                    Reject
                  </button>
                  <button
                    type="button"
                    className="lp-action-btn lp-action-btn-primary"
                    disabled={decisionBusy}
                    onClick={() => handleApproval("allow_once")}
                  >
                    Allow once
                  </button>
                  <button
                    type="button"
                    className="lp-action-btn"
                    disabled={decisionBusy}
                    onClick={() => handleApproval("always_allow")}
                  >
                    Always allow
                  </button>
                </div>
              </div>
            ) : null}
          </>
        ) : state.decisionError ? (
          <p className="lp-approval-error" role="alert">
            {state.decisionError}
          </p>
        ) : null}
      </section>
    </div>
  );
}
