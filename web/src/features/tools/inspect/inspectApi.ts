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

/** Discriminated outcome of asking the desktop shell for one local file path. */
export type PickLocalArtifactResult =
  | { kind: "picked"; path: string }
  | { kind: "cancelled" }
  | { kind: "unavailable"; message: string }
  | { kind: "error"; message: string };

const PICK_UNAVAILABLE_MESSAGE =
  "The desktop file picker isn’t available in this window. Enter a local file path below.";
const PICK_FORBIDDEN_MESSAGE =
  "File picker access was denied in this window. Enter a local file path below.";
const PICK_FAILED_MESSAGE =
  "Couldn’t open the file picker. Enter a local file path below.";
const PICK_INVALID_PATH_MESSAGE =
  "The file picker returned an invalid path. Enter a local file path below.";

/** True when the page has a desktop shell bridge available for native file picking. */
export function hasDesktopBridge(): boolean {
  return typeof bridge()?.invoke === "function";
}

function classifyPickFailure(caught: unknown): PickLocalArtifactResult {
  const raw =
    caught instanceof Error
      ? caught.message
      : typeof caught === "string"
        ? caught
        : "";
  if (/forbidden|not allowed|permission denied|denied/i.test(raw)) {
    return { kind: "error", message: PICK_FORBIDDEN_MESSAGE };
  }
  if (/not found|unknown command|unavailable|unregistered|unsupported/i.test(raw)) {
    return { kind: "unavailable", message: PICK_UNAVAILABLE_MESSAGE };
  }
  return { kind: "error", message: PICK_FAILED_MESSAGE };
}

/**
 * Asks the desktop shell for one local regular file path when the desktop bridge is available.
 * Distinguishes selection, clean cancellation, unavailable/unregistered command, and failure.
 */
export async function pickLocalArtifactPath(): Promise<PickLocalArtifactResult> {
  const host = bridge();
  if (typeof host?.invoke !== "function") {
    return { kind: "unavailable", message: PICK_UNAVAILABLE_MESSAGE };
  }
  let picked: unknown;
  try {
    picked = await host.invoke.call(host, "pick_local_file");
  } catch (caught) {
    return classifyPickFailure(caught);
  }
  if (picked === null || picked === undefined) {
    return { kind: "cancelled" };
  }
  // eslint-disable-next-line no-control-regex
  if (typeof picked !== "string" || picked.trim().length === 0 || picked.length > 4096 || /[\u0000-\u001f\u007f]/.test(picked)) {
    return { kind: "error", message: PICK_INVALID_PATH_MESSAGE };
  }
  return { kind: "picked", path: picked };
}

/** Runs either a custom picker override or the desktop bridge picker and normalizes its result. */
export async function resolveLocalArtifactPick(
  override?: () => Promise<string | PickLocalArtifactResult | null>,
): Promise<PickLocalArtifactResult> {
  if (!override) return pickLocalArtifactPath();
  try {
    const picked = await override();
    if (picked === null) return { kind: "cancelled" };
    if (typeof picked === "string") {
      return picked.trim().length > 0 ? { kind: "picked", path: picked } : { kind: "cancelled" };
    }
    return picked;
  } catch (caught) {
    return classifyPickFailure(caught);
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
