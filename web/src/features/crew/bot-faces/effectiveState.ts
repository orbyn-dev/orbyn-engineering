import type { BotSessionState } from "../../../generated/BotSessionState";
import type { BotToolCallSummary } from "../../../generated/BotToolCallSummary";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import type { BotState } from "./types";

export type BotStatusInput = Pick<DelegatedBotSummary, "state"> & {
  status_label?: string | null;
  last_error?: string | null;
};

export type BotActivityKind = "read" | "edit" | "run";
export type BotFailureReason = "quota" | "failure";

const WAITING_LABEL_RE = /\bwaiting(?:\s+on|\s+for)?\s+(?:approval|you|input|permission)\b/i;
const FAILED_LABEL_RE = /^(?:failed|error)\b/i;
const QUOTA_RE = /\b(?:quota|rate[ -]?limit(?:ed|s)?|usage limit|too many requests|billing|credit(?:s)? (?:limit|exhausted|exceeded))\b/i;

/** Returns true when a delegated bot is paused or waiting on user approval/input. */
export function isBotWaitingApproval(bot: BotStatusInput): boolean {
  if (bot.state === "paused") return true;
  if (bot.state === "dormant" || bot.state === "retired") return false;
  const label = bot.status_label?.trim() ?? "";
  return label.length > 0 && WAITING_LABEL_RE.test(label);
}

/** Returns true when a delegated bot settled with an error or explicit Failed label. */
export function isBotFailed(bot: BotStatusInput): boolean {
  // The session state decides first: a bot that is still active is not failed, even when an
  // earlier attempt left `last_error` behind. A settled bot's explicit label wins too, so a
  // "Done" result is not read as Failed just because an old error was stored.
  if (bot.state !== "dormant" && bot.state !== "retired") return false;
  const label = bot.status_label?.trim() ?? "";
  if (label.length > 0) return FAILED_LABEL_RE.test(label);
  return Boolean(bot.last_error && bot.last_error.trim().length > 0);
}

/** Resolves canonical `BotState` from wire `(state, status_label, last_error)`. */
export function resolveBotFaceState(bot: BotStatusInput | BotSessionState): BotState {
  if (typeof bot === "string") {
    switch (bot) {
      case "acquiring":
        return "thinking";
      case "executing":
        return "working";
      case "compacting":
        return "compacting";
      case "paused":
        return "waiting";
      default:
        return "idle";
    }
  }
  if (isBotWaitingApproval(bot)) return "waiting";
  if (isBotFailed(bot)) return "failed";
  return resolveBotFaceState(bot.state);
}

/** The kind of the one verified live tool call, if any. Loops only move while a tool is running. */
export function botRunningActivity(
  bot: { active_tool_calls?: readonly BotToolCallSummary[] | null },
): BotActivityKind | null {
  return bot.active_tool_calls?.find((tool) => tool.running)?.kind ?? null;
}

/** Separates quota/limit failures from other failures for one settle per event + attempt + reason. */
export function botFailureReason(bot: BotStatusInput): BotFailureReason {
  const text = `${bot.status_label ?? ""} ${bot.last_error ?? ""}`;
  return QUOTA_RE.test(text) ? "quota" : "failure";
}
