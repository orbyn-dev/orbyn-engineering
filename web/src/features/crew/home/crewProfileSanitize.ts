import { DEFAULT_BOT_FACE_STYLE, isBotFaceShape, isBotFaceStyle } from "../bot-faces";
import { isWriterBotRole, type HomeBotRole as BotRole } from "./botRole";
import { effortFromModelOptionId, isLegacyDefaultBabyBoss } from "./crewProfileCodec";
import { sanitizeChiefWakeCeiling, sanitizeExecutionPolicy } from "./execution/crewExecutionPolicy";
import type {
  BotAnimMode,
  ChiefCommsMode,
  CrewGlobalDefaults,
  CrewRoleConfig,
  CrewThreadMode,
  CrewWorkMode,
  ProjectCrewProfile,
  ProjectSetupStatus,
  WorktreeCleanup,
} from "./crewProfileTypes";

const VALID_ROLES = new Set<BotRole>([
  "chief",
  "build",
  "design",
  "review",
  "qa",
  "research",
  "custom",
]);
const VALID_THREAD_MODES = new Set<CrewThreadMode>(["team", "solo"]);
const VALID_CHIEF_COMMS_MODES = new Set<ChiefCommsMode>(["standard", "tool_only"]);
const VALID_ANIM_MODES = new Set<BotAnimMode>(["subtle", "expressive", "off"]);
const VALID_WORK_MODES = new Set<CrewWorkMode>(["isolated", "parallel"]);
const VALID_CLEANUP_MODES = new Set<WorktreeCleanup>(["on_archive", "on_complete", "manual"]);
const VALID_STATUSES = new Set<ProjectSetupStatus>(["unconfigured", "probing", "proposed", "ready", "stale"]);

export const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value);

const cloneRoles = (roles: readonly CrewRoleConfig[]): CrewRoleConfig[] =>
  roles.map((role) => ({ ...role }));

function clampParallel(raw: unknown, fallback: number): number {
  return typeof raw === "number" && Number.isFinite(raw)
    ? Math.min(8, Math.max(1, Math.round(raw)))
    : fallback;
}

function savedFace(raw: unknown): CrewRoleConfig["savedFace"] {
  if (!isRecord(raw) || typeof raw.face_color !== "string") return undefined;
  const shape = raw.face_shape;
  return isBotFaceShape(shape) ? { face_shape: shape, face_color: raw.face_color } : undefined;
}

function sanitizeRole(
  raw: unknown,
  defaultModelFor: (provider: string) => string,
  fallbackFaceStyle = DEFAULT_BOT_FACE_STYLE,
): CrewRoleConfig | null {
  if (!isRecord(raw)) return null;
  if (typeof raw.id !== "string" || !raw.id) return null;
  if (typeof raw.role !== "string" || !VALID_ROLES.has(raw.role as BotRole)) return null;
  const provider = typeof raw.provider === "string" && raw.provider ? raw.provider : "Claude SDK";
  const model = typeof raw.model === "string" && raw.model ? raw.model : defaultModelFor(provider);
  return {
    id: raw.id,
    savedFace: savedFace(raw.savedFace),
    ...(typeof raw.sunglasses === "boolean" ? { sunglasses: raw.sunglasses } : {}),
    ...(typeof raw.skillProfile === "string" ? { skillProfile: raw.skillProfile } : {}),
    role: raw.role as BotRole,
    faceStyle: isBotFaceStyle(raw.faceStyle) ? raw.faceStyle : fallbackFaceStyle,
    name: typeof raw.name === "string" && raw.name ? raw.name : raw.role,
    responsibility: typeof raw.responsibility === "string" ? raw.responsibility : "",
    provider,
    model,
    effort:
      typeof raw.effort === "string"
        ? (effortFromModelOptionId(raw.effort) ?? "Default")
        : "Default",
    isolatedWorktree:
      typeof raw.isolatedWorktree === "boolean"
        ? raw.isolatedWorktree
        : isWriterBotRole(raw.role as BotRole),
    enabled: typeof raw.enabled === "boolean" ? raw.enabled : true,
  };
}

