import { create } from "zustand";
import { persist, type PersistStorage, type StorageValue } from "zustand/middleware";
import type { EngineStatus } from "../../../api/types";
import type { HomeBotRole as BotRole } from "./botRole";
import {
  getCrewSettings,
  getProjectCrewProfile,
  probeProjectCrewProfile,
  putCrewSettings,
  putProjectCrewProfile,
} from "./crewChannelApi";
import {
  fromWireGlobalSettings,
  fromWireProjectProfile,
  toWireGlobalSettings,
  toWireProjectProfile,
} from "./crewProfileCodec";
import { isRecord, sanitizeGlobal, sanitizeProjects } from "./crewProfileSanitize";
import type {
  BotAnimMode,
  CrewGlobalDefaults,
  CrewRoleConfig,
  CrewThreadMode,
  CrewWorkMode,
  ProjectCrewProfile,
  ProjectSetupStatus,
  WorktreeCleanup,
} from "./crewProfileTypes";

export type {
  BotAnimMode,
  CrewGlobalDefaults,
  CrewRoleConfig,
  CrewThreadMode,
  CrewWorkMode,
  ProjectCrewProfile,
  ProjectSetupStatus,
  WorktreeCleanup,
};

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
  hydrateGlobal(signal?: AbortSignal): Promise<void>;
  hydrateProject(projectId: string, signal?: AbortSignal): Promise<ProjectCrewProfile>;
  setGlobal(patch: Partial<CrewGlobalDefaults>): void;
  updateGlobalRole(id: string, patch: Partial<CrewRoleConfig>): void;
  addGlobalRole(): void;
  removeGlobalRole(id: string): void;
  getProjectProfile(projectId: string): ProjectCrewProfile;
  saveProjectProfile(projectId: string, profile: Partial<ProjectCrewProfile>): void;
  applySetupGate(projectId: string, staleReasons: readonly string[]): void;
  resetProjectToDefaults(projectId: string): void;
  probeProject(projectId: string, installedEngines?: readonly EngineProbeInput[]): ProjectCrewProfile;
}

const ROLE_CYCLE: readonly BotRole[] = ["build", "review", "research", "chief"];

let globalSeq = 0;
const projectSeq = new Map<string, number>();

const nextProjectSeq = (projectId: string): number => {
  const seq = (projectSeq.get(projectId) ?? 0) + 1;
  projectSeq.set(projectId, seq);
  return seq;
};

const isLatestProjectSeq = (projectId: string, seq: number): boolean =>
  projectSeq.get(projectId) === seq;

function syncGlobal(
  next: CrewGlobalDefaults,
  reconcile: (wire: CrewGlobalDefaults) => void,
): void {
  const seq = ++globalSeq;
  void putCrewSettings(toWireGlobalSettings(next))
    .then((wire) => {
      if (seq === globalSeq) reconcile(fromWireGlobalSettings(wire, next));
    })
    .catch(() => undefined);
}

function syncProject(
  profile: ProjectCrewProfile,
  global: CrewGlobalDefaults,
  reconcile: (next: ProjectCrewProfile) => void,
): void {
  const seq = nextProjectSeq(profile.projectId);
  void putProjectCrewProfile(profile.projectId, toWireProjectProfile(profile, global))
    .then((wire) => {
      if (isLatestProjectSeq(profile.projectId, seq)) {
        reconcile(fromWireProjectProfile(wire, global, profile));
      }
    })
    .catch(() => undefined);
}

