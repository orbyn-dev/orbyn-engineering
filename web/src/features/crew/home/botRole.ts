import type { BotRole as CanonicalBotRole } from "../bot-faces";

export type HomeBotRole =
  | "chief"
  | "build"
  | "design"
  | "review"
  | "qa"
  | "research"
  | "custom";

export type CustomBotRole = Exclude<HomeBotRole, "chief">;

export const CORE_ROLE_IDS: ReadonlySet<string> = new Set([
  "chief",
  "build",
  "review",
  "research",
]);

export function isCoreRoleId(id: string): boolean {
  return CORE_ROLE_IDS.has(id);
}

export const BOT_ROLE_LABELS: Record<HomeBotRole, string> = {
  chief: "Chief of Staff",
  build: "Builder",
  design: "Designer",
  review: "Reviewer",
  qa: "QA",
  research: "Researcher",
  custom: "Custom",
};

export const CUSTOM_BOT_ROLE_OPTIONS: readonly {
  value: CustomBotRole;
  label: string;
}[] = [
  { value: "build", label: "Builder" },
  { value: "design", label: "Designer" },
  { value: "review", label: "Reviewer" },
  { value: "qa", label: "QA" },
  { value: "research", label: "Researcher" },
  { value: "custom", label: "Custom" },
];

export const BOT_ROLE_RESPONSIBILITY: Record<HomeBotRole, string> = {
  chief: "Plans work, delegates tasks, summarizes results",
  build: "Edits code and runs tests in isolated worktrees",
  design: "Designs interfaces, flows, and visual hierarchy",
  review: "Audits diffs and checks before merge",
  qa: "Runs end-to-end verification and release checks",
  research: "Reads codebases and traces edge cases",
  custom: "Handles focused project tasks",
};

export function isWriterBotRole(role: HomeBotRole): boolean {
  return role === "build" || role === "design" || role === "qa" || role === "custom";
}

export function nextUniqueRoleName(
  role: CustomBotRole,
  existingNames: readonly string[],
): string {
  const base = BOT_ROLE_LABELS[role];
  const taken = new Set(existingNames.map((name) => name.trim().toLowerCase()));
  if (!taken.has(base.toLowerCase())) return base;
  let suffix = 2;
  while (taken.has(`${base} ${suffix}`.toLowerCase())) {
    suffix += 1;
  }
  return `${base} ${suffix}`;
}

export const HOME_TO_CANONICAL_ROLE: Record<HomeBotRole, CanonicalBotRole> = {
  chief: "chief_of_staff",
  build: "builder",
  design: "designer",
  review: "reviewer",
  qa: "qa",
  research: "researcher",
  custom: "custom",
};

export function toCanonicalBotRole(role: HomeBotRole | CanonicalBotRole): CanonicalBotRole {
  return role in HOME_TO_CANONICAL_ROLE
    ? HOME_TO_CANONICAL_ROLE[role as HomeBotRole]
    : (role as CanonicalBotRole);
}
