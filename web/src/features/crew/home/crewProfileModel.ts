import type { EngineModels, EngineStatus, ModelInfo } from "../../../api/types";
import type { BotFaceShape } from "../../../generated/BotFaceShape";
import {
  DEFAULT_BOT_FACE_STYLE,
  normalizeBotSilhouette,
  resolveBotColor,
  type AccessibleEyeInk,
  type BotFaceStyle,
  type BotRole,
  type BotSilhouetteId,
} from "../bot-faces";
import { toCanonicalBotRole, type HomeBotRole } from "./botRole";
import {
  DEFAULT_CREW_MODEL,
  defaultEffortForModel,
  isAuthoritativeEngineModels,
  isDefaultCrewModel,
  isLegacyDefaultBabyBoss,
  toWireProvider,
} from "./crewProfileCodec";
import { DEFAULT_CHIEF_WAKE_CEILING, continuousExecutionPolicy } from "./execution/crewExecutionPolicy";
import type {
  CrewGlobalDefaults,
  CrewRoleConfig,
  ProjectCrewProfile,
  ProjectSetupStatus,
} from "./crewProfileTypes";

export const DEFAULT_CHECKS: readonly string[] = ["npm test", "cargo test"];

export interface CrewModelOption {
  value: string;
  label: string;
  unrecognized?: boolean;
}

export const PROVIDER_MODELS: Record<string, readonly string[]> = {
  "Claude SDK": [],
  Codex: [],
  OpenCode: [],
  Antigravity: [],
  DeepSeek: [],
  "Orbyn Harness": [],
};

export const CREW_PROVIDERS: readonly string[] = Object.keys(PROVIDER_MODELS);

export function defaultModelForProvider(liveModels?: readonly ModelInfo[]): string {
  return (liveModels?.find((m) => m.is_default) ?? liveModels?.[0])?.id ?? DEFAULT_CREW_MODEL;
}

export function modelOptionsForProvider(
  _provider: string,
  currentModel?: string,
  liveModels?: readonly ModelInfo[],
): CrewModelOption[] {
  const options: CrewModelOption[] = [
    { value: DEFAULT_CREW_MODEL, label: "Provider default" },
  ];
  const seen = new Set<string>([DEFAULT_CREW_MODEL]);
  for (const m of liveModels ?? []) {
    if (!m.id || seen.has(m.id)) continue;
    seen.add(m.id);
    options.push({ value: m.id, label: m.label || m.id });
  }
  const trimmedCurrent = currentModel?.trim();
  if (
    trimmedCurrent &&
    !isDefaultCrewModel(trimmedCurrent) &&
    !seen.has(trimmedCurrent)
  ) {
    const hasLive = Boolean(liveModels && liveModels.length > 0);
    options.unshift({
      value: trimmedCurrent,
      label: hasLive ? `${trimmedCurrent} (unrecognized)` : trimmedCurrent,
      unrecognized: hasLive,
    });
  }
  return options;
}

export function modelsForProvider(
  provider: string,
  currentModel?: string,
  liveModels?: readonly ModelInfo[],
): string[] {
  return modelOptionsForProvider(provider, currentModel, liveModels).map((o) => o.value);
}

export function formatCrewModelLabel(
  model?: string | null,
  liveModels?: readonly ModelInfo[],
): string {
  if (isDefaultCrewModel(model)) return "Default";
  const trimmed = model!.trim();
  return liveModels?.find((m) => m.id === trimmed)?.label || trimmed;
}

export const DEFAULT_CREW_ROLES: readonly CrewRoleConfig[] = [
  {
    id: "chief",
    role: "chief",
    faceStyle: DEFAULT_BOT_FACE_STYLE,
    name: "Chief of Staff",
    responsibility: "Plans work, delegates tasks, summarizes results",
    provider: "Claude SDK",
    model: DEFAULT_CREW_MODEL,
    effort: "Medium",
    isolatedWorktree: false,
    enabled: true,
  },
  {
    id: "build",
    role: "build",
    faceStyle: DEFAULT_BOT_FACE_STYLE,
    name: "Builder",
    responsibility: "Edits code and runs tests in isolated worktrees",
    provider: "Codex",
    model: DEFAULT_CREW_MODEL,
    effort: "High",
    isolatedWorktree: true,
    enabled: true,
  },
  {
    id: "review",
    role: "review",
    faceStyle: DEFAULT_BOT_FACE_STYLE,
    name: "Reviewer",
    responsibility: "Audits diffs and checks before merge",
    provider: "Claude SDK",
    model: DEFAULT_CREW_MODEL,
    effort: "High",
    isolatedWorktree: false,
    enabled: true,
  },
  {
    id: "research",
    role: "research",
    faceStyle: DEFAULT_BOT_FACE_STYLE,
    name: "Researcher",
    responsibility: "Reads codebases and traces edge cases",
    provider: "OpenCode",
    model: DEFAULT_CREW_MODEL,
    effort: "Default",
    isolatedWorktree: false,
    enabled: true,
  },
];

