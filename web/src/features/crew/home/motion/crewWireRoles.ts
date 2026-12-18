import type { CrewBotRole } from "../../../../generated/CrewBotRole";
import type { BotRole } from "../../bot-faces";

/** Maps a wire Crew bot role to its canonical face role; Chief and QA keep their identities. */
export function mapWireBotRole(role: CrewBotRole, botId?: string): BotRole {
  if (botId === "chief" || role === "architect") return "chief_of_staff";
  if (role === "reviewer") return "reviewer";
  if (role === "designer") return "designer";
  if (role === "tester") return "qa";
  if (role === "researcher") return "researcher";
  if (role === "custom") return "custom";
  return "builder";
}
