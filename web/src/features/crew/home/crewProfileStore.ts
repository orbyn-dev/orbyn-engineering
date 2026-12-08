import { create } from "zustand";
import { persist, type PersistStorage, type StorageValue } from "zustand/middleware";
import type { EngineStatus } from "../../../api/types";
import type { HomeBotRole as BotRole } from "./botRole";

export type CrewThreadMode = "team" | "solo";
export type BotAnimMode = "subtle" | "expressive" | "off";
export type CrewWorkMode = "isolated" | "parallel";
export type WorktreeCleanup = "on_archive" | "on_complete" | "manual";
export type ProjectSetupStatus = "unconfigured" | "probing" | "proposed" | "ready" | "stale";

export interface CrewRoleConfig {
  id: string;
  role: BotRole;
  name: string;
  responsibility: string;
  provider: string;
  model: string;
  effort: "Low" | "Medium" | "High";
  isolatedWorktree: boolean;
  enabled: boolean;
}

export interface ProjectCrewProfile {
  projectId: string;
  status: ProjectSetupStatus;
  useGlobalDefaults: boolean;
  workMode: CrewWorkMode;
  maxParallelBots: number;
  checks: string[];
  roles: CrewRoleConfig[];
}

export interface CrewGlobalDefaults {
  defaultThreadMode: CrewThreadMode;
  autoSetupProjects: boolean;
  botAnimations: BotAnimMode;
  maxParallelBots: number;
  turnLimit: number;
  worktreeCleanup: WorktreeCleanup;
  roles: CrewRoleConfig[];
}

export const CREW_PROFILES_STORAGE_KEY = "orbyn.crew.profiles.v1";

export const DEFAULT_CHECKS: readonly string[] = ["npm test", "cargo test"];

export const PROVIDER_MODELS: Record<string, readonly string[]> = {
  "Claude SDK": ["Sonnet 4.6", "Opus 4.6", "Haiku 4.5"],
  Codex: ["GPT-5.4", "GPT-5.3 Codex", "o3"],
  OpenCode: ["Gemini 2.5", "DeepSeek V4", "Qwen 3"],
  "Gemini CLI": ["Gemini 2.5 Pro", "Gemini 2.5 Flash"],
};

export const CREW_PROVIDERS: readonly string[] = Object.keys(PROVIDER_MODELS);

export function modelsForProvider(provider: string, currentModel?: string): string[] {
  const known = [...(PROVIDER_MODELS[provider] ?? [])];
  if (currentModel && !known.includes(currentModel)) known.unshift(currentModel);
  return known.length > 0 ? known : [currentModel || "Default"];
}

export const DEFAULT_CREW_ROLES: readonly CrewRoleConfig[] = [
  {
    id: "chief",
    role: "chief",
    name: "Chief of Staff",
    responsibility: "Plans work, delegates tasks, summarizes results",
    provider: "Claude SDK",
    model: "Sonnet 4.6",
    effort: "Medium",
    isolatedWorktree: false,
    enabled: true,
  },
  {
    id: "build",
    role: "build",
    name: "Builder",
    responsibility: "Edits code and runs tests in isolated worktrees",
    provider: "Codex",
    model: "GPT-5.4",
    effort: "High",
    isolatedWorktree: true,
    enabled: true,
  },
  {
    id: "review",
    role: "review",
    name: "Reviewer",
    responsibility: "Audits diffs and checks before merge",
    provider: "Claude SDK",
    model: "Opus 4.6",
    effort: "High",
    isolatedWorktree: false,
    enabled: true,
  },
  {
    id: "research",
    role: "research",
    name: "Researcher",
    responsibility: "Reads codebases and traces edge cases",
    provider: "OpenCode",
    model: "Gemini 2.5",
    effort: "Low",
    isolatedWorktree: false,
    enabled: true,
  },
];

const cloneRoles = (roles: readonly CrewRoleConfig[]): CrewRoleConfig[] =>
  roles.map((role) => ({ ...role }));

export const DEFAULT_CREW_GLOBAL: CrewGlobalDefaults = {
  defaultThreadMode: "team",
  autoSetupProjects: true,
  botAnimations: "subtle",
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
  if (key.includes("gemini")) return "Gemini CLI";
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
): ProjectCrewProfile {
  const baseRoles =
    current && !current.useGlobalDefaults ? current.roles : global.roles;
  const base =
    current ?? buildDefaultProjectProfile(projectId, global, "proposed");
  const installed = installedProvidersOf(installedEngines);
  const roles = cloneRoles(baseRoles).map((role) => {
    if (installed.length === 0 || installed.includes(role.provider)) return role;
    const fallbackProvider = installed[0]!;
    const fallbackModel = modelsForProvider(fallbackProvider)[0] ?? role.model;
    return {
      ...role,
      provider: fallbackProvider,
      model: fallbackModel,
    };
  });
  return {
    ...base,
    projectId,
    status: "proposed",
    useGlobalDefaults: false,
    maxParallelBots: Math.min(8, Math.max(1, base.maxParallelBots)),
    checks: [...base.checks],
    roles,
  };
}