export const cloneRoles = (roles: readonly CrewRoleConfig[]): CrewRoleConfig[] =>
  roles.map((role) => ({ ...role }));

export const DEFAULT_CREW_GLOBAL: CrewGlobalDefaults = {
  defaultThreadMode: "team",
  chiefCommsMode: "standard",
  autoSetupProjects: true,
  botAnimations: "expressive",
  defaultFaceStyle: DEFAULT_BOT_FACE_STYLE,
  maxParallelBots: 3,
  turnLimit: 40,
  worktreeCleanup: "on_archive",
  roles: cloneRoles(DEFAULT_CREW_ROLES),
};

export type EngineProbeInput = EngineStatus | string;

export function normalizeProviderName(input: EngineProbeInput): string {
  const raw = typeof input === "string" ? input : input.id || input.name;
  const key = raw.trim().toLowerCase();
  if (key.includes("claude")) return "Claude SDK";
  if (key.includes("codex")) return "Codex";
  if (key.includes("opencode")) return "OpenCode";
  if (key.includes("antigravity") || /\bagy\b/.test(key)) return "Antigravity";
  if (key.includes("gemini")) return "Gemini CLI";
  if (key.includes("deepseek") || key === "dsh") return "DeepSeek";
  if (key === "orbyn-harness" || key.includes("orbyn harness") || key === "harness") return "Orbyn Harness";
  return typeof input === "string" ? input : input.name || input.id;
}

function installedProvidersOf(installedEngines?: readonly EngineProbeInput[]): string[] {
  if (!installedEngines || installedEngines.length === 0) return [];
  const list = installedEngines
    .filter((entry) => typeof entry === "string" || entry.installed !== false)
    .map(normalizeProviderName)
    .filter(Boolean);
  return [...new Set(list)];
}

export function buildDefaultProjectProfile(
  projectId: string,
  global: CrewGlobalDefaults,
  status: ProjectSetupStatus = "unconfigured",
): ProjectCrewProfile {
  return {
    projectId,
    status,
    useGlobalDefaults: true,
    workMode: "isolated",
    maxParallelBots: Math.min(8, Math.max(1, global.maxParallelBots)),
    checks: [...DEFAULT_CHECKS],
    executionPolicy: continuousExecutionPolicy(),
    chiefWakeCeiling: DEFAULT_CHIEF_WAKE_CEILING,
    roles: cloneRoles(global.roles),
  };
}

/**
 * Purely computes a suggested ProjectCrewProfile from the current/global config
 * and detected installed engines without mutating persisted store state.
 */
export function buildProposedProfile(
  projectId: string,
  current: ProjectCrewProfile | undefined,
  global: CrewGlobalDefaults,
  installedEngines?: readonly EngineProbeInput[],
  modelsByEngine?: Record<string, EngineModels>,
): ProjectCrewProfile {
  const hasOverride = Boolean(current && !current.useGlobalDefaults);
  const baseRoles = hasOverride && current ? current.roles : global.roles;
  const base =
    current ?? buildDefaultProjectProfile(projectId, global, "proposed");
  const installed = installedProvidersOf(installedEngines);
  const roles = cloneRoles(baseRoles).map((role) => {
    const nextProvider =
      installed.length === 0 || installed.includes(role.provider)
        ? role.provider
        : installed[0]!;
    const providerChanged = nextProvider !== role.provider;
    const entry = modelsByEngine?.[toWireProvider(nextProvider)];
    const live = isAuthoritativeEngineModels(entry) ? entry.models : undefined;
    let nextModel: string;
    if (providerChanged) {
      nextModel = defaultModelForProvider(live);
    } else if (!live) {
      nextModel = isDefaultCrewModel(role.model) ? DEFAULT_CREW_MODEL : role.model;
    } else if (isDefaultCrewModel(role.model)) {
      nextModel = defaultModelForProvider(live);
    } else if (live.some((m) => m.id === role.model)) {
      nextModel = role.model;
    } else {
      const target = role.model.trim().toLowerCase();
      const matches = live.filter((m) => m.label.trim().toLowerCase() === target);
      nextModel = matches.length === 1 ? matches[0]!.id : defaultModelForProvider(live);
    }
    const nextEffort = defaultEffortForModel(nextProvider, nextModel, role.effort, entry);
    return {
      ...role,
      provider: nextProvider,
      model: nextModel,
      effort: nextEffort,
    };
  });
  return {
    ...base,
    projectId,
    status: "proposed",
    useGlobalDefaults: false,
    maxParallelBots: Math.min(8, Math.max(1, hasOverride ? base.maxParallelBots : global.maxParallelBots)),
    turnLimit: hasOverride ? base.turnLimit : global.turnLimit,
    worktreeCleanup: hasOverride ? base.worktreeCleanup : global.worktreeCleanup,
    checks: [...base.checks],
    roles,
  };
}

