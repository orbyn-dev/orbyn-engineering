import type { BotSessionState } from "../../../generated/BotSessionState";
import type { CrewBotRole } from "../../../generated/CrewBotRole";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import {
  isBotFailed,
  isBotWaitingApproval,
  resolveBotFaceState,
  type BotRole,
  type BotState,
  type BotStatusInput,
} from "../../crew";

export function botFaceRoleOf(role: CrewBotRole, botId?: string): BotRole {
  if (botId === "chief" || role === "architect") return "chief_of_staff";
  if (role === "reviewer") return "reviewer";
  if (role === "researcher") return "researcher";
  if (role === "designer") return "designer";
  if (role === "tester") return "qa";
  if (role === "custom") return "custom";
  return "builder";
}

export function botFaceStateOf(botOrState: BotStatusInput | BotSessionState): BotState {
  return resolveBotFaceState(botOrState);
}

export function botStatusLabelOf(
  bot: Pick<DelegatedBotSummary, "state" | "status_label"> & { last_error?: string | null },
): string {
  if (bot.status_label && bot.status_label.trim().length > 0) return bot.status_label;
  if (bot.last_error && bot.last_error.trim().length > 0) return "Failed";
  switch (bot.state) {
    case "executing":
      return "Building";
    case "acquiring":
      return "Thinking";
    case "paused":
      return "Waiting on you";
    case "queued":
      return "Queued";
    case "compacting":
      return "Compacting";
    case "retired":
      return "Done";
    default:
      return "Idle";
  }
}

export function isDelegatedBotLive(bot: Pick<DelegatedBotSummary, "bot_id" | "state">): boolean {
  if (bot.bot_id === "chief") return false;
  return (
    bot.state === "queued"
    || bot.state === "acquiring"
    || bot.state === "executing"
    || bot.state === "compacting"
    || bot.state === "paused"
  );
}

function toStatusInput(
  stateOrBot: BotStatusInput | BotSessionState,
  lastError?: string | null,
  statusLabel?: string | null,
): BotStatusInput {
  return typeof stateOrBot === "string"
    ? { state: stateOrBot, last_error: lastError ?? null, status_label: statusLabel ?? null }
    : stateOrBot;
}

export function botPillToneOf(
  stateOrBot: BotStatusInput | BotSessionState,
  lastError?: string | null,
  statusLabel?: string | null,
): "default" | "warn" | "idle" | "err" {
  const bot = toStatusInput(stateOrBot, lastError, statusLabel);
  if (isBotWaitingApproval(bot)) return "warn";
  if (isBotFailed(bot)) return "err";
  if (bot.state === "dormant" || bot.state === "queued" || bot.state === "retired") return "idle";
  return "default";
}

export function botBadgeClassOf(
  role: BotRole,
  stateOrBot: BotStatusInput | BotSessionState,
): string {
  const bot = toStatusInput(stateOrBot);
  if (isBotWaitingApproval(bot)) return "crew-sbadge crew-sbadge-waiting";
  if (isBotFailed(bot)) return "crew-sbadge crew-sbadge-err";
  if (bot.state === "dormant" || bot.state === "retired") return "crew-sbadge crew-sbadge-idle";
  if (role === "builder") return "crew-sbadge crew-sbadge-build";
  if (role === "reviewer") return "crew-sbadge crew-sbadge-review";
  if (role === "researcher") return "crew-sbadge crew-sbadge-research";
  return "crew-sbadge";
}

export function botDotClassOf(
  role: BotRole,
  stateOrBot: BotStatusInput | BotSessionState,
): string {
  const bot = toStatusInput(stateOrBot);
  if (isBotWaitingApproval(bot)) return "crew-sdot crew-sdot-warn";
  if (isBotFailed(bot)) return "crew-sdot crew-sdot-err";
  if (bot.state === "dormant" || bot.state === "queued" || bot.state === "retired") return "crew-sdot crew-sdot-muted";
  if (role === "builder") return "crew-sdot crew-sdot-build";
  if (role === "reviewer") return "crew-sdot crew-sdot-review";
  if (role === "researcher") return "crew-sdot crew-sdot-research";
  return "crew-sdot";
}
