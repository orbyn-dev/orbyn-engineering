import { lazy } from "react";
import { CONNECTION_PREVIEW_FRAMES, type ConnectionPreviewFrame } from "./previewNames";

export type { ConnectionPreviewFrame };

/**
 * Dev-only preview frames for Pass 508 connection definitions (`#/preview/connections/conn-defs`,
 * `#/preview/connections/conn-compare`, and `#/preview/settings/<frame>`).
 * In production builds `__ORBYN_PREVIEWS__` is false, so this lazy chunk is never emitted.
 */
export function connectionsPreviewRoute(hash: string): ConnectionPreviewFrame | null {
  if (!__ORBYN_PREVIEWS__) return null;
  const match = /^#\/preview\/(?:connections|settings)\/([a-z-]+)$/.exec(hash);
  return CONNECTION_PREVIEW_FRAMES.find((name) => name === match?.[1]) ?? null;
}

export const ConnectionsPreview = __ORBYN_PREVIEWS__ ? lazy(() => import("./ConnectionsPreview")) : null;
