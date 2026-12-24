import { useEffect, useState } from "react";
import { acquireComputerPreview, parsePreviewThumbnail, releaseComputerPreview } from "./computerTccBridge";

export const DEFAULT_PREVIEW_WIDTH = 192;
export const DEFAULT_PREVIEW_HEIGHT = 120;

export interface PreviewStateSlice {
  previewThumbnailUrl: string | null; previewWidth: number; previewHeight: number;
  previewMasked: boolean; previewMaskedReason: string | null; previewUnavailableReason: string | null;
}

export const CLEARED_PREVIEW_STATE: PreviewStateSlice = {
  previewThumbnailUrl: null, previewWidth: DEFAULT_PREVIEW_WIDTH, previewHeight: DEFAULT_PREVIEW_HEIGHT,
  previewMasked: false, previewMaskedReason: null, previewUnavailableReason: null,
};

export function reducePreviewThumbnail<
  T extends PreviewStateSlice & { operating: boolean; activeAppName: string | null },
>(state: T, payload: unknown): Partial<T> | null {
  const p = parsePreviewThumbnail(payload);
  if (!p) return null;
  if (!p.awake) return { ...CLEARED_PREVIEW_STATE } as Partial<T>;
  const base = { previewWidth: p.width, previewHeight: p.height, previewMasked: false, previewMaskedReason: null, previewUnavailableReason: null };
  if (p.masked) return { ...base, previewThumbnailUrl: null, previewMasked: true, previewMaskedReason: p.masked_reason } as Partial<T>;
  if (p.unavailable_reason) return { ...base, previewThumbnailUrl: null, previewUnavailableReason: p.unavailable_reason } as Partial<T>;
  return { ...base, previewThumbnailUrl: p.data_url ?? state.previewThumbnailUrl, activeAppName: state.operating ? (p.app_name ?? state.activeAppName) : state.activeAppName } as Partial<T>;
}

/** Acquires the refcounted Rust `PreviewEmitter` while mounted, visible, awake, and permitted. */
export function useComputerPreview({ awake, canCapture }: { awake: boolean; canCapture: boolean }): void {
  const [visible, setVisible] = useState(() => typeof document === "undefined" || document.visibilityState !== "hidden");
  useEffect(() => {
    if (typeof document === "undefined") return;
    const sync = () => setVisible(document.visibilityState !== "hidden");
    sync();
    document.addEventListener("visibilitychange", sync);
    return () => document.removeEventListener("visibilitychange", sync);
  }, []);
  const active = awake && canCapture && visible;
  useEffect(() => {
    if (!active) return;
    void acquireComputerPreview();
    return () => { void releaseComputerPreview(); };
  }, [active]);
}