const VALID_ROLES = new Set<BotRole>(["chief", "build", "review", "research"]);
const VALID_EFFORTS = new Set<CrewRoleConfig["effort"]>(["Low", "Medium", "High"]);
const VALID_THREAD_MODES = new Set<CrewThreadMode>(["team", "solo"]);
const VALID_ANIM_MODES = new Set<BotAnimMode>(["subtle", "expressive", "off"]);
const VALID_WORK_MODES = new Set<CrewWorkMode>(["isolated", "parallel"]);
const VALID_CLEANUP_MODES = new Set<WorktreeCleanup>(["on_archive", "on_complete", "manual"]);
const VALID_STATUSES = new Set<ProjectSetupStatus>(["unconfigured", "probing", "proposed", "ready", "stale"]);

const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value);

function sanitizeRole(raw: unknown): CrewRoleConfig | null {
  if (!isRecord(raw)) return null;
  if (typeof raw.id !== "string" || !raw.id) return null;
  if (typeof raw.role !== "string" || !VALID_ROLES.has(raw.role as BotRole)) return null;
  const provider = typeof raw.provider === "string" && raw.provider ? raw.provider : "Claude SDK";
  const model = typeof raw.model === "string" && raw.model ? raw.model : (modelsForProvider(provider)[0] ?? "Sonnet 4.6");
  return {
    id: raw.id,
    role: raw.role as BotRole,
    name: typeof raw.name === "string" && raw.name ? raw.name : raw.role,
    responsibility: typeof raw.responsibility === "string" ? raw.responsibility : "",
    provider,
    model,
    effort: typeof raw.effort === "string" && VALID_EFFORTS.has(raw.effort as CrewRoleConfig["effort"])
      ? (raw.effort as CrewRoleConfig["effort"])
      : "Medium",
    isolatedWorktree: typeof raw.isolatedWorktree === "boolean" ? raw.isolatedWorktree : raw.role === "build",
    enabled: typeof raw.enabled === "boolean" ? raw.enabled : true,
  };
}

function sanitizeRoles(raw: unknown, fallback: readonly CrewRoleConfig[]): CrewRoleConfig[] {
  if (!Array.isArray(raw)) return cloneRoles(fallback);
  const valid = raw.map(sanitizeRole).filter((role): role is CrewRoleConfig => role !== null);
  return valid.length > 0 ? valid : cloneRoles(fallback);
}

function clampParallel(raw: unknown, fallback: number): number {
  return typeof raw === "number" && Number.isFinite(raw)
    ? Math.min(8, Math.max(1, Math.round(raw)))
    : fallback;
}

function sanitizeGlobal(raw: unknown, fallback: CrewGlobalDefaults): CrewGlobalDefaults {
  if (!isRecord(raw)) {
    return { ...fallback, roles: cloneRoles(fallback.roles) };
  }
  return {
    defaultThreadMode:
      typeof raw.defaultThreadMode === "string" && VALID_THREAD_MODES.has(raw.defaultThreadMode as CrewThreadMode)
        ? (raw.defaultThreadMode as CrewThreadMode)
        : fallback.defaultThreadMode,
    autoSetupProjects: typeof raw.autoSetupProjects === "boolean" ? raw.autoSetupProjects : fallback.autoSetupProjects,
    botAnimations:
      typeof raw.botAnimations === "string" && VALID_ANIM_MODES.has(raw.botAnimations as BotAnimMode)
        ? (raw.botAnimations as BotAnimMode)
        : fallback.botAnimations,
    maxParallelBots: clampParallel(raw.maxParallelBots, fallback.maxParallelBots),
    turnLimit:
      typeof raw.turnLimit === "number" && Number.isFinite(raw.turnLimit) && raw.turnLimit > 0
        ? Math.round(raw.turnLimit)
        : fallback.turnLimit,
    worktreeCleanup:
      typeof raw.worktreeCleanup === "string" && VALID_CLEANUP_MODES.has(raw.worktreeCleanup as WorktreeCleanup)
        ? (raw.worktreeCleanup as WorktreeCleanup)
        : fallback.worktreeCleanup,
    roles: sanitizeRoles(raw.roles, fallback.roles),
  };
}

function sanitizeProjectProfile(
  projectId: string,
  raw: unknown,
  global: CrewGlobalDefaults,
): ProjectCrewProfile | null {
  if (!isRecord(raw)) return null;
  const checks = Array.isArray(raw.checks)
    ? raw.checks.filter((item): item is string => typeof item === "string" && item.trim().length > 0)
    : [...DEFAULT_CHECKS];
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
    roles: sanitizeRoles(raw.roles, global.roles),
  };
}

function sanitizeProjects(
  raw: unknown,
  global: CrewGlobalDefaults,
): Record<string, ProjectCrewProfile> {
  if (!isRecord(raw)) return {};
  const result: Record<string, ProjectCrewProfile> = {};
  for (const [key, value] of Object.entries(raw)) {
    if (key === "__proto__" || key === "constructor" || key === "prototype") continue;
    const clean = sanitizeProjectProfile(key, value, global);
    if (clean) result[key] = clean;
  }
  return result;
}

