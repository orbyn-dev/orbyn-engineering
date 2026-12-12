import type { CrewBotRole } from "../../../generated/CrewBotRole";
import type { BotRole } from "./types";

export const CREW_MENTION_RE = /^crew\s+@([\w-]+)$/i;

export interface CrewRosterEntryLike {
  id: string;
  name: string;
  role?: string;
}

export interface ResolvedCrewSubagentBot {
  botId: string;
  rawToken: string;
  botName: string;
  role: BotRole;
  wireRole: CrewBotRole;
  recognized: boolean;
  isChief: boolean;
}

interface CanonicalDefault {
  botName: string;
  role: BotRole;
  wireRole: CrewBotRole;
  group: string;
}

const CANONICAL_DEFAULTS: Readonly<Record<string, CanonicalDefault>> = {
  build: { botName: "Builder", role: "builder", wireRole: "builder", group: "builder" },
  builder: { botName: "Builder", role: "builder", wireRole: "builder", group: "builder" },
  review: { botName: "Reviewer", role: "reviewer", wireRole: "reviewer", group: "reviewer" },
  reviewer: { botName: "Reviewer", role: "reviewer", wireRole: "reviewer", group: "reviewer" },
  research: { botName: "Researcher", role: "researcher", wireRole: "researcher", group: "researcher" },
  researcher: { botName: "Researcher", role: "researcher", wireRole: "researcher", group: "researcher" },
  design: { botName: "Designer", role: "designer", wireRole: "designer", group: "designer" },
  designer: { botName: "Designer", role: "designer", wireRole: "designer", group: "designer" },
  qa: { botName: "QA", role: "qa", wireRole: "tester", group: "qa" },
  test: { botName: "QA", role: "qa", wireRole: "tester", group: "qa" },
  tester: { botName: "QA", role: "qa", wireRole: "tester", group: "qa" },
  arch: { botName: "Architect", role: "custom", wireRole: "architect", group: "architect" },
  architect: { botName: "Architect", role: "custom", wireRole: "architect", group: "architect" },
};

function mapRosterRole(raw: string | undefined): { role: BotRole; wireRole: CrewBotRole } {
  const key = raw?.trim().toLowerCase() ?? "";
  if (key === "chief" || key === "chief_of_staff") {
    return { role: "chief_of_staff", wireRole: "architect" };
  }
  const canonical = CANONICAL_DEFAULTS[key];
  if (canonical) return { role: canonical.role, wireRole: canonical.wireRole };
  return { role: "custom", wireRole: "custom" };
}

/** Extracts `<id>` from a Crew subagent worker title (`"Crew @<id>"`), or `null` for other titles. */
export function parseCrewSubagentMention(title: string): string | null {
  const match = CREW_MENTION_RE.exec(title.trim());
  return match ? match[1]! : null;
}

/** Whether two bot identifiers refer to the same canonical bot (exact or default role alias). */
export function canonicalBotIdMatches(a: string, b: string): boolean {
  const left = a.trim().toLowerCase();
  const right = b.trim().toLowerCase();
  if (!left || !right) return false;
  if (left === right) return true;
  const leftGroup = CANONICAL_DEFAULTS[left]?.group;
  const rightGroup = CANONICAL_DEFAULTS[right]?.group;
  return Boolean(leftGroup && rightGroup && leftGroup === rightGroup);
}

/**
 * Resolves a persisted Crew subagent worker title (`"Crew @<id>"`) to its canonical `botId`,
 * roster/default display name, and role. Returns `null` for non-`Crew @...` thread titles.
 */
export function resolveCrewSubagentBot(
  title: string,
  roster?: readonly CrewRosterEntryLike[],
): ResolvedCrewSubagentBot | null {
  const rawToken = parseCrewSubagentMention(title);
  if (!rawToken) return null;
  const token = rawToken.toLowerCase();
  if (token === "chief" || /^chief[_\s-]of[_\s-]staff$/.test(token)) {
    return {
      botId: "chief",
      rawToken,
      botName: "Chief of Staff",
      role: "chief_of_staff",
      wireRole: "architect",
      recognized: true,
      isChief: true,
    };
  }

  const exact = roster?.find(
    (entry) =>
      entry.id.trim().toLowerCase() === token || entry.name.trim().toLowerCase() === token,
  );
  if (exact) {
    const mapped = mapRosterRole(exact.role ?? exact.id);
    const botId = exact.id.trim().toLowerCase() === token ? exact.id : rawToken;
    return {
      botId,
      rawToken,
      botName: exact.name.trim() || rawToken,
      role: mapped.role,
      wireRole: mapped.wireRole,
      recognized: true,
      isChief: mapped.role === "chief_of_staff",
    };
  }

  const canonical = CANONICAL_DEFAULTS[token];
  if (canonical) {
    const byRole = roster?.find((entry) => {
      const mapped = mapRosterRole(entry.role ?? entry.id);
      return mapped.wireRole === canonical.wireRole;
    });
    return {
      botId: rawToken,
      rawToken,
      botName: byRole?.name.trim() || canonical.botName,
      role: canonical.role,
      wireRole: canonical.wireRole,
      recognized: true,
      isChief: false,
    };
  }

  return {
    botId: rawToken,
    rawToken,
    botName: title.trim(),
    role: "custom",
    wireRole: "custom",
    recognized: false,
    isChief: false,
  };
}
