import type { PointerKind } from "../../generated/PointerKind";
import type { PointerPhase } from "../../generated/PointerPhase";
import type { SessionWorkspaceMode } from "../../generated/SessionWorkspaceMode";
import type { WorkerPointerEvent } from "../../generated/WorkerPointerEvent";
import type { WorkerPreviewFrame } from "../../generated/WorkerPreviewFrame";
import type { WorkerPreviewFrameMeta } from "../../generated/WorkerPreviewFrameMeta";

export type {
  PointerKind,
  PointerPhase,
  SessionWorkspaceMode,
  WorkerPointerEvent,
  WorkerPreviewFrame,
  WorkerPreviewFrameMeta,
};

export type ContainerMetrics = {
  containerWidth: number;
  containerHeight: number;
  dpr?: number;
  /** Optional host viewer zoom (`0.25..=3.0`), kept separate from worker page `scale`. */
  viewerZoom?: number;
  /** Coordinate space of `pointer.x`/`pointer.y`: `"viewport"` (default) or `"document"`. */
  coordinateSpace?: "viewport" | "document";
};

export type ContentRect = {
  offsetX: number;
  offsetY: number;
  renderedWidth: number;
  renderedHeight: number;
  fitScale: number;
};

export type TransformedPointer = {
  left: number;
  top: number;
  physicalX: number;
  physicalY: number;
  contentRect: ContentRect;
};

export const MIN_PREVIEW_SCALE = 0.25;
export const MAX_PREVIEW_SCALE = 3.0;

/** Computes the letterboxed content rectangle for `object-fit: contain`. */
export function computeContentRect(
  sourceWidth: number,
  sourceHeight: number,
  containerWidth: number,
  containerHeight: number,
): ContentRect | null {
  if (
    !Number.isFinite(sourceWidth) ||
    !Number.isFinite(sourceHeight) ||
    !Number.isFinite(containerWidth) ||
    !Number.isFinite(containerHeight) ||
    sourceWidth <= 0 ||
    sourceHeight <= 0 ||
    containerWidth <= 0 ||
    containerHeight <= 0
  ) {
    return null;
  }

  const fitScale = Math.min(containerWidth / sourceWidth, containerHeight / sourceHeight);
  const renderedWidth = sourceWidth * fitScale;
  const renderedHeight = sourceHeight * fitScale;
  const offsetX = (containerWidth - renderedWidth) / 2;
  const offsetY = (containerHeight - renderedHeight) / 2;

  return { offsetX, offsetY, renderedWidth, renderedHeight, fitScale };
}

/** Checks that a frame or pointer belongs to the active worker lease and viewport epoch. */
export function matchesActiveLease(
  expected: {
    workspace_id: string;
    generation: number;
    surface_id: string;
    viewport_epoch?: number;
  },
  candidate: {
    workspace_id: string;
    generation: number;
    surface_id: string;
    viewport_epoch: number;
  },
): boolean {
  if (
    candidate.workspace_id !== expected.workspace_id ||
    candidate.generation !== expected.generation ||
    candidate.surface_id !== expected.surface_id
  ) {
    return false;
  }
  if (
    expected.viewport_epoch !== undefined &&
    candidate.viewport_epoch !== expected.viewport_epoch
  ) {
    return false;
  }
  return true;
}

/**
 * Pure coordinate transform from verified CSS viewport coordinates (`pointer.width x pointer.height`)
 * into displayed content-rectangle CSS pixels (and aligned physical pixels).
 *
 * Scales once by `contentRect.renderedWidth / pointer.width` (and height ratio) without
 * double-applying page zoom. Returns `null` on unacknowledged, non-finite, out-of-bounds,
 * redacted, or mismatched lease/epoch events.
 */
export function transformWorkerPointer(
  frame: WorkerPreviewFrameMeta | null,
  pointer: WorkerPointerEvent | null,
  container: ContainerMetrics,
): TransformedPointer | null {
  if (!frame || !pointer) return null;
  if (frame.redacted || !pointer.acknowledged || pointer.phase === "clear") return null;

  if (
    !matchesActiveLease(
      {
        workspace_id: frame.workspace_id,
        generation: frame.generation,
        surface_id: frame.surface_id,
        viewport_epoch: frame.viewport_epoch,
      },
      pointer,
    )
  ) {
    return null;
  }

  const dpr = container.dpr ?? 1;
  const viewerZoom = container.viewerZoom ?? 1;

  if (
    !Number.isFinite(dpr) ||
    dpr <= 0 ||
    !Number.isFinite(viewerZoom) ||
    viewerZoom < MIN_PREVIEW_SCALE ||
    viewerZoom > MAX_PREVIEW_SCALE ||
    !Number.isFinite(frame.scale) ||
    frame.scale < MIN_PREVIEW_SCALE ||
    frame.scale > MAX_PREVIEW_SCALE ||
    !Number.isFinite(pointer.scale) ||
    pointer.scale < MIN_PREVIEW_SCALE ||
    pointer.scale > MAX_PREVIEW_SCALE ||
    !Number.isFinite(frame.scroll_x) ||
    !Number.isFinite(frame.scroll_y) ||
    !Number.isFinite(pointer.x) ||
    !Number.isFinite(pointer.y) ||
    !Number.isFinite(pointer.width) ||
    !Number.isFinite(pointer.height) ||
    pointer.width <= 0 ||
    pointer.height <= 0
  ) {
    return null;
  }

  const contentRect = computeContentRect(
    frame.width,
    frame.height,
    container.containerWidth,
    container.containerHeight,
  );
  if (!contentRect) return null;

  const localX =
    container.coordinateSpace === "document" ? pointer.x - frame.scroll_x : pointer.x;
  const localY =
    container.coordinateSpace === "document" ? pointer.y - frame.scroll_y : pointer.y;

  if (
    !Number.isFinite(localX) ||
    !Number.isFinite(localY) ||
    localX < 0 ||
    localY < 0 ||
    localX > pointer.width ||
    localY > pointer.height
  ) {
    return null;
  }

  const scaleX = contentRect.renderedWidth / pointer.width;
  const scaleY = contentRect.renderedHeight / pointer.height;
  const rawCssX = contentRect.offsetX + localX * scaleX;
  const rawCssY = contentRect.offsetY + localY * scaleY;

  const effectivePixelRatio = dpr * viewerZoom;
  const physicalX = Math.round(rawCssX * effectivePixelRatio);
  const physicalY = Math.round(rawCssY * effectivePixelRatio);
  const left = physicalX / effectivePixelRatio;
  const top = physicalY / effectivePixelRatio;

  return {
    left,
    top,
    physicalX,
    physicalY,
    contentRect,
  };
}