type PersistedCrewProfiles = {
  global: CrewGlobalDefaults;
  projects: Record<string, ProjectCrewProfile>;
};

const safeStorage: PersistStorage<PersistedCrewProfiles> = {
  getItem(name) {
    try {
      const raw = window.localStorage.getItem(name);
      if (!raw) return null;
      const parsed: unknown = JSON.parse(raw);
      if (!isRecord(parsed) || !("state" in parsed)) return null;
      return parsed as StorageValue<PersistedCrewProfiles>;
    } catch {
      return null;
    }
  },
  setItem(name, value) {
    try {
      window.localStorage.setItem(name, JSON.stringify(value));
    } catch {
      // Storage disabled or quota exceeded; keep in-memory state.
    }
  },
  removeItem(name) {
    try {
      window.localStorage.removeItem(name);
    } catch {
      // Storage disabled.
    }
  },
};

export interface CrewProfileStoreState {
  global: CrewGlobalDefaults;
  projects: Record<string, ProjectCrewProfile>;
  setGlobal(patch: Partial<CrewGlobalDefaults>): void;
  updateGlobalRole(id: string, patch: Partial<CrewRoleConfig>): void;
  addGlobalRole(): void;
  removeGlobalRole(id: string): void;
  getProjectProfile(projectId: string): ProjectCrewProfile;
  saveProjectProfile(projectId: string, profile: Partial<ProjectCrewProfile>): void;
  resetProjectToDefaults(projectId: string): void;
  probeProject(projectId: string, installedEngines?: readonly EngineProbeInput[]): ProjectCrewProfile;
}

const ROLE_CYCLE: readonly BotRole[] = ["build", "review", "research", "chief"];

export const useCrewProfiles = create<CrewProfileStoreState>()(
  persist(
    (set, get) => ({
      global: {
        ...DEFAULT_CREW_GLOBAL,
        roles: cloneRoles(DEFAULT_CREW_GLOBAL.roles),
      },
      projects: {},

      setGlobal(patch) {
        set((state) => ({
          global: {
            ...state.global,
            ...patch,
            ...(patch.roles ? { roles: cloneRoles(patch.roles) } : {}),
          },
        }));
      },

      updateGlobalRole(id, patch) {
        set((state) => ({
          global: {
            ...state.global,
            roles: state.global.roles.map((role) =>
              role.id === id ? { ...role, ...patch } : role,
            ),
          },
        }));
      },

      addGlobalRole() {
        set((state) => {
          const existing = state.global.roles;
          const index = existing.length + 1;
          const botRole = ROLE_CYCLE[(index - 1) % ROLE_CYCLE.length] ?? "build";
          const next: CrewRoleConfig = {
            id: `role-${Date.now()}-${index}`,
            role: botRole,
            name: `Specialist ${index}`,
            responsibility: "Handles focused project tasks",
            provider: "Claude SDK",
            model: "Sonnet 4.6",
            effort: "Medium",
            isolatedWorktree: botRole === "build",
            enabled: true,
          };
          return {
            global: {
              ...state.global,
              roles: [...existing, next],
            },
          };
        });
      },

      removeGlobalRole(id) {
        set((state) => ({
          global: {
            ...state.global,
            roles: state.global.roles.filter((role) => role.id !== id),
          },
        }));
      },

      getProjectProfile(projectId) {
        const state = get();
        const stored = state.projects[projectId];
        if (stored) return stored;
        return buildDefaultProjectProfile(projectId, state.global, "unconfigured");
      },

      saveProjectProfile(projectId, profile) {
        set((state) => {
          const base =
            state.projects[projectId] ??
            buildDefaultProjectProfile(projectId, state.global, "ready");
          const next: ProjectCrewProfile = {
            ...base,
            ...profile,
            projectId,
            status: profile.status ?? "ready",
            maxParallelBots: Math.min(
              8,
              Math.max(1, profile.maxParallelBots ?? base.maxParallelBots),
            ),
            checks: [...(profile.checks ?? base.checks)],
            roles: cloneRoles(profile.roles ?? base.roles),
          };
          return {
            projects: {
              ...state.projects,
              [projectId]: next,
            },
          };
        });
      },

      resetProjectToDefaults(projectId) {
        set((state) => ({
          projects: {
            ...state.projects,
            [projectId]: buildDefaultProjectProfile(projectId, state.global, "unconfigured"),
          },
        }));
      },

      probeProject(projectId, installedEngines) {
        const state = get();
        const proposed = buildProposedProfile(
          projectId,
          state.projects[projectId],
          state.global,
          installedEngines,
        );
        set((current) => ({
          projects: {
            ...current.projects,
            [projectId]: proposed,
          },
        }));
        return proposed;
      },
    }),
    {
      name: CREW_PROFILES_STORAGE_KEY,
      storage: safeStorage,
      partialize: (state) => ({
        global: state.global,
        projects: state.projects,
      }),
      merge(persisted, current) {
        if (!isRecord(persisted)) return current;
        const global = sanitizeGlobal(persisted.global, current.global);
        const projects = sanitizeProjects(persisted.projects, global);
        return {
          ...current,
          global,
          projects,
        };
      },
    },
  ),
);
