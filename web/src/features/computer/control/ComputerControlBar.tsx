import type { JSX } from "react";
import type { ComputerMode } from "../../../api/types";
import { useComputerControl } from "./useComputerControl";
import "./control.css";

export interface ComputerControlBarProps {
  /** Disable runtime Tauri event subscription (intended for isolated previews/tests). */
  disableTauriBridge?: boolean;
  /** Disable initial `/api/computer/config` fetch on mount. */
  disableConfigSync?: boolean;
}

const MODE_LABELS: Record<Exclude<ComputerMode, "off">, string> = {
  guide_only: "Guide only",
  controlled: "Controlled",
};

const DEFAULT_PAUSE_DETAIL = "Pointer movement or key input paused agent control";

/**
 * Floating live Computer Use control bar rendered when Computer Use is active,
 * operating on an app, or paused by human input.
 */
export function ComputerControlBar({
  disableTauriBridge = false,
  disableConfigSync = false,
}: ComputerControlBarProps = {}): JSX.Element | null {
  const {
    visible,
    activeAppName,
    activeAppId,
    mode,
    config,
    pausedByHuman,
    resumeMode,
    pauseReason,
    previewThumbnailUrl,
    busy,
    error,
    pause,
    resume,
    stopPanic,
  } = useComputerControl({ disableTauriBridge, disableConfigSync });

  const isVisible =
    visible || (config.enabled && config.mode !== "off") || pausedByHuman || activeAppName !== null;
  if (!isVisible) return null;

  const effectiveMode: Exclude<ComputerMode, "off"> =
    mode !== "off" ? mode : config.mode !== "off" ? config.mode : "guide_only";
  const safeThumb =
    previewThumbnailUrl && previewThumbnailUrl.startsWith("data:image/")
      ? previewThumbnailUrl
      : null;

  return (
    <aside
      className="cc-control-bar"
      data-testid="computer-control-bar"
      data-mode={effectiveMode}
      data-paused={pausedByHuman ? "true" : "false"}
      aria-label="Computer Use controls"
    >
      <span className="cc-control-mode" data-mode={effectiveMode}>
        <span className="cc-control-dot" aria-hidden="true" />
        <span>{MODE_LABELS[effectiveMode]}</span>
      </span>

      {safeThumb ? (
        <img className="cc-control-thumb" src={safeThumb} alt="" width={36} height={24} />
      ) : null}

      {pausedByHuman ? (
        <div className="cc-control-status" role="status">
          <strong>Paused — you took control</strong>
          <span>{pauseReason ?? DEFAULT_PAUSE_DETAIL}</span>
        </div>
      ) : (
        <div className="cc-control-status">
          <strong>Operating: {activeAppName ?? "Desktop session"}</strong>
          {activeAppId ? <span className="cc-control-appid">{activeAppId}</span> : null}
        </div>
      )}

      <div className="cc-control-actions">
        {pausedByHuman ? (
          <button
            type="button"
            className="cc-control-btn cc-control-btn-primary"
            disabled={busy || resumeMode === "off"}
            onClick={() => void resume()}
          >
            Resume
          </button>
        ) : (
          <button
            type="button"
            className="cc-control-btn"
            disabled={busy}
            onClick={() => void pause()}
          >
            Pause
          </button>
        )}
        <button
          type="button"
          className="cc-control-btn cc-control-btn-stop"
          onClick={() => void stopPanic()}
        >
          Stop (Esc×2)
        </button>
      </div>

      {error ? (
        <p className="cc-control-error" role="alert">
          {error}
        </p>
      ) : null}
    </aside>
  );
}
