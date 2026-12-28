import { CloudOff, EyeOff, MonitorOff, Pause, Play, ShieldCheck, Square } from "lucide-react";
import { useEffect, useRef, useState, type JSX } from "react";
import { Button } from "../../../ui/controls";
import { closeComputerUseGrantCompanion, openComputerUseGrantCompanion, tccStatusError, type TccCompanionStatus } from "./computerTccBridge";
import { useComputerControlStore } from "./useComputerControl";
import { useComputerPreview } from "./useComputerPreview";
import "./botsComputerCard.css";

export interface BotsComputerCardProps {
  desktopSupported?: boolean; backendDisconnected?: boolean; enabled?: boolean; accessibilityGranted?: boolean; screenRecordingGranted?: boolean;
  helperBundlePath?: string; onWake?: () => void; onTccUpdated?: (status: TccCompanionStatus) => void; onControlChange?: () => void;
  onOpenManualSettings?: (pane: "accessibility" | "screen_recording") => void;
}

const BLOCK_PATH = "M20 11H28L30 14H34L36 11H44L53 20V44L44 53H20L11 44V20Z";
const GRANT_OPEN_ERROR = "Couldn’t open the Computer Access guide. Try again or grant Accessibility and Screen Recording in System Settings.";
const GRANT_UNSUPPORTED_ERROR = "The Computer Access guide isn’t supported on this device. Grant permissions in System Settings if needed.";

function previewUnavailableDetail(reason: string): string {
  const trimmed = reason.trim();
  if (!trimmed || /^preview unavailable\.?$/i.test(trimmed)) {
    return "Live screen capture is temporarily unavailable. Preview resumes automatically when capture returns.";
  }
  return trimmed;
}

