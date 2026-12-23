import { EyeOff } from "lucide-react";
import { useMemo, type JSX } from "react";
import type { Approval, ComputerMode } from "../../../api/types";
import { useWorkspace } from "../../../product/state/workspace";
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

function readPendingApprovalApp(approval: Approval | null): string | null {
  if (!approval) return null;
  const detail = approval.detail;
  if (typeof detail === "object" && detail !== null && !Array.isArray(detail)) {
    const rec = detail as Record<string, unknown>;
    for (const key of ["display_name", "app_name", "app_id"] as const) {
      const val = rec[key];
      if (typeof val === "string" && val.trim()) return val.trim();
    }
  }
  return approval.summary.trim() || null;
}

/**
 * Floating live Computer Use control bar rendered ONLY when Computer Use is
 * actively operating, paused by human input, or awaiting a computer approval.
 */
export function ComputerControlBar({
  disableTauriBridge = false,
  disableConfigSync = false,
}: ComputerControlBarProps = {}): JSX.Element | null {
  const {
    visible,
    operating,
    activeAppName,
    activeAppId,
    mode,
    config,
    pausedByHuman,
    resumeMode,
    pauseReason,
    previewThumbnailUrl,
    previewMasked,
    previewMaskedReason,
    busy,
    error,
    pause,
    resume,
    stopPanic,
  } = useComputerControl({ disableTauriBridge, disableConfigSync });

  const approvals = useWorkspace((state) => state.approvals.data);
  const pendingApproval = useMemo(
    () => approvals?.find((item) => item.kind === "computer" && item.state === "pending") ?? null,
    [approvals],
  );

  const isVisible =
    visible ||
    operating ||
    pausedByHuman ||
    activeAppName !== null ||
    pendingApproval !== null ||
    error !== null;
  if (!isVisible) return null;

  const effectiveMode: Exclude<ComputerMode, "off"> =
    mode !== "off" ? mode : config.mode !== "off" ? config.mode : "guide_only";
  const safeThumb =
    previewThumbnailUrl && previewThumbnailUrl.startsWith("data:image/")
      ? previewThumbnailUrl
      : null;
  const pendingAppLabel = readPendingApprovalApp(pendingApproval);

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

      {safeThumb && !previewMasked ? (
        <img className="cc-control-thumb" src={safeThumb} alt="" width={36} height={24} />
      ) : previewMasked ? (
        <span
          className="cc-control-thumb cc-control-thumb-masked"
          role="img"
          aria-label={previewMaskedReason ?? "Protected app active — preview masked"}
          data-testid="computer-control-thumb-masked"
        >
          <EyeOff size={13} aria-hidden />
        </span>
      ) : null}

      {pausedByHuman ? (
        <div className="cc-control-status" role="status">
          <strong>Paused — you took control</strong>
          <span>{pauseReason ?? DEFAULT_PAUSE_DETAIL}</span>
        </div>
      ) : pendingApproval && !activeAppName ? (
        <div className="cc-control-status" role="status">
          <strong>Approval needed{pendingAppLabel ? `: ${pendingAppLabel}` : ""}</strong>
          <span>{pendingApproval.summary}</span>
        </div>
      ) : (
        <div className="cc-control-status">
          <strong>{activeAppName ? `Operating: ${activeAppName}` : "Operating on desktop"}</strong>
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
