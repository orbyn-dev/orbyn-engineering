import type { BotSessionState } from "../../../generated/BotSessionState";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import type { BotState } from "./types";

export type BotStatusInput = Pick<DelegatedBotSummary, "state"> & {
  status_label?: string | null;
  last_error?: string | null;
};

const WAITING_LABEL_RE = /\bwaiting(?:\s+on|\s+for)?\s+(?:approval|you|input|permission)\b/i;
const FAILED_LABEL_RE = /^(?:failed|error)\b/i;

/** Returns true when a delegated bot is paused or waiting on user approval/input. */
export function isBotWaitingApproval(bot: BotStatusInput): boolean {
  if (bot.state === "paused") return true;
  if (bot.state === "dormant" || bot.state === "retired") return false;
  const label = bot.status_label?.trim() ?? "";
  return label.length > 0 && WAITING_LABEL_RE.test(label);
}

/** Returns true when a delegated bot settled with an error or explicit Failed label. */
export function isBotFailed(bot: BotStatusInput): boolean {
  if (bot.last_error && bot.last_error.trim().length > 0) return true;
  if (bot.state !== "dormant" && bot.state !== "retired") return false;
  const label = bot.status_label?.trim() ?? "";
  return label.length > 0 && FAILED_LABEL_RE.test(label);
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
