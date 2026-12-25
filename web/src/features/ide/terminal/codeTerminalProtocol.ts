import type { TerminalInfo } from "../../../generated/TerminalInfo";

export type TerminalCloseOutcome =
  | { kind: "exited"; exitCode: number | null }
  | { kind: "locked" }
  | { kind: "auth" }
  | { kind: "disconnected" };

const EXIT_REASON = /^exit(?:ed)?(?::(-?\d+))?$/i;
const AUTH_REASON = /^(?:person_required|desktop_required|unauthorized|auth(?:_failed|_required)?)$/i;
const LOCK_ERROR_CODES = new Set(["policy_denied", "checkout_locked", "folder_untrusted", "read_only"]);
const AUTH_ERROR_CODES = new Set(["person_required", "desktop_required", "unauthorized"]);
const ACTIVE_TERMINAL_PREFIX = "orbyn.code.terminal.v1:";
const SCREEN_PAD_X = 16;
const SCREEN_PAD_Y = 12;

export const DEFAULT_TERMINAL_COLS = 80;
export const DEFAULT_TERMINAL_ROWS = 24;
export const MIN_TERMINAL_COLS = 20;
export const MAX_TERMINAL_COLS = 300;
export const MIN_TERMINAL_ROWS = 5;
export const MAX_TERMINAL_ROWS = 120;

/**
 * Classifies a WebSocket CloseEvent for a Code checkout terminal:
 * - `1000` with `exited` / `exited:<code>` or `4000` -> clean shell exit
 * - `4003` or `checkout_locked` -> checkout locked / read-only
 * - `4001` or auth failure reason -> genuine person-auth rejection
 * - anything else -> unexpected transport drop
 */
export function classifyTerminalClose(
  event: Pick<CloseEvent, "code" | "reason"> | undefined,
): TerminalCloseOutcome {
  const code = event?.code ?? 1006;
  const reason = (event?.reason ?? "").trim();
  const exitMatch = EXIT_REASON.exec(reason);
  if (exitMatch && (code === 1000 || code === 4000)) {
    const parsed = exitMatch[1] !== undefined ? Number.parseInt(exitMatch[1], 10) : null;
    return {
      kind: "exited",
      exitCode: parsed !== null && Number.isFinite(parsed) ? parsed : null,
    };
  }
  if (code === 4000) {
    return { kind: "exited", exitCode: null };
  }
  if (code === 4003 || reason === "checkout_locked") {
    return { kind: "locked" };
  }
  if (code === 4001 || AUTH_REASON.test(reason)) {
    return { kind: "auth" };
  }
  return { kind: "disconnected" };
}

/** Classifies an HTTP API error returned while probing why a pre-upgrade WS handshake failed with 1006. */
export function classifyUpgradeFailureError(error: unknown): "auth" | "locked" | "disconnected" {
  if (!error || typeof error !== "object") return "disconnected";
  const code = "code" in error && typeof error.code === "string" ? error.code.toLowerCase() : "";
  const status = "status" in error && typeof error.status === "number" ? error.status : 0;
  if (AUTH_ERROR_CODES.has(code) || status === 401) return "auth";
  if (LOCK_ERROR_CODES.has(code) || status === 403) return "locked";
  return "disconnected";
}

export interface UpgradeProbeOptions {
  id: string;
  observe: boolean;
  listTerminals(signal?: AbortSignal): Promise<TerminalInfo[]>;
  isCheckoutLocked?(signal?: AbortSignal): Promise<boolean>;
  signal?: AbortSignal;
}

/**
 * Probes why a WebSocket closed with `1006` before `onopen` (browser hides HTTP 401/403 status on WS upgrades):
 * - Person auth rejection (`person_required` / `desktop_required` / 401) -> `auth`
 * - Pre-upgrade checkout lock (`policy_denied` / read-only worktree / active run) -> `locked`
 * - Terminal already exited -> `exited`
 * - Transient network / server failure -> `disconnected`
 */
