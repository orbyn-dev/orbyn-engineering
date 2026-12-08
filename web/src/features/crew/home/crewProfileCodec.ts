import type { BotAnimationMode } from "../../../generated/BotAnimationMode";
import type { BotEffort } from "../../../generated/BotEffort";
import type { BotFaceShape } from "../../../generated/BotFaceShape";
import type { CrewBotConfig } from "../../../generated/CrewBotConfig";
import type { CrewBotRole } from "../../../generated/CrewBotRole";
import type { CrewGlobalSettings } from "../../../generated/CrewGlobalSettings";
import type { ProjectCrewProfile as WireProjectCrewProfile } from "../../../generated/ProjectCrewProfile";
import type { HomeBotRole as BotRole } from "./botRole";
import type {
  BotAnimMode,
  CrewGlobalDefaults,
  CrewRoleConfig,
  ProjectCrewProfile,
  WorktreeCleanup,
} from "./crewProfileTypes";

const BOT_ROLE_RESPONSIBILITY: Record<BotRole, string> = {
  chief: "Plans work, delegates tasks, summarizes results",
  build: "Edits code and runs tests in isolated worktrees",
  review: "Audits diffs and checks before merge",
  research: "Reads codebases and traces edge cases",
};

const BOT_ROLE_SHAPE: Record<BotRole, BotFaceShape> = {
  chief: "diamond",
  build: "hex",
  review: "arch",
  research: "circle",
};

const BOT_ROLE_COLOR: Record<BotRole, string> = {
  chief: "amber",
  build: "blue",
  review: "emerald",
  research: "violet",
};

export function toWireRole(role: BotRole): CrewBotRole {
  switch (role) {
    case "chief":
      return "architect";
    case "build":
      return "builder";
    case "review":
      return "reviewer";
    case "research":
      return "researcher";
  }
}

export function fromWireRole(role: CrewBotRole, id?: string): BotRole {
  if (id === "chief" || role === "architect") return "chief";
  if (role === "reviewer") return "review";
  if (role === "researcher") return "research";
  return "build";
}

export function toWireEffort(effort: CrewRoleConfig["effort"]): BotEffort {
  switch (effort) {
    case "Low":
      return "low";
    case "High":
      return "high";
    default:
      return "medium";
  }
}

export function fromWireEffort(effort: BotEffort): CrewRoleConfig["effort"] {
  if (effort === "low") return "Low";
  if (effort === "high" || effort === "max") return "High";
  return "Medium";
}

export function toWireAnim(mode: BotAnimMode): BotAnimationMode {
  if (mode === "expressive") return "full";
  if (mode === "off") return "off";
  return "reduced";
}

export function fromWireAnim(mode: BotAnimationMode): BotAnimMode {
  if (mode === "full") return "expressive";
  if (mode === "off") return "off";
  return "subtle";
}

export function fromWireCleanup(cleanup: boolean, current?: WorktreeCleanup): WorktreeCleanup {
  if (!cleanup) return "manual";
  return current === "on_complete" ? "on_complete" : "on_archive";
}

const UI_TO_WIRE_PROVIDER: Record<string, string> = {
  "claude sdk": "claude",
  claude: "claude",
  codex: "codex",
  opencode: "opencode",
  "gemini cli": "gemini",
  gemini: "gemini",
  cursor: "cursor",
  antigravity: "antigravity",
  kiro: "kiro",
  pi: "pi",
  fx: "fx",
};

const WIRE_TO_UI_PROVIDER: Record<string, string> = {
  claude: "Claude SDK",
  codex: "Codex",
  opencode: "OpenCode",
  gemini: "Gemini CLI",
  cursor: "Cursor",
  antigravity: "Antigravity",
  kiro: "Kiro",
  pi: "Pi",
  fx: "FX",
};

export function toWireProvider(provider: string): string {
  const trimmed = provider.trim();
  const mapped = UI_TO_WIRE_PROVIDER[trimmed.toLowerCase()];
  return mapped ?? trimmed.toLowerCase();
}

export function fromWireProvider(provider: string): string {
  const trimmed = provider.trim();
  const mapped = WIRE_TO_UI_PROVIDER[trimmed.toLowerCase()];
  return mapped ?? trimmed;
}