function sanitizeRoles(
  raw: unknown,
  fallback: readonly CrewRoleConfig[],
  defaultModelFor: (provider: string) => string,
  fallbackFaceStyle = DEFAULT_BOT_FACE_STYLE,
): CrewRoleConfig[] {
  if (!Array.isArray(raw)) return cloneRoles(fallback);
  const valid = raw
    .map((entry) => sanitizeRole(entry, defaultModelFor, fallbackFaceStyle))
    .filter((role): role is CrewRoleConfig => role !== null);
  return valid.length > 0 ? valid : cloneRoles(fallback);
}

export function sanitizeGlobal(
  raw: unknown,
  fallback: CrewGlobalDefaults,
  defaultModelFor: (provider: string) => string,
): CrewGlobalDefaults {
  if (!isRecord(raw)) {
    return { ...fallback, roles: cloneRoles(fallback.roles) };
  }
  const parsedDefaultFaceStyle = isBotFaceStyle(raw.defaultFaceStyle)
    ? raw.defaultFaceStyle
    : fallback.defaultFaceStyle;
  const faceStyleExplicit = raw.defaultFaceStyleExplicit === true;
  const parsedRoles = sanitizeRoles(raw.roles, fallback.roles, defaultModelFor, parsedDefaultFaceStyle);
  const legacy = isLegacyDefaultBabyBoss(parsedDefaultFaceStyle, parsedRoles, faceStyleExplicit);
  const roles = legacy ? parsedRoles.map((r) => ({ ...r, faceStyle: DEFAULT_BOT_FACE_STYLE })) : parsedRoles;
  return {
    defaultThreadMode:
      typeof raw.defaultThreadMode === "string" && VALID_THREAD_MODES.has(raw.defaultThreadMode as CrewThreadMode)
        ? (raw.defaultThreadMode as CrewThreadMode)
        : fallback.defaultThreadMode,
    chiefCommsMode:
      typeof raw.chiefCommsMode === "string" && VALID_CHIEF_COMMS_MODES.has(raw.chiefCommsMode as ChiefCommsMode)
        ? (raw.chiefCommsMode as ChiefCommsMode)
        : fallback.chiefCommsMode,
    autoSetupProjects: typeof raw.autoSetupProjects === "boolean" ? raw.autoSetupProjects : fallback.autoSetupProjects,
    botAnimations:
      typeof raw.botAnimations === "string" && VALID_ANIM_MODES.has(raw.botAnimations as BotAnimMode)
        ? (raw.botAnimations as BotAnimMode)
        : fallback.botAnimations,
    defaultFaceStyle: legacy ? DEFAULT_BOT_FACE_STYLE : parsedDefaultFaceStyle,
    ...(faceStyleExplicit ? { defaultFaceStyleExplicit: true } : {}),
    maxParallelBots: clampParallel(raw.maxParallelBots, fallback.maxParallelBots),
    turnLimit:
      typeof raw.turnLimit === "number" && Number.isFinite(raw.turnLimit) && raw.turnLimit > 0
        ? Math.max(1, Math.round(raw.turnLimit))
        : fallback.turnLimit,
    worktreeCleanup:
      typeof raw.worktreeCleanup === "string" && VALID_CLEANUP_MODES.has(raw.worktreeCleanup as WorktreeCleanup)
        ? (raw.worktreeCleanup as WorktreeCleanup)
        : fallback.worktreeCleanup,
    roles,
  };
}

