import type { BotSessionState } from "../../../generated/BotSessionState";
import type { CrewBotRole } from "../../../generated/CrewBotRole";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import type { BotRole, BotState } from "../../crew";

export function botFaceRoleOf(role: CrewBotRole, botId?: string): BotRole {
  if (botId === "chief" || role === "architect") return "chief_of_staff";
  if (role === "reviewer") return "reviewer";
  if (role === "researcher") return "researcher";
  if (role === "designer") return "designer";
  if (role === "tester") return "qa";
  if (role === "custom") return "custom";
  return "builder";
}

export function botFaceStateOf(state: BotSessionState): BotState {
  switch (state) {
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

export function botStatusLabelOf(bot: Pick<DelegatedBotSummary, "state" | "status_label">): string {
  if (bot.status_label && bot.status_label.trim().length > 0) return bot.status_label;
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
  );
}

export function botPillToneOf(
  state: BotSessionState,
  lastError?: string | null,
): "default" | "warn" | "idle" | "err" {
  if (lastError && lastError.trim().length > 0) return "err";
  if (state === "paused") return "warn";
  if (state === "dormant" || state === "queued" || state === "retired") return "idle";
  return "default";
}

export function botBadgeClassOf(role: BotRole, state: BotSessionState): string {
  if (state === "paused") return "crew-sbadge crew-sbadge-waiting";
  if (state === "dormant" || state === "retired") return "crew-sbadge crew-sbadge-idle";
  if (role === "builder") return "crew-sbadge crew-sbadge-build";
  if (role === "reviewer") return "crew-sbadge crew-sbadge-review";
  if (role === "researcher") return "crew-sbadge crew-sbadge-research";
  return "crew-sbadge";
}

export function botDotClassOf(role: BotRole, state: BotSessionState): string {
  if (state === "paused") return "crew-sdot crew-sdot-warn";
  if (state === "dormant" || state === "queued" || state === "retired") return "crew-sdot crew-sdot-muted";
  if (role === "builder") return "crew-sdot crew-sdot-build";
  if (role === "reviewer") return "crew-sdot crew-sdot-review";
  if (role === "researcher") return "crew-sdot crew-sdot-research";
  return "crew-sdot";
}