export function toWireBot(role: CrewRoleConfig): CrewBotConfig {
  const trimmed = role.model.trim();
  return {
    id: role.id,
    name: role.name,
    role: toWireRole(role.role),
    face_shape: BOT_ROLE_SHAPE[role.role],
    face_color: BOT_ROLE_COLOR[role.role],
    provider: toWireProvider(role.provider),
    model:
      !trimmed || trimmed === "Default" || trimmed === "antigravity-default"
        ? "default"
        : trimmed,
    effort: toWireEffort(role.effort),
    worktree_isolated: role.isolatedWorktree,
    enabled: role.enabled,
  };
}

export function fromWireBot(bot: CrewBotConfig, existing?: CrewRoleConfig): CrewRoleConfig {
  const role = fromWireRole(bot.role, bot.id);
  return {
    id: bot.id,
    role,
    name: bot.name,
    responsibility: existing?.responsibility || BOT_ROLE_RESPONSIBILITY[role],
    provider: fromWireProvider(bot.provider),
    model: bot.model,
    effort: fromWireEffort(bot.effort),
    isolatedWorktree: bot.worktree_isolated,
    enabled: bot.enabled,
  };
}

export function toWireGlobalSettings(global: CrewGlobalDefaults): CrewGlobalSettings {
  return {
    default_thread_mode: global.defaultThreadMode,
    auto_setup_new_projects: global.autoSetupProjects,
    bot_animations: toWireAnim(global.botAnimations),
    default_roster: global.roles.map(toWireBot),
    max_parallel_bots: global.maxParallelBots,
    turn_budget: global.turnLimit,
    cleanup_worktrees: global.worktreeCleanup !== "manual",
  };
}

export function fromWireGlobalSettings(
  wire: CrewGlobalSettings,
  current: CrewGlobalDefaults,
): CrewGlobalDefaults {
  const existingById = new Map(current.roles.map((r) => [r.id, r]));
  const roles =
    wire.default_roster.length > 0
      ? wire.default_roster.map((bot) => fromWireBot(bot, existingById.get(bot.id)))
      : current.roles.map((r) => ({ ...r }));
  return {
    defaultThreadMode: wire.default_thread_mode,
    autoSetupProjects: wire.auto_setup_new_projects,
    botAnimations: fromWireAnim(wire.bot_animations),
    maxParallelBots: Math.min(8, Math.max(1, wire.max_parallel_bots)),
    turnLimit: Math.max(1, wire.turn_budget),
    worktreeCleanup: fromWireCleanup(wire.cleanup_worktrees, current.worktreeCleanup),
    roles,
  };
}

export function toWireProjectProfile(
  profile: ProjectCrewProfile,
  global: CrewGlobalDefaults,
): WireProjectCrewProfile {
  return {
    project_id: profile.projectId,
    state: profile.status,
    stale_reasons: [...(profile.staleReasons ?? [])],
    default_thread_mode: profile.defaultThreadMode ?? null,
    roster: profile.roles.map(toWireBot),
    max_parallel_bots: profile.maxParallelBots,
    turn_budget: global.turnLimit,
    cleanup_worktrees: global.worktreeCleanup !== "manual",
    max_depth: 1,
    checks: [...profile.checks],
    detected_stack: [],
    updated_at: null,
  };
}

export function fromWireProjectProfile(
  wire: WireProjectCrewProfile,
  global: CrewGlobalDefaults,
  existing?: ProjectCrewProfile,
): ProjectCrewProfile {
  const existingById = new Map((existing?.roles ?? global.roles).map((r) => [r.id, r]));
  const roles =
    wire.roster.length > 0
      ? wire.roster.map((bot) => fromWireBot(bot, existingById.get(bot.id)))
      : global.roles.map((r) => ({ ...r }));
  return {
    projectId: wire.project_id,
    status: wire.state,
    useGlobalDefaults: wire.state === "unconfigured" && (existing?.useGlobalDefaults ?? true),
    workMode: existing?.workMode ?? "isolated",
    maxParallelBots: Math.min(8, Math.max(1, wire.max_parallel_bots)),
    checks: wire.checks.length > 0 ? [...wire.checks] : [...(existing?.checks ?? [])],
    roles,
    staleReasons: [...wire.stale_reasons],
    defaultThreadMode: wire.default_thread_mode ?? null,
  };
}
