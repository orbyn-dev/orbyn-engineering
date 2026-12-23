import { EyeOff, MousePointer2, ShieldAlert } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { useScreenSharePrivacy } from "../../lib/privacy/screenSharePrivacy";
import {
  matchesActiveLease,
  transformWorkerPointer,
  type SessionWorkspaceMode,
  type WorkerPointerEvent,
  type WorkerPreviewFrame,
} from "./coordinateTransform";
import "./workerPreview.css";

export type WorkerPreviewMode = "thumbnail" | "focused";
export type WorkerPreviewCadence = "hidden" | WorkerPreviewMode;

export type WorkerPreviewSubscribeParams = {
  workspaceId: string;
  generation: number;
  surfaceId: string;
  mode: WorkerPreviewMode;
};

export type WorkerPreviewTileProps = {
  workspaceId: string;
  generation: number;
  surfaceId: string;
  workerName: string;
  mode: WorkerPreviewMode;
  workspaceMode?: SessionWorkspaceMode;
  visible?: boolean;
  pausedReason?: string;
  frame: WorkerPreviewFrame | null;
  pointer?: WorkerPointerEvent | null;
  actionLabel?: string;
  nowMs?: number;
  dpr?: number;
  viewerZoom?: number;
  containerSize?: { width: number; height: number };
  subscribe?: (params: WorkerPreviewSubscribeParams) => (() => void) | void;
  onVisibilityChange?: (active: boolean, cadence: WorkerPreviewCadence) => void;
};

export const STALE_THRESHOLD_MS: Record<WorkerPreviewMode, number> = {
  focused: 500,
  thumbnail: 2000,
};

function formatFrameAge(ageMs: number): string {
  if (ageMs < 1000) return `${Math.round(ageMs)}ms ago`;
  return `${(ageMs / 1000).toFixed(1)}s ago`;
}

/**
 * Live worker preview surface for isolated browser or guest-desktop workers.
 *
 * Enforces workspace lease/generation isolation, pre-rendered privacy redaction,
 * verified coordinate transforms, stale frame indication, and hidden-view pausing.
 */