export const useCrewProfiles = create<CrewProfileStoreState>()(
  persist(
    (set, get) => ({
      global: {
        ...DEFAULT_CREW_GLOBAL,
        roles: cloneRoles(DEFAULT_CREW_GLOBAL.roles),
      },
      projects: {},

      async hydrateGlobal(signal) {
        const seq = ++globalSeq;
        try {
          const wire = await getCrewSettings(signal);
          if (signal?.aborted || seq !== globalSeq) return;
          set((state) => ({ global: fromWireGlobalSettings(wire, state.global) }));
        } catch {
          // Offline or isolated test environment; keep persisted local defaults.
        }
      },

      async hydrateProject(projectId, signal) {
        const seq = nextProjectSeq(projectId);
        try {
          const wire = await getProjectCrewProfile(projectId, signal);
          if (signal?.aborted || !isLatestProjectSeq(projectId, seq)) {
            return get().getProjectProfile(projectId);
          }
          const next = fromWireProjectProfile(wire, get().global, get().projects[projectId]);
          set((state) => ({
            projects: { ...state.projects, [projectId]: next },
          }));
          return next;
        } catch {
          return get().getProjectProfile(projectId);
        }
      },

      setGlobal(patch) {
        let nextGlobal: CrewGlobalDefaults | null = null;
        set((state) => {
          nextGlobal = {
            ...state.global,
            ...patch,
            ...(patch.roles ? { roles: cloneRoles(patch.roles) } : {}),
          };
          return { global: nextGlobal };
        });
        if (nextGlobal) syncGlobal(nextGlobal, (reconciled) => set({ global: reconciled }));
      },

      updateGlobalRole(id, patch) {
        let nextGlobal: CrewGlobalDefaults | null = null;
        set((state) => {
          nextGlobal = {
            ...state.global,
            roles: state.global.roles.map((role) =>
              role.id === id ? { ...role, ...patch } : role,
            ),
          };
          return { global: nextGlobal };
        });
        if (nextGlobal) syncGlobal(nextGlobal, (reconciled) => set({ global: reconciled }));
      },

      addGlobalRole() {
        let nextGlobal: CrewGlobalDefaults | null = null;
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
          nextGlobal = { ...state.global, roles: [...existing, next] };
          return { global: nextGlobal };
        });
        if (nextGlobal) syncGlobal(nextGlobal, (reconciled) => set({ global: reconciled }));
      },

      removeGlobalRole(id) {
        let nextGlobal: CrewGlobalDefaults | null = null;
        set((state) => {
          nextGlobal = {
            ...state.global,
            roles: state.global.roles.filter((role) => role.id !== id),
          };
          return { global: nextGlobal };
        });
        if (nextGlobal) syncGlobal(nextGlobal, (reconciled) => set({ global: reconciled }));
      },

      getProjectProfile(projectId) {
        const state = get();
        const stored = state.projects[projectId];
        if (stored) return stored;
        return buildDefaultProjectProfile(projectId, state.global, "unconfigured");
      },

      saveProjectProfile(projectId, profile) {
        let saved: ProjectCrewProfile | null = null;
        set((state) => {
          const base =
            state.projects[projectId] ??
            buildDefaultProjectProfile(projectId, state.global, "ready");
          saved = {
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
            projects: { ...state.projects, [projectId]: saved },
          };
        });
        if (saved) {
          syncProject(saved, get().global, (reconciled) =>
            set((state) => ({
              projects: { ...state.projects, [projectId]: reconciled },
            })),
          );
        }
      },

      applySetupGate(projectId, staleReasons) {
        set((state) => {
          const base =
            state.projects[projectId] ??
            buildDefaultProjectProfile(projectId, state.global, "unconfigured");
          const status: ProjectSetupStatus =
            staleReasons.length > 0 ? "stale" : base.status === "stale" ? "stale" : "unconfigured";
          return {
            projects: {
              ...state.projects,
              [projectId]: { ...base, status, staleReasons: [...staleReasons] },
            },
          };
        });
      },

      resetProjectToDefaults(projectId) {
        nextProjectSeq(projectId);
        // Region A forbids PUT transitions back to `unconfigured` (409); reset local state cleanly.
        set((state) => ({
          projects: {
            ...state.projects,
            [projectId]: buildDefaultProjectProfile(projectId, state.global, "unconfigured"),
          },
        }));
      },

      probeProject(projectId, installedEngines) {
        const state = get();
        const seq = nextProjectSeq(projectId);
        const proposed = buildProposedProfile(
          projectId,
          state.projects[projectId],
          state.global,
          installedEngines,
        );
        set((current) => ({
          projects: { ...current.projects, [projectId]: proposed },
        }));
        void probeProjectCrewProfile(projectId)
          .then((proposal) => {
            if (!isLatestProjectSeq(projectId, seq)) return;
            const latest = get();
            if (latest.projects[projectId]?.status === "ready") return;
            const hydrated = fromWireProjectProfile(proposal.profile, latest.global, latest.projects[projectId]);
            set((current) => ({
              projects: { ...current.projects, [projectId]: hydrated },
            }));
          })
          .catch(() => undefined);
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
        const defaultModelFor = (provider: string) => modelsForProvider(provider)[0] ?? "Sonnet 4.6";
        const global = sanitizeGlobal(persisted.global, current.global, defaultModelFor);
        const projects = sanitizeProjects(persisted.projects, global, DEFAULT_CHECKS, defaultModelFor);
        return {
          ...current,
          global,
          projects,
        };
      },
    },
  ),
);
