import { macModifier } from "../../product/shell/shortcuts";
import { DEFAULT_VOICE_HOTKEY } from "../../product/shell/shortcutLabels";

export type LivePillMode = "ready" | "voice" | "approval";

export type LivePillVoicePhase = "idle" | "listening" | "thinking" | "speaking" | "operating";

export interface LivePillApprovalItem {
  id: string;
  appName: string;
  appId?: string | null;
  bundleOrAumid?: string | null;
  actionSummary: string;
  riskLevel?: "normal" | "high";
}

export type LivePillApprovalDecision = "reject" | "allow_once" | "always_allow";

export interface LivePillSnapshot {
  mode: LivePillMode;
  shortcut: string;
  voicePhase: LivePillVoicePhase;
  voiceMuted: boolean;
  speakerMuted: boolean;
  voiceElapsedSec: number;
  voiceCaption: string;
  vadActive: boolean;
  audioLevel: number;
  computerActive: boolean;
  computerPaused: boolean;
  computerAppName: string | null;
  pauseReason: string | null;
  pendingApproval: LivePillApprovalItem | null;
  decisionError: string | null;
}

export const DEFAULT_LIVE_PILL_SHORTCUT = DEFAULT_VOICE_HOTKEY;

export const INITIAL_LIVE_PILL_SNAPSHOT: LivePillSnapshot = {
  mode: "ready",
  shortcut: DEFAULT_LIVE_PILL_SHORTCUT,
  voicePhase: "idle",
  voiceMuted: false,
  speakerMuted: false,
  voiceElapsedSec: 0,
  voiceCaption: "",
  vadActive: false,
  audioLevel: 0,
  computerActive: false,
  computerPaused: false,
  computerAppName: null,
  pauseReason: null,
  pendingApproval: null,
  decisionError: null,
};

export interface LivePillDimensions {
  width: number;
  height: number;
}

/** Matches Rust `preset_size_for_mode` in `desktop/src-tauri/src/live_pill/mod.rs`. */
export function pillDimensionsForMode(mode: LivePillMode): LivePillDimensions {
  switch (mode) {
    case "ready":
      return { width: 348, height: 56 };
    case "voice":
      return { width: 432, height: 64 };
    case "approval":
      return { width: 456, height: 152 };
  }
}

/** Formats elapsed seconds as `m:ss` (e.g. `0:04`, `1:23`). */
export function formatElapsedTimer(totalSeconds: number): string {
  const safe = Number.isFinite(totalSeconds) && totalSeconds > 0 ? Math.floor(totalSeconds) : 0;
  const minutes = Math.floor(safe / 60);
  const seconds = safe % 60;
  return `${minutes}:${seconds < 10 ? "0" : ""}${seconds}`;
}

/** Formats a configured hotkey string into a compact glyph badge. */
export function formatShortcutBadge(hotkey: string, isMac: boolean): string {
  const raw = hotkey.trim() || DEFAULT_LIVE_PILL_SHORTCUT;
  const parts = raw
    .split("+")
    .map((part) => part.trim())
    .filter(Boolean);
  if (!isMac) {
    return parts.join("+");
  }
  const tokens: string[] = [];
  for (const part of parts) {
    const lower = part.toLowerCase();
    if (lower === "cmd" || lower === "command" || lower === "meta" || lower === "super" || lower === "mod") {
      tokens.push(macModifier.command);
    } else if (lower === "option" || lower === "alt") {
      tokens.push(macModifier.option);
    } else if (lower === "shift") {
      tokens.push(macModifier.shift);
    } else if (lower === "ctrl" || lower === "control") {
      tokens.push(macModifier.control);
    } else if (lower === "space") {
      tokens.push("Space");
    } else {
      tokens.push(part.length === 1 ? part.toUpperCase() : part);
    }
  }
  return tokens.join("");
}

/** Resolves which of the 3 pill states takes visual priority. */
export function resolveEffectivePillMode(state: LivePillSnapshot): LivePillMode {
  if (state.pendingApproval || state.computerPaused) {
    return "approval";
  }
  if (state.mode === "approval" && state.computerActive) {
    return "approval";
  }
  if (state.voicePhase !== "idle" || state.mode === "voice") {
    return "voice";
  }
  return "ready";
}

/** Reads an optional `?mode=ready|voice|approval` hint from `#/live-pill?...`. */
export function parseInitialModeFromHash(hash: string): LivePillMode | null {
  const queryIndex = hash.indexOf("?");
  if (queryIndex === -1) return null;
  const params = new URLSearchParams(hash.slice(queryIndex + 1));
  const mode = params.get("mode");
  if (mode === "ready" || mode === "voice" || mode === "approval") {
    return mode;
  }
  return null;
}

export function isLivePillRoute(hash: string): boolean {
  return hash === "#/live-pill" || hash.startsWith("#/live-pill?") || hash.startsWith("#/live-pill/");
}

/** Builds the initial floating pill snapshot from the optional hash mode hint and test overrides. */
export function buildInitialLivePillSnapshot(
  override?: Partial<LivePillSnapshot>,
): LivePillSnapshot {
  const hashMode =
    typeof window !== "undefined" ? parseInitialModeFromHash(window.location.hash) : null;
  return {
    ...INITIAL_LIVE_PILL_SNAPSHOT,
    ...(hashMode ? { mode: hashMode } : {}),
    ...(hashMode === "voice"
      ? {
          voicePhase: "listening",
          voiceCaption: "Listening. Ask anything.",
        }
      : {}),
    ...(hashMode === "approval"
      ? {
          computerActive: true,
          computerAppName: "Terminal",
          pendingApproval: {
            id: "preview-approval",
            appName: "Terminal",
            actionSummary: "Run pytest tests/unit",
          },
        }
      : {}),
    ...override,
  };
}

/**
 * Returns true only when an incoming sync patch resolves, errors, or replaces the busy approval ID.
 * Routine same-ID snapshots (e.g. pause or caption updates) keep the pending request locked.
 */
export function shouldClearBusyApprovalOnSync(
  currentBusyApprovalId: string | null,
  patch: Partial<LivePillSnapshot>,
): boolean {
  if (currentBusyApprovalId === null) return false;
  if (typeof patch.decisionError === "string" && patch.decisionError.length > 0) {
    return true;
  }
  if ("pendingApproval" in patch) {
    return (patch.pendingApproval?.id ?? null) !== currentBusyApprovalId;
  }
  return false;
}