export async function probePreUpgradeFailure({
  id,
  observe,
  listTerminals,
  isCheckoutLocked,
  signal,
}: UpgradeProbeOptions): Promise<TerminalCloseOutcome> {
  try {
    const list = await listTerminals(signal);
    if (signal?.aborted) return { kind: "disconnected" };
    const found = list.find((item) => item.id === id);
    if (found && !found.alive) {
      return { kind: "exited", exitCode: found.exit_code };
    }
  } catch (failure) {
    if (signal?.aborted) return { kind: "disconnected" };
    const kind = classifyUpgradeFailureError(failure);
    return { kind };
  }
  if (!observe && isCheckoutLocked) {
    try {
      if (await isCheckoutLocked(signal)) return { kind: "locked" };
    } catch (failure) {
      if (signal?.aborted) return { kind: "disconnected" };
      const kind = classifyUpgradeFailureError(failure);
      if (kind !== "disconnected") return { kind };
    }
  }
  return { kind: "disconnected" };
}

export function formatExitLabel(exitCode: number | null): string {
  return exitCode !== null ? `Exited (${exitCode})` : "Exited";
}

/** Computes initial fitted cols/rows from container dimensions for POST .../terminals. */
export function estimateTerminalSize(
  widthPx: number,
  heightPx: number,
  fontSize: number,
): { cols: number; rows: number } {
  if (!Number.isFinite(widthPx) || !Number.isFinite(heightPx) || widthPx <= 0 || heightPx <= 0) {
    return { cols: DEFAULT_TERMINAL_COLS, rows: DEFAULT_TERMINAL_ROWS };
  }
  const safeFont = Number.isFinite(fontSize) && fontSize > 0 ? fontSize : 13;
  const innerWidth = Math.max(0, widthPx - SCREEN_PAD_X);
  const innerHeight = Math.max(0, heightPx - SCREEN_PAD_Y);
  const cellWidth = Math.max(6, safeFont * 0.6);
  const cellHeight = Math.max(12, Math.ceil(safeFont * 1.25));
  const cols = Math.max(MIN_TERMINAL_COLS, Math.min(MAX_TERMINAL_COLS, Math.floor(innerWidth / cellWidth)));
  const rows = Math.max(MIN_TERMINAL_ROWS, Math.min(MAX_TERMINAL_ROWS, Math.floor(innerHeight / cellHeight)));
  return { cols, rows };
}

function normalizeSlashes(value: string): string {
  return value.replaceAll("\\", "/").replace(/\/+$/, "");
}

/** Resolves a terminal file link to a checkout-relative path, rejecting traversal or outside paths. */
export function resolveCheckoutFilePath(linkPath: string, checkoutCwd?: string | null): string | null {
  const normalized = linkPath.trim().replaceAll("\\", "/");
  if (!normalized || /^[A-Za-z]:(?!\/)/.test(normalized)) return null;
  let relative = normalized;
  const isAbsolute = normalized.startsWith("/") || /^[A-Za-z]:\//.test(normalized);
  if (isAbsolute) {
    if (!checkoutCwd) return null;
    const base = normalizeSlashes(checkoutCwd);
    if (!base) return null;
    const prefix = `${base}/`;
    if (normalized.startsWith(prefix)) {
      relative = normalized.slice(prefix.length);
    } else {
      return null;
    }
  }
  relative = relative.replace(/^(?:\.\/)+/, "").replace(/^\/+/, "");
  if (!relative || relative.endsWith("/")) return null;
  const parts = relative.split("/");
  if (parts.some((part) => part === "" || part === "." || part === "..")) return null;
  return relative;
}

export function readStoredTerminalId(checkoutKey: string): string | undefined {
  try {
    const value = window.sessionStorage.getItem(`${ACTIVE_TERMINAL_PREFIX}${checkoutKey}`);
    return value || undefined;
  } catch {
    return undefined;
  }
}

export function writeStoredTerminalId(checkoutKey: string, terminalId: string | undefined): void {
  try {
    const key = `${ACTIVE_TERMINAL_PREFIX}${checkoutKey}`;
    if (terminalId) window.sessionStorage.setItem(key, terminalId);
    else window.sessionStorage.removeItem(key);
  } catch {
    // Ignore storage errors in restricted environments.
  }
}