export function WorkerPreviewTile({
  workspaceId,
  generation,
  surfaceId,
  workerName,
  mode,
  workspaceMode = "browser",
  visible = true,
  pausedReason = "Hidden view",
  frame,
  pointer = null,
  actionLabel,
  nowMs,
  dpr,
  viewerZoom,
  containerSize,
  subscribe,
  onVisibilityChange,
}: WorkerPreviewTileProps) {
  const stageRef = useRef<HTMLDivElement | null>(null);
  const [measured, setMeasured] = useState({ width: 0, height: 0 });
  const [liveClockMs, setLiveClockMs] = useState(() => Date.now());
  const [docHidden, setDocHidden] = useState(() =>
    typeof document !== "undefined" ? document.hidden : false,
  );

  const onVisibilityChangeRef = useRef(onVisibilityChange);
  useEffect(() => {
    onVisibilityChangeRef.current = onVisibilityChange;
  }, [onVisibilityChange]);

  useEffect(() => {
    if (typeof document === "undefined") return;
    const onChange = () => setDocHidden(document.hidden);
    document.addEventListener("visibilitychange", onChange);
    return () => document.removeEventListener("visibilitychange", onChange);
  }, []);

  const isActive = visible && !docHidden;
  const activeCadence: WorkerPreviewCadence = isActive ? mode : "hidden";

  useEffect(() => {
    onVisibilityChangeRef.current?.(isActive, activeCadence);
    if (!isActive || !subscribe) return;
    const cleanup = subscribe({ workspaceId, generation, surfaceId, mode });
    return () => {
      if (typeof cleanup === "function") cleanup();
    };
  }, [isActive, activeCadence, subscribe, workspaceId, generation, surfaceId, mode]);

  useEffect(() => {
    if (containerSize) return;
    const el = stageRef.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const measure = () => {
      const nextWidth = el.clientWidth;
      const nextHeight = el.clientHeight;
      setMeasured((prev) =>
        prev.width === nextWidth && prev.height === nextHeight
          ? prev
          : { width: nextWidth, height: nextHeight },
      );
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, [containerSize]);

  const activeFrame =
    frame &&
    matchesActiveLease(
      { workspace_id: workspaceId, generation, surface_id: surfaceId },
      frame.meta,
    )
      ? frame
      : null;

  const { enabled: screenSharePrivacy } = useScreenSharePrivacy();
  const isRedacted = screenSharePrivacy || Boolean(activeFrame?.meta.redacted);
  const redactReason = screenSharePrivacy
    ? "Screen-sharing privacy mode is active"
    : activeFrame?.meta.redact_reason || "Private origin hidden";

  const clockNow = nowMs ?? liveClockMs;
  const thresholdMs = STALE_THRESHOLD_MS[mode];
  const frameAgeMs = activeFrame ? Math.max(0, clockNow - activeFrame.meta.captured_at_ms) : 0;
  const isStale = Boolean(activeFrame && frameAgeMs > thresholdMs);

  // Schedule a one-shot stale transition timer when running on the real clock.
  const activeCapturedAtMs = activeFrame?.meta.captured_at_ms ?? null;
  useEffect(() => {
    if (nowMs !== undefined || !isActive || activeCapturedAtMs === null || isStale) {
      return;
    }
    const elapsed = Math.max(0, Date.now() - activeCapturedAtMs);
    const delayMs = Math.max(1, thresholdMs - elapsed + 1);
    const timer = setTimeout(() => {
      setLiveClockMs(Date.now());
    }, delayMs);
    return () => clearTimeout(timer);
  }, [nowMs, isActive, activeCapturedAtMs, isStale, thresholdMs]);

  const stageWidth = containerSize?.width ?? measured.width;
  const stageHeight = containerSize?.height ?? measured.height;
  const effectiveDpr =
    dpr ??
    (typeof window !== "undefined" && window.devicePixelRatio > 0 ? window.devicePixelRatio : 1);

  const pointerAllowedForWorkspace =
    workspaceMode === "browser" || workspaceMode === "guest_desktop";

  const activePointer =
    pointerAllowedForWorkspace &&
    pointer &&
    matchesActiveLease(
      { workspace_id: workspaceId, generation, surface_id: surfaceId },
      pointer,
    )
      ? pointer
      : null;

  const transformedPointer =
    pointerAllowedForWorkspace && !isRedacted && !isStale && activeFrame && activePointer
      ? transformWorkerPointer(activeFrame.meta, activePointer, {
          containerWidth: stageWidth,
          containerHeight: stageHeight,
          dpr: effectiveDpr,
          viewerZoom,
        })
      : null;

  const pointerActionLabel =
    activePointer && activePointer.phase !== "clear" ? activePointer.action_label : undefined;
  const fallbackLabel = actionLabel || pointerActionLabel || null;
  const showFallbackLabel = Boolean(!isRedacted && fallbackLabel && !transformedPointer);

  return (
    <section
      className={`worker-preview-tile worker-preview-tile--${mode}`}
      data-worker-preview-tile
      data-workspace-id={workspaceId}
      data-generation={String(generation)}
      data-surface-id={surfaceId}
      data-workspace-mode={workspaceMode}
      data-preview-mode={mode}
      data-preview-paused={isActive ? "false" : "true"}
      aria-label={`${workerName} live preview`}
    >
      <div className="worker-preview-stage" ref={stageRef}>
        {!isActive ? (
          <div className="worker-preview-shield" data-worker-preview-paused-view>
            <EyeOff size={18} aria-hidden />
            <span className="worker-preview-shield-title">Preview paused</span>
            <span className="worker-preview-shield-reason">{pausedReason}</span>
          </div>
        ) : isRedacted ? (
          <div className="worker-preview-shield" data-worker-preview-redacted role="status">
            <ShieldAlert size={18} aria-hidden />
            <span className="worker-preview-shield-title">Private surface protected</span>
            <span className="worker-preview-shield-reason">{redactReason}</span>
          </div>
        ) : activeFrame?.jpeg_base64 ? (
          <img
            className="worker-preview-image"
            data-worker-preview-image
            src={`data:image/jpeg;base64,${activeFrame.jpeg_base64}`}
            alt={`${workerName} viewport`}
            draggable={false}
          />
        ) : (
          <div className="worker-preview-empty" data-worker-preview-empty>
            <span>Waiting for frame</span>
          </div>
        )}

        {isActive && transformedPointer && activePointer ? (
          <span
            className="worker-preview-cursor"
            data-worker-preview-cursor
            data-pointer-kind={activePointer.kind}
            style={{
              transform: `translate3d(${transformedPointer.left}px, ${transformedPointer.top}px, 0)`,
            }}
          >
            {activePointer.phase === "click" ? (
              <span key={activePointer.sequence} className="worker-preview-cursor-ring" />
            ) : null}
            <MousePointer2 size={18} aria-hidden />
            <span className="worker-preview-cursor-tag">
              <span className="worker-preview-cursor-name">
                {activePointer.worker_name || workerName}
              </span>
              <span className="worker-preview-cursor-badge">
                {activePointer.kind === "action_marker" ? "Action marker" : "Guest pointer"}
              </span>
            </span>
          </span>
        ) : null}

        {isActive && isStale && activeFrame ? (
          <span className="worker-preview-stale" data-worker-preview-stale role="status">
            Stale frame ({formatFrameAge(frameAgeMs)})
          </span>
        ) : null}

        {isActive && showFallbackLabel ? (
          <span className="worker-preview-action-label" data-worker-action-fallback>
            {workerName}: {fallbackLabel}
          </span>
        ) : null}
      </div>
    </section>
  );
}