export function resolveEffectiveRoles(
  global: CrewGlobalDefaults,
  profile?: ProjectCrewProfile,
): readonly CrewRoleConfig[] {
  return profile && !profile.useGlobalDefaults ? profile.roles : global.roles;
}

export function resolveConfiguredFaceStyle(
  global: CrewGlobalDefaults,
  profile: ProjectCrewProfile | undefined,
  role: BotRole | string,
  botId?: string,
): BotFaceStyle {
  const roles = resolveEffectiveRoles(global, profile);
  const byId = botId ? roles.find((entry) => entry.id === botId) : undefined;
  if (byId) return byId.faceStyle;
  const canonical = toCanonicalBotRole(role as HomeBotRole | BotRole);
  const byRole = roles.find((entry) => toCanonicalBotRole(entry.role) === canonical);
  if (byRole) return byRole.faceStyle;
  return global.defaultFaceStyle;
}

export interface ConfiguredBotAvatar {
  faceStyle: BotFaceStyle;
  shape: BotSilhouetteId;
  /** Defined when rendering the organic 14-silhouette avatar; undefined when a legacy character style overrides it. */
  silhouetteShape: BotSilhouetteId | undefined;
  color: string;
  colorHex: string;
  eyeInk: AccessibleEyeInk;
  sunglasses: boolean;
}

export interface WireBotAvatarOverride {
  face_shape?: BotFaceShape | null;
  face_color?: string | null;
  face_style?: BotFaceStyle | null;
  sunglasses?: boolean | null;
  botName?: string | null;
}

export function resolveConfiguredBotAvatar(
  global: CrewGlobalDefaults,
  profile: ProjectCrewProfile | undefined,
  role: BotRole | string,
  botId?: string,
  override?: WireBotAvatarOverride,
): ConfiguredBotAvatar {
  const roles = resolveEffectiveRoles(global, profile);
  const canonical = toCanonicalBotRole(role as HomeBotRole | BotRole);
  const lowerName = override?.botName?.trim().toLowerCase();
  const entry =
    (botId ? roles.find((candidate) => candidate.id === botId) : undefined)
    ?? (lowerName ? roles.find((candidate) => candidate.name.trim().toLowerCase() === lowerName) : undefined)
    ?? roles.find((candidate) => toCanonicalBotRole(candidate.role) === canonical);

  const rawFaceStyle: BotFaceStyle = override?.face_style ?? entry?.faceStyle ?? global.defaultFaceStyle;
  const sunglasses = override?.sunglasses ?? entry?.sunglasses ?? false;
  const faceStyle: BotFaceStyle = override?.face_style == null && isLegacyDefaultBabyBoss(global.defaultFaceStyle, roles, global.defaultFaceStyleExplicit) ? DEFAULT_BOT_FACE_STYLE : rawFaceStyle;
  const wireColor = override?.face_color?.trim() || undefined;
  const rawShape = override?.face_shape ?? entry?.savedFace?.face_shape ?? undefined;
  const rawColor = wireColor ?? entry?.savedFace?.face_color ?? undefined;
  const shape = normalizeBotSilhouette(rawShape, canonical);
  const resolvedColor = resolveBotColor(rawColor, canonical);

  return {
    faceStyle,
    shape,
    silhouetteShape: faceStyle === "mochi" ? shape : undefined,
    color: resolvedColor.id ?? resolvedColor.bg,
    colorHex: resolvedColor.bg,
    eyeInk: resolvedColor.ink,
    sunglasses,
  };
}