function sanitizeProjectProfile(
  projectId: string,
  raw: unknown,
  global: CrewGlobalDefaults,
  defaultChecks: readonly string[],
  defaultModelFor: (provider: string) => string,
): ProjectCrewProfile | null {
  if (!isRecord(raw)) return null;
  const checks = Array.isArray(raw.checks)
    ? raw.checks.filter((item): item is string => typeof item === "string" && item.trim().length > 0)
    : [...defaultChecks];
  const staleReasons = Array.isArray(raw.staleReasons)
    ? raw.staleReasons.filter((item): item is string => typeof item === "string" && item.trim().length > 0)
    : undefined;
  const defaultThreadMode =
    typeof raw.defaultThreadMode === "string" && VALID_THREAD_MODES.has(raw.defaultThreadMode as CrewThreadMode)
      ? (raw.defaultThreadMode as CrewThreadMode)
      : raw.defaultThreadMode === null
        ? null
        : undefined;
  const chiefCommsMode =
    typeof raw.chiefCommsMode === "string" && VALID_CHIEF_COMMS_MODES.has(raw.chiefCommsMode as ChiefCommsMode)
      ? (raw.chiefCommsMode as ChiefCommsMode)
      : raw.chiefCommsMode === null
        ? null
        : undefined;
  const turnLimit =
    typeof raw.turnLimit === "number" && Number.isFinite(raw.turnLimit) && raw.turnLimit > 0
      ? Math.max(1, Math.round(raw.turnLimit))
      : undefined;
  const worktreeCleanup =
    typeof raw.worktreeCleanup === "string" &&
    VALID_CLEANUP_MODES.has(raw.worktreeCleanup as WorktreeCleanup)
      ? (raw.worktreeCleanup as WorktreeCleanup)
      : undefined;
  const executionPolicy = sanitizeExecutionPolicy(raw.executionPolicy);
  const chiefWakeCeiling = sanitizeChiefWakeCeiling(raw.chiefWakeCeiling);
  return {
    projectId: typeof raw.projectId === "string" && raw.projectId ? raw.projectId : projectId,
    status:
      typeof raw.status === "string" && VALID_STATUSES.has(raw.status as ProjectSetupStatus)
        ? (raw.status as ProjectSetupStatus)
        : "unconfigured",
    useGlobalDefaults: typeof raw.useGlobalDefaults === "boolean" ? raw.useGlobalDefaults : true,
    workMode:
      typeof raw.workMode === "string" && VALID_WORK_MODES.has(raw.workMode as CrewWorkMode)
        ? (raw.workMode as CrewWorkMode)
        : "isolated",
    maxParallelBots: clampParallel(raw.maxParallelBots, global.maxParallelBots),
    checks,
    ...(Array.isArray(raw.detectedStack) ? { detectedStack: raw.detectedStack.filter((entry): entry is string => typeof entry === "string") } : {}),
    roles: sanitizeRoles(raw.roles, global.roles, defaultModelFor),
    ...(staleReasons ? { staleReasons } : {}),
    ...(defaultThreadMode !== undefined ? { defaultThreadMode } : {}),
    ...(chiefCommsMode !== undefined ? { chiefCommsMode } : {}),
    ...(turnLimit !== undefined ? { turnLimit } : {}),
    ...(executionPolicy ? { executionPolicy } : {}),
    ...(chiefWakeCeiling !== undefined ? { chiefWakeCeiling } : {}),
    ...(worktreeCleanup !== undefined ? { worktreeCleanup } : {}),
  };
}

export function sanitizeProjects(
  raw: unknown,
  global: CrewGlobalDefaults,
  defaultChecks: readonly string[],
  defaultModelFor: (provider: string) => string,
): Record<string, ProjectCrewProfile> {
  if (!isRecord(raw)) return {};
  const result: Record<string, ProjectCrewProfile> = {};
  for (const [key, value] of Object.entries(raw)) {
    if (key === "__proto__" || key === "constructor" || key === "prototype") continue;
    const clean = sanitizeProjectProfile(key, value, global, defaultChecks, defaultModelFor);
    if (clean) result[key] = clean;
  }
  return result;
}
