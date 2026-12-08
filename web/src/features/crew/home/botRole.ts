import type { BotRole as CanonicalBotRole } from "../bot-faces";

export type HomeBotRole = "chief" | "build" | "review" | "research";

export const HOME_TO_CANONICAL_ROLE: Record<HomeBotRole, CanonicalBotRole> = {
  chief: "chief_of_staff",
  build: "builder",
  review: "reviewer",
  research: "researcher",
};

export function toCanonicalBotRole(role: HomeBotRole | CanonicalBotRole): CanonicalBotRole {
  return role in HOME_TO_CANONICAL_ROLE
    ? HOME_TO_CANONICAL_ROLE[role as HomeBotRole]
    : (role as CanonicalBotRole);
}