/** Calm `Bot's computer` Awake/Asleep mini-preview card with 1-click macOS Drag-to-Grant TCC Companion. */
export function BotsComputerCard({ desktopSupported = false, backendDisconnected = false, enabled, accessibilityGranted, screenRecordingGranted, helperBundlePath, onWake, onTccUpdated, onControlChange, onOpenManualSettings }: BotsComputerCardProps): JSX.Element {
  const { operating, pausedByHuman, config, activeAppName, previewThumbnailUrl, previewWidth, previewHeight, previewMasked, previewMaskedReason, previewUnavailableReason, tccStatus, busy, stopping, resumeMode, pause, resume, stopPanic, applyTccStatus, clearTccError } = useComputerControlStore();
  const [opening, setOpening] = useState(false);
  const [grantError, setGrantError] = useState<string | null>(null);
  const grantButtonRef = useRef<HTMLButtonElement>(null);
  const dismissButtonRef = useRef<HTMLButtonElement>(null);
  const pendingGuideActionRef = useRef<"open" | "dismiss" | null>(null);
  const accessibility = tccStatus?.accessibility ?? accessibilityGranted ?? false;
  const screenRecording = tccStatus?.screen_recording ?? screenRecordingGranted ?? false;
  const allGranted = accessibility && screenRecording;
  const tccUnsupported = tccStatus?.supported === false;
  const canLaunch = !tccUnsupported && (desktopSupported || tccStatus?.supported === true);
  const canOpenCompanion = canLaunch && !backendDisconnected;
  const companionOpen = canOpenCompanion && tccStatus?.open === true && !allGranted;
  const statusError = tccStatusError(tccStatus);
  const displayedGrantError = statusError ?? grantError;
  const canRetryPane = canOpenCompanion && !allGranted && Boolean(tccStatus?.pane_open_error);
  const computerEnabled = enabled ?? (config.enabled && config.mode !== "off");
  const isAwake = canLaunch && !backendDisconnected && !stopping && !pausedByHuman && (operating || (computerEnabled && allGranted));
  const computerState: "unavailable" | "disconnected" | "asleep" | "awake" = !canLaunch ? "unavailable" : backendDisconnected ? "disconnected" : isAwake ? "awake" : "asleep";
  useComputerPreview({ awake: isAwake, canCapture: canLaunch && !backendDisconnected && screenRecording });
  const safeThumb = isAwake && !previewMasked && previewThumbnailUrl?.startsWith("data:image/") ? previewThumbnailUrl : null;
  const updateTcc = (next: TccCompanionStatus | null) => { if (!next) return; applyTccStatus(next); onTccUpdated?.(next); };
  useEffect(() => { if (allGranted || companionOpen || statusError) setGrantError(null); }, [allGranted, companionOpen, statusError]);
  const handleGrantAccess = async () => {
    pendingGuideActionRef.current = "open";
    clearTccError();
    setOpening(true);
    setGrantError(null);
    try {
      const next = await openComputerUseGrantCompanion(helperBundlePath ?? tccStatus?.helper_bundle_path);
      if (!next) {
        if (!tccStatusError(useComputerControlStore.getState().tccStatus)) setGrantError(GRANT_OPEN_ERROR);
        return;
      }
      updateTcc(next);
      if (!next.supported) setGrantError(GRANT_UNSUPPORTED_ERROR);
      else if (!tccStatusError(next) && !next.all_granted && !next.open) setGrantError(GRANT_OPEN_ERROR);
    } catch {
      if (!tccStatusError(useComputerControlStore.getState().tccStatus)) setGrantError(GRANT_OPEN_ERROR);
    } finally { setOpening(false); }
  };
  const handleDismissGuide = async () => {
    pendingGuideActionRef.current = "dismiss";
    try {
      const next = await closeComputerUseGrantCompanion();
      if (!next || next.open) pendingGuideActionRef.current = null;
      updateTcc(next);
    } catch {
      pendingGuideActionRef.current = null;
    }
  };
  useEffect(() => {
    const action = pendingGuideActionRef.current;
    if (!action || opening) return;
    const active = document.activeElement;
    const focusDropped =
      !active ||
      active === document.body ||
      active === document.documentElement ||
      active === grantButtonRef.current ||
      active === dismissButtonRef.current;
    if (action === "open") {
      pendingGuideActionRef.current = null;
      if (!focusDropped) return;
      if (companionOpen && dismissButtonRef.current && !dismissButtonRef.current.disabled) {
        dismissButtonRef.current.focus({ preventScroll: true });
      } else if (!companionOpen && grantButtonRef.current && !grantButtonRef.current.disabled) {
        grantButtonRef.current.focus({ preventScroll: true });
      }
      return;
    }
    if (action === "dismiss" && !companionOpen) {
      pendingGuideActionRef.current = null;
      if (!focusDropped) return;
      if (grantButtonRef.current && !grantButtonRef.current.disabled) {
        grantButtonRef.current.focus({ preventScroll: true });
      }
    }
  }, [opening, companionOpen, allGranted, canLaunch]);
  const runControl = (fn: () => Promise<void>) => { void fn().then(() => onControlChange?.()); };

  const stateLabel = computerState === "awake" ? "Awake" : computerState === "asleep" ? "Asleep" : computerState === "disconnected" ? "Disconnected" : "Unavailable";
  const detailText = computerState === "unavailable"
    ? (tccUnsupported ? "The Computer Access guide isn’t supported on this device." : "Desktop preview and controls require the Orbyn desktop app.")
    : computerState === "disconnected"
      ? "Backend disconnected. Reconnect to check desktop control status."
    : computerState === "asleep"
      ? "Desktop control is asleep. Screen capture is off."
      : previewMasked
        ? "Screen preview paused while a protected app is frontmost."
        : previewUnavailableReason
          ? previewUnavailableDetail(previewUnavailableReason)
          : activeAppName ? `Active in ${activeAppName} · Privacy-safe preview.` : "Computer Use is awake · Privacy-safe preview.";
  const manualPane: "accessibility" | "screen_recording" = !accessibility ? "accessibility" : "screen_recording";
  const manualPath = !accessibility ? "System Settings → Privacy & Security → Accessibility" : "System Settings → Privacy & Security → Screen & System Audio Recording";

  return (
    <section className="bots-computer-card" data-testid="bots-computer-card" data-computer-state={computerState} aria-label="Bot's computer">
      <div className="bots-computer-head">
        <div className="bots-computer-title-row">
          {isAwake ? <svg width="22" height="22" viewBox="4 4 56 56" role="img" aria-label="Awake bot"><path d={BLOCK_PATH} fill="#2563EB" /><rect x="22" y="26" width="5.5" height="10.5" rx="2.75" fill="#FFFFFF" /><rect x="36.5" y="26" width="5.5" height="10.5" rx="2.75" fill="#FFFFFF" /></svg> : null}
          <h2>Bot&apos;s computer</h2>
        </div>
        <span className="bots-computer-status-pill" role="status" aria-live="polite" data-state={computerState} data-testid="bots-computer-state-pill">
          <span className="bots-computer-dot" aria-hidden="true" /><span>{stateLabel}</span>
        </span>
      </div>

      <div className="bots-computer-body">
        <div className={`bots-computer-stage${isAwake && previewMasked ? " bots-computer-stage-masked" : ""}`} data-testid="bots-computer-preview-stage">
          {computerState === "awake" ? (
            previewMasked ? (
              <><EyeOff size={18} aria-hidden /><span className="bots-computer-stage-caption" data-testid="bots-computer-masked">{previewMaskedReason ?? "Protected app active — preview masked"}</span></>
            ) : safeThumb ? (
              <img src={safeThumb} alt="Bot's computer live preview" width={previewWidth} height={previewHeight} data-testid="bots-computer-live-img" />
            ) : previewUnavailableReason ? (
              <span className="bots-computer-stage-caption" data-testid="bots-computer-unavailable">Preview unavailable</span>
            ) : (
              <span className="bots-computer-stage-caption">{activeAppName ? `Operating in ${activeAppName}` : "Live preview ready"}</span>
            )
          ) : computerState === "asleep" ? (
            <>
              <div className="bots-computer-sleep-face" data-testid="bots-computer-asleep-thumb">
                <svg width="38" height="38" viewBox="4 4 56 56" role="img" aria-label="Sleeping bot"><path d={BLOCK_PATH} fill="#334155" /><line x1="21" y1="32" x2="28" y2="32" stroke="#FFFFFF" strokeWidth="3" strokeLinecap="round" /><line x1="36" y1="32" x2="43" y2="32" stroke="#FFFFFF" strokeWidth="3" strokeLinecap="round" /></svg>
                <span className="bots-computer-zzz" aria-hidden="true">- - zZz</span>
              </div>
              <span className="bots-computer-stage-caption">Capture off</span>
            </>
          ) : computerState === "disconnected" ? (
            <div className="bots-computer-unavailable-stage" data-testid="bots-computer-disconnected-state">
              <CloudOff size={20} aria-hidden />
              <span className="bots-computer-stage-caption">Backend disconnected</span>
            </div>
          ) : (
            <div className="bots-computer-unavailable-stage" data-testid="bots-computer-unavailable-state">
              <MonitorOff size={20} aria-hidden />
              <span className="bots-computer-stage-caption">{tccUnsupported ? "Not supported on this platform" : "Desktop app required"}</span>
            </div>
          )}
        </div>

        <div className="bots-computer-info">
          <p className="bots-computer-detail" data-testid={tccUnsupported ? "bots-computer-unsupported" : undefined}>{detailText}</p>
          {!allGranted && canOpenCompanion ? (
            <div className="bots-computer-tcc-steps" data-testid="bots-computer-tcc-steps">
              <span className="bots-computer-step-dot" data-done={String(accessibility)} data-active={String(!accessibility)} aria-hidden="true" />
              <span className="bots-computer-step-dot" data-done={String(screenRecording)} data-active={String(accessibility && !screenRecording)} aria-hidden="true" />
              <span>{!accessibility ? "1/2 Accessibility → 2/2 Screen Recording" : "✓ Accessibility → 2/2 Screen Recording"}</span>
            </div>
          ) : null}
          <div className="bots-computer-actions">
            {canOpenCompanion && isAwake ? (
              <><Button small disabled={busy} icon={<Pause size={13} aria-hidden />} onClick={() => runControl(() => pause())}>Pause</Button><Button small tone="quiet" icon={<Square size={12} aria-hidden />} onClick={() => runControl(() => stopPanic())}>Stop</Button></>
            ) : canOpenCompanion && pausedByHuman && resumeMode !== "off" ? (
              <><Button small tone="primary" disabled={busy} icon={<Play size={13} aria-hidden />} onClick={() => runControl(() => resume())}>Resume</Button><Button small tone="quiet" icon={<Square size={12} aria-hidden />} onClick={() => runControl(() => stopPanic())}>Stop</Button></>
            ) : null}
            {!allGranted && canOpenCompanion ? <Button ref={grantButtonRef} small tone="primary" busy={opening} disabled={opening || (companionOpen && !canRetryPane)} icon={<ShieldCheck size={13} aria-hidden />} onClick={() => void handleGrantAccess()}>{canRetryPane ? "Retry System Settings" : companionOpen ? "Companion open" : "Grant Computer Access"}</Button> : null}
            {companionOpen ? <Button ref={dismissButtonRef} small tone="quiet" disabled={opening} onClick={() => void handleDismissGuide()}>Dismiss guide</Button> : null}
            {canOpenCompanion && !isAwake && !stopping && !pausedByHuman && allGranted && onWake ? <Button small disabled={busy} onClick={onWake}>Wake computer</Button> : null}
          </div>
          {displayedGrantError ? (
            <div className="bots-computer-error-row">
              <p className="bots-computer-error" role="alert" data-testid="bots-computer-grant-error">
                {displayedGrantError}
              </p>
              {onOpenManualSettings && canOpenCompanion ? (
                <Button small tone="quiet" onClick={() => onOpenManualSettings(manualPane)}>
                  Open System Settings
                </Button>
              ) : null}
              {!tccUnsupported && !backendDisconnected ? (
                <span className="bots-computer-manual-path" data-testid="bots-computer-manual-path">
                  {manualPath}
                </span>
              ) : null}
            </div>
          ) : null}
        </div>
      </div>
    </section>
  );
}
