import type { EngineModels } from "../../../api/types";
import type { BotAnimationMode } from "../../../generated/BotAnimationMode";
import type { BotEffort } from "../../../generated/BotEffort";
import type { BotFaceShape } from "../../../generated/BotFaceShape";
import type { CrewBotConfig } from "../../../generated/CrewBotConfig";
import type { CrewBotRole } from "../../../generated/CrewBotRole";
import type { CrewGlobalSettings } from "../../../generated/CrewGlobalSettings";
import type { ProjectCrewProfile as WireProjectCrewProfile } from "../../../generated/ProjectCrewProfile";
import { defaultModel, effortOption } from "../../../product/state/modelStore";
import { DEFAULT_BOT_FACE_STYLE, isBotFaceStyle } from "../bot-faces";
import {
  BOT_ROLE_RESPONSIBILITY,
  isWriterBotRole,
  nextUniqueRoleName,
  type CustomBotRole,
  type HomeBotRole as BotRole,
} from "./botRole";
import type {
  BotAnimMode,
  BotFaceStyle,
  CrewEffort,
  CrewGlobalDefaults,
  CrewRoleConfig,
  ProjectCrewProfile,
  WorktreeCleanup,
} from "./crewProfileTypes";
import {
  DEFAULT_CHIEF_WAKE_CEILING,
  EXECUTION_POLICY_VERSION,
  continuousExecutionPolicy,
  effectiveChiefWakeCeiling,
  isSupportedExecutionPolicy,
  sanitizeChiefWakeCeiling,
  sanitizeExecutionPolicy,
} from "./execution/crewExecutionPolicy";

const BOT_ROLE_SHAPE: Record<BotRole, BotFaceShape> = {
  chief: "diamond",
  build: "hex",
  design: "squircle",
  review: "arch",
  qa: "pill",
  research: "circle",
  custom: "squircle",
};

const BOT_ROLE_COLOR: Record<BotRole, string> = {
  chief: "amber",
  build: "blue",
  design: "pink",
  review: "emerald",
  qa: "teal",
  research: "violet",
  custom: "indigo",
};

export function toWireRole(role: BotRole): CrewBotRole {
  switch (role) {
    case "chief":
      return "architect";
    case "build":
      return "builder";
    case "design":
      return "designer";
    case "review":
      return "reviewer";
    case "qa":
      return "tester";
    case "research":
      return "researcher";
    case "custom":
      return "custom";
  }
}

export function fromWireRole(role: CrewBotRole, id?: string): BotRole {
  if (id === "chief" || role === "architect") return "chief";
  if (role === "designer") return "design";
  if (role === "reviewer") return "review";
  if (role === "tester") return "qa";
  if (role === "researcher") return "research";
  if (role === "custom") return "custom";
  return "build";
}

export function effortFromModelOptionId(id?: string | null): CrewEffort | null {
  if (id == null) return null;
  switch (id.trim().toLowerCase()) {
    case "":
    case "default":
      return "Default";
    case "low":
      return "Low";
    case "medium":
      return "Medium";
    case "high":
      return "High";
    case "xhigh":
    case "extra_high":
    case "extra high":
      return "Extra high";
    case "max":
      return "Max";
    default:
      return null;
  }
}

export function toWireEffort(effort: CrewEffort): BotEffort {
  switch (effort) {
    case "Default":
      return "default";
    case "Low":
      return "low";
    case "Medium":
      return "medium";
    case "High":
      return "high";
    case "Extra high":
      return "xhigh";
    case "Max":
      return "max";
  }
}

export function fromWireEffort(effort: BotEffort): CrewEffort {
  switch (effort) {
    case "default":
      return "Default";
    case "low":
      return "Low";
    case "medium":
      return "Medium";
    case "high":
      return "High";
    case "xhigh":
      return "Extra high";
    case "max":
      return "Max";
    default:
      return "Default";
  }
}

function toWireAnim(mode: BotAnimMode): BotAnimationMode {
  if (mode === "expressive") return "full";
  if (mode === "off") return "off";
  return "reduced";
}

function fromWireAnim(mode: BotAnimationMode): BotAnimMode {
  if (mode === "full") return "expressive";
  if (mode === "off") return "off";
  return "subtle";
}

