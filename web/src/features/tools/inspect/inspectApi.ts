import { bridge } from "../../../api/bridge";
import { request } from "../../../api/client";

/** Mirrors `ArtifactSigningStatus` in `crates/orbyn-contracts/src/inspect.rs`. */
export type ArtifactSigningStatus = "present_unverified" | "not_found" | "unknown";

/** Mirrors `ArtifactSigningInfo` in `crates/orbyn-contracts/src/inspect.rs`. */
export interface ArtifactSigningInfo {
  status: ArtifactSigningStatus;
  label: string;
  signer: string | null;
  source: string;
}

/** Mirrors `ArtifactInspectLimits` in `crates/orbyn-contracts/src/inspect.rs`. */
export interface ArtifactInspectLimits {
  max_bytes: number;
  read_cap_bytes: number;
}

/** Mirrors `ArtifactInspection` in `crates/orbyn-contracts/src/inspect.rs`. */
export interface ArtifactInspection {
  basename: string;
  size_bytes: number;
  format: string;
  format_source: string;
  architectures: string[];
  signing: ArtifactSigningInfo;
  limits: ArtifactInspectLimits;
  warnings: string[];
}

/** Mirrors `InspectArtifactRequest` in `crates/orbyn-contracts/src/inspect.rs`. */
export interface InspectArtifactRequest {
  path: string;
}

/** True when the page has a desktop shell bridge available for native file picking. */
export function hasDesktopBridge(): boolean {
  return typeof bridge()?.invoke === "function";
}

/**
 * Asks the desktop shell for one local regular file path when the desktop bridge is available.
 * Returns `null` if the person cancels or if no desktop picker is available.
 */
export async function pickLocalArtifactPath(): Promise<string | null> {
  const host = bridge();
  if (typeof host?.invoke !== "function") return null;
  try {
    const picked = await host.invoke("pick_local_file");
    return typeof picked === "string" && picked.trim().length > 0 ? picked : null;
  } catch {
    return null;
  }
}

/** Inspects one local artifact's header metadata on this device without executing or uploading it. */
export function inspectArtifact(path: string, signal?: AbortSignal): Promise<ArtifactInspection> {
  return request<ArtifactInspection>(
    "POST",
    "/api/tools/inspect-artifact",
    { path } satisfies InspectArtifactRequest,
    signal,
    { priority: "foreground" },
  );
}