function fromWireCleanup(cleanup: boolean, current?: WorktreeCleanup): WorktreeCleanup {
  if (!cleanup) return "manual";
  return current === "on_complete" ? "on_complete" : "on_archive";
}

const UI_TO_WIRE_PROVIDER: Record<string, string> = {
  "claude sdk": "claude", "claude code": "claude", claude: "claude",
  codex: "codex", opencode: "opencode",
  "gemini cli": "gemini", gemini: "gemini",
  deepseek: "deepseek", "deepseek harness": "deepseek", dsh: "deepseek",
  cursor: "cursor", antigravity: "antigravity", agy: "antigravity",
  kiro: "kiro", pi: "pi", fx: "fx",
  "orbyn harness": "orbyn-harness", "orbyn-harness": "orbyn-harness", harness: "orbyn-harness",
};

const WIRE_TO_UI_PROVIDER: Record<string, string> = {
  claude: "Claude SDK", codex: "Codex", opencode: "OpenCode",
  gemini: "Gemini CLI", deepseek: "DeepSeek", cursor: "Cursor",
  antigravity: "Antigravity", kiro: "Kiro", pi: "Pi", fx: "FX",
  "orbyn-harness": "Orbyn Harness",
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
    face_shape: role.savedFace?.face_shape ?? BOT_ROLE_SHAPE[role.role],
    face_style: role.faceStyle,
    face_color: role.savedFace?.face_color ?? BOT_ROLE_COLOR[role.role],
    ...(role.skillProfile !== undefined ? { skill_profile: role.skillProfile } : {}),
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

export const isLegacyDefaultBabyBoss = (defaultFaceStyle: BotFaceStyle, roles: readonly CrewRoleConfig[]) =>
  defaultFaceStyle === "baby_boss" && roles.every((r) => r.faceStyle === "baby_boss" && !r.savedFace && r.sunglasses === undefined);

const toWireBotSunglasses = (roles: readonly CrewRoleConfig[]): Record<string, boolean> =>
  Object.fromEntries(roles.filter((r) => typeof r.sunglasses === "boolean").map((r) => [r.id, r.sunglasses!]));

function fromWireBot(
  bot: CrewBotConfig,
  existing?: CrewRoleConfig,
  fallbackStyle: BotFaceStyle = DEFAULT_BOT_FACE_STYLE,
  wireSunglasses?: boolean,
): CrewRoleConfig {
  const role = fromWireRole(bot.role, bot.id);
  const sunglasses = typeof wireSunglasses === "boolean" ? wireSunglasses : existing?.sunglasses;
  return {
    id: bot.id,
    role,
    faceStyle: isBotFaceStyle(bot.face_style) ? bot.face_style : fallbackStyle,
    ...(bot.face_shape !== BOT_ROLE_SHAPE[role] || bot.face_color !== BOT_ROLE_COLOR[role]
      ? { savedFace: { face_shape: bot.face_shape, face_color: bot.face_color } } : {}),
    ...(sunglasses !== undefined ? { sunglasses } : {}),
    ...(bot.skill_profile !== undefined ? { skillProfile: bot.skill_profile } : {}),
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
  const bot_sunglasses = toWireBotSunglasses(global.roles);
  return {
    default_thread_mode: global.defaultThreadMode,
    chief_comms_mode: global.chiefCommsMode,
    auto_setup_new_projects: global.autoSetupProjects,
    bot_animations: toWireAnim(global.botAnimations),
    default_face_style: global.defaultFaceStyle,
    default_roster: global.roles.map(toWireBot),
    max_parallel_bots: global.maxParallelBots,
    turn_budget: global.turnLimit,
    cleanup_worktrees: global.worktreeCleanup !== "manual",
    ...(Object.keys(bot_sunglasses).length > 0 ? { bot_sunglasses } : {}),
  };
}

export function fromWireGlobalSettings(
  wire: CrewGlobalSettings,
  current: CrewGlobalDefaults,
): CrewGlobalDefaults {
  const defaultFaceStyle = isBotFaceStyle(wire.default_face_style)
    ? wire.default_face_style
    : DEFAULT_BOT_FACE_STYLE;
  const existingById = new Map(current.roles.map((r) => [r.id, r]));
  const roles =
    wire.default_roster.length > 0
      ? wire.default_roster.map((bot) => fromWireBot(bot, existingById.get(bot.id), defaultFaceStyle, wire.bot_sunglasses?.[bot.id]))
      : current.roles.map((r) => ({ ...r }));
  const legacy = isLegacyDefaultBabyBoss(defaultFaceStyle, roles);
  const nextRoles = legacy ? roles.map((r) => ({ ...r, faceStyle: DEFAULT_BOT_FACE_STYLE })) : roles;
  return {
    defaultThreadMode: wire.default_thread_mode,
    chiefCommsMode: wire.chief_comms_mode === "tool_only" ? "tool_only" : "standard",
    autoSetupProjects: wire.auto_setup_new_projects,
    botAnimations: fromWireAnim(wire.bot_animations),
    defaultFaceStyle: legacy ? DEFAULT_BOT_FACE_STYLE : defaultFaceStyle,
    maxParallelBots: Math.min(8, Math.max(1, wire.max_parallel_bots)),
    turnLimit: Math.max(1, Math.round(wire.turn_budget)),
    worktreeCleanup: fromWireCleanup(wire.cleanup_worktrees, current.worktreeCleanup),
    roles: nextRoles,
  };
}

export function toWireProjectProfile(
  profile: ProjectCrewProfile,
  global: CrewGlobalDefaults,
): WireProjectCrewProfile {
  const policy = isSupportedExecutionPolicy(profile.executionPolicy)
    ? continuousExecutionPolicy()
    : null;
  const bot_sunglasses = toWireBotSunglasses(profile.roles);
  return {
    project_id: profile.projectId,
    state: profile.status,
    stale_reasons: [...(profile.staleReasons ?? [])],
    default_thread_mode: profile.defaultThreadMode ?? null,
    chief_comms_mode: profile.chiefCommsMode ?? null,
    work_mode: profile.workMode,
    roster: profile.roles.map(toWireBot),
    max_parallel_bots: profile.maxParallelBots,
    turn_budget: profile.turnLimit ?? global.turnLimit,
    ...(policy ? { execution_policy: policy } : {}),
    chief_wake_ceiling: effectiveChiefWakeCeiling(profile, global.turnLimit),
    cleanup_worktrees: (profile.worktreeCleanup ?? global.worktreeCleanup) !== "manual",
    max_depth: 1,
    checks: [...profile.checks],
    detected_stack: [...(profile.detectedStack ?? [])],
    updated_at: null,
    ...(Object.keys(bot_sunglasses).length > 0 ? { bot_sunglasses } : {}),
  };
}

export const DEFAULT_CREW_MODEL = "default";

export interface CrewEffortOption {
  value: CrewEffort;
  label: string;
  unsupported?: boolean;
}

const ALL_CREW_EFFORTS: readonly CrewEffort[] = ["Default", "Low", "Medium", "High", "Extra high", "Max"];

const FALLBACK_EFFORTS_BY_PROVIDER: Record<string, readonly CrewEffort[]> = {
  claude: ["Default", "Low", "Medium", "High", "Extra high", "Max"],
  codex: ["Default", "Low", "Medium", "High", "Extra high"],
  opencode: ["Default"],
  deepseek: ["Default", "Low", "Medium", "High", "Extra high", "Max"],
  "orbyn-harness": ["Default", "Low", "Medium", "High"],
};

export function isDefaultCrewModel(model?: string | null): boolean {
  if (!model) return true;
  const trimmed = model.trim();
  return (
    trimmed === "" ||
    trimmed === DEFAULT_CREW_MODEL ||
    trimmed === "Default" ||
    trimmed === "antigravity-default"
  );
}

export function isAuthoritativeEngineModels(
  entry?: EngineModels | null,
): entry is EngineModels {
  return Boolean(
    entry &&
      entry.source === "engine" &&
      !entry.fallback &&
      !entry.error &&
      entry.models.length > 0,
  );
}

function resolveEffortOption(modelId: string | undefined, entry: EngineModels) {
  const trimmed = modelId?.trim();
  const matched = isDefaultCrewModel(trimmed)
    ? defaultModel(entry.models)
    : (entry.models.find((m) => m.id === trimmed) ?? null);
  const fromModel = effortOption(matched);
  if (fromModel) return fromModel;
  return (
    entry.options?.find((option) => option.id === "effort") ??
    entry.options?.find((option) => option.id === "config:reasoning_effort") ??
    null
  );
}

export function effortOptionsForModel(
  provider: string,
  modelId?: string,
  currentEffort?: CrewEffort,
  entry?: EngineModels | null,
): CrewEffortOption[] {
  const options: CrewEffortOption[] = [{ value: "Default", label: "Default" }];
  const seen = new Set<CrewEffort>(["Default"]);
  if (isAuthoritativeEngineModels(entry)) {
    const opt = resolveEffortOption(modelId, entry);
    for (const val of opt?.values ?? []) {
      const mapped = effortFromModelOptionId(val.id);
      if (mapped && !seen.has(mapped)) {
        seen.add(mapped);
        options.push({ value: mapped, label: mapped });
      }
    }
  } else {
    const fallback = FALLBACK_EFFORTS_BY_PROVIDER[toWireProvider(provider)] ?? ALL_CREW_EFFORTS;
    for (const effort of fallback) {
      if (!seen.has(effort)) {
        seen.add(effort);
        options.push({ value: effort, label: effort });
      }
    }
  }
  if (currentEffort && !seen.has(currentEffort)) {
    options.unshift({
      value: currentEffort,
      label: `${currentEffort} (unsupported)`,
      unsupported: true,
    });
  }
  return options;
}

export function defaultEffortForModel(
  provider: string,
  modelId?: string,
  currentEffort?: CrewEffort,
  entry?: EngineModels | null,
): CrewEffort {
  const supported = effortOptionsForModel(provider, modelId, undefined, entry);
  if (currentEffort && supported.some((opt) => opt.value === currentEffort)) {
    return currentEffort;
  }
  if (isAuthoritativeEngineModels(entry)) {
    const opt = resolveEffortOption(modelId, entry);
    for (const val of opt?.values ?? []) {
      if (!val.default) continue;
      const mapped = effortFromModelOptionId(val.id);
      if (mapped && supported.some((s) => s.value === mapped)) return mapped;
    }
  }
  return "Default";
}

export function buildCustomCrewRole(
  role: CustomBotRole,
  existingRoles: readonly CrewRoleConfig[],
  provider: string,
  model: string,
  effort: CrewEffort,
  faceStyle: BotFaceStyle = DEFAULT_BOT_FACE_STYLE,
  savedFace?: CrewRoleConfig["savedFace"],
): CrewRoleConfig {
  const index = existingRoles.length + 1;
  return {
    id: `role-${Date.now()}-${index}`,
    role,
    faceStyle,
    ...(savedFace ? { savedFace } : {}),
    name: nextUniqueRoleName(
      role,
      existingRoles.map((entry) => entry.name),
    ),
    responsibility: BOT_ROLE_RESPONSIBILITY[role],
    provider,
    model,
    effort,
    isolatedWorktree: isWriterBotRole(role),
    enabled: true,
  };
}

export function roleTypeUpdatePatch(
  current: CrewRoleConfig,
  nextRole: CustomBotRole,
): Partial<CrewRoleConfig> {
  const nextWriter = isWriterBotRole(nextRole);
  const prevWriter = isWriterBotRole(current.role);
  const isolatedWorktree = !nextWriter
    ? false
    : !prevWriter
      ? true
      : current.isolatedWorktree;
  const shouldUpdateResp =
    !current.responsibility ||
    current.responsibility === BOT_ROLE_RESPONSIBILITY[current.role];
  return {
    role: nextRole,
    ...(current.role !== nextRole ? { savedFace: undefined } : {}),
    isolatedWorktree,
    ...(shouldUpdateResp ? { responsibility: BOT_ROLE_RESPONSIBILITY[nextRole] } : {}),
  };
}

function wireMatchesDefaults(
  wire: WireProjectCrewProfile,
  roles: readonly CrewRoleConfig[],
  expectedParallel: number,
  expectedTurnLimit: number,
  expectedCleanup: WorktreeCleanup,
): boolean {
  // Wake ceiling is project-only (default 20 wakes). Continuous v1 (including legacy `"finite"`
  // or omitted policy) matches defaults on reload; an unknown policy or overridden ceiling is a
  // project override.
  if (wire.execution_policy != null) {
    if (wire.execution_policy.version !== EXECUTION_POLICY_VERSION) return false;
    if (wire.execution_policy.mode !== "continuous" && wire.execution_policy.mode !== "finite") return false;
  }
  if (wire.chief_wake_ceiling != null && wire.chief_wake_ceiling !== DEFAULT_CHIEF_WAKE_CEILING) return false;
  // Work mode is a per-project choice with no global counterpart; it never
  // decides whether the project follows global defaults.
  if (wire.default_thread_mode != null || wire.chief_comms_mode != null) return false;
  if (wire.max_parallel_bots !== Math.min(8, Math.max(1, expectedParallel))) return false;
  if (Math.max(1, Math.round(wire.turn_budget)) !== Math.max(1, Math.round(expectedTurnLimit))) {
    return false;
  }
  if (wire.cleanup_worktrees !== (expectedCleanup !== "manual")) return false;
  if (wire.roster.length === 0) return true;
  const expectedWire = roles.map(toWireBot);
  if (wire.roster.length !== expectedWire.length) return false;
  return wire.roster.every((bot, idx) => {
    const ref = expectedWire[idx]!;
    return (
      bot.id === ref.id
      && bot.role === ref.role
      && bot.name === ref.name
      && bot.provider.toLowerCase() === ref.provider.toLowerCase()
      && bot.model === ref.model
      && bot.effort === ref.effort
      && bot.worktree_isolated === ref.worktree_isolated
      && bot.enabled === ref.enabled
      && bot.skill_profile === ref.skill_profile
      && bot.face_shape === ref.face_shape
      && bot.face_color === ref.face_color
      && (bot.face_style ?? DEFAULT_BOT_FACE_STYLE) === (ref.face_style ?? DEFAULT_BOT_FACE_STYLE)
      && (wire.bot_sunglasses?.[bot.id] === true) === (roles[idx]?.sunglasses === true)
    );
  });
}

export function fromWireProjectProfile(
  wire: WireProjectCrewProfile,
  global: CrewGlobalDefaults,
  existing?: ProjectCrewProfile,
  preserveOverrideFlag = false,
): ProjectCrewProfile {
  const existingById = new Map((existing?.roles ?? global.roles).map((r) => [r.id, r]));
  const roles =
    wire.roster.length > 0
      ? wire.roster.map((bot) => fromWireBot(bot, existingById.get(bot.id), global.defaultFaceStyle, wire.bot_sunglasses?.[bot.id]))
      : global.roles.map((r) => ({ ...r }));
  const matchesGlobal = wireMatchesDefaults(
    wire,
    global.roles,
    global.maxParallelBots,
    global.turnLimit,
    global.worktreeCleanup,
  );
  const unchangedInherited =
    Boolean(existing?.useGlobalDefaults)
    && wireMatchesDefaults(
      wire,
      existing!.roles,
      existing!.maxParallelBots,
      existing!.turnLimit ?? global.turnLimit,
      existing!.worktreeCleanup ?? global.worktreeCleanup,
    );
  const useGlobalDefaults =
    wire.state === "unconfigured"
      ? (preserveOverrideFlag ? (existing?.useGlobalDefaults ?? true) : true)
      : preserveOverrideFlag
        ? (existing?.useGlobalDefaults ?? true) && matchesGlobal
        : matchesGlobal || unchangedInherited;
  return {
    projectId: wire.project_id,
    status: wire.state,
    useGlobalDefaults,
    workMode: wire.work_mode ?? "isolated",
    maxParallelBots: Math.min(8, Math.max(1, wire.max_parallel_bots)),
    checks: [...wire.checks],
    ...(wire.detected_stack?.length ? { detectedStack: [...wire.detected_stack] } : {}),
    roles,
    staleReasons: [...wire.stale_reasons],
    defaultThreadMode: wire.default_thread_mode ?? null,
    chiefCommsMode: wire.chief_comms_mode ?? null,
    turnLimit: Math.max(1, Math.round(wire.turn_budget)),
    executionPolicy: wire.execution_policy
      ? sanitizeExecutionPolicy(wire.execution_policy)
      : undefined,
    chiefWakeCeiling: sanitizeChiefWakeCeiling(wire.chief_wake_ceiling),
    worktreeCleanup: fromWireCleanup(
      wire.cleanup_worktrees,
      existing?.worktreeCleanup ?? global.worktreeCleanup,
    ),
  };
}
