import { create } from "zustand";
import { persist, type PersistStorage, type StorageValue } from "zustand/middleware";
import { ApiFailure } from "../../../api/client";
import type { EngineModels } from "../../../api/types";
import { useUi } from "../../../product/state/ui";
import type { HomeBotRole as BotRole } from "./botRole";
import {
  getCrewSettings,
  getProjectCrewProfile,
  probeProjectCrewProfile,
  putCrewSettings,
  putProjectCrewProfile,
} from "./crewChannelApi";
import {
  DEFAULT_CREW_MODEL,
  defaultEffortForModel,
  effortOptionsForModel,
  fromWireGlobalSettings,
  fromWireProjectProfile,
  isAuthoritativeEngineModels,
  isDefaultCrewModel,
  toWireGlobalSettings,
  toWireProjectProfile,
  type CrewEffortOption,
} from "./crewProfileCodec";
import {
  CREW_PROVIDERS,
  DEFAULT_CHECKS,
  DEFAULT_CREW_GLOBAL,
  DEFAULT_CREW_ROLES,
  PROVIDER_MODELS,
  buildDefaultProjectProfile,
  buildProposedProfile,
  cloneRoles,
  defaultModelForProvider,
  formatCrewModelLabel,
  modelOptionsForProvider,
  modelsForProvider,
  normalizeProviderName,
  type CrewModelOption,
  type EngineProbeInput,
} from "./crewProfileModel";
import { isRecord, sanitizeGlobal, sanitizeProjects } from "./crewProfileSanitize";
import type {
  BotAnimMode,
  CrewEffort,
  CrewGlobalDefaults,
  CrewRoleConfig,
  CrewThreadMode,
  CrewWorkMode,
  ProjectCrewProfile,
  ProjectSetupStatus,
  WorktreeCleanup,
} from "./crewProfileTypes";

export {
  CREW_PROVIDERS,
  DEFAULT_CHECKS,
  DEFAULT_CREW_GLOBAL,
  DEFAULT_CREW_MODEL,
  DEFAULT_CREW_ROLES,
  PROVIDER_MODELS,
  buildDefaultProjectProfile,
  buildProposedProfile,
  defaultEffortForModel,
  defaultModelForProvider,
  effortOptionsForModel,
  formatCrewModelLabel,
  isAuthoritativeEngineModels,
  isDefaultCrewModel,
  modelOptionsForProvider,
  modelsForProvider,
  normalizeProviderName,
  type CrewEffortOption,
  type CrewModelOption,
  type EngineProbeInput,
};

export type {
  BotAnimMode,
  CrewEffort,
  CrewGlobalDefaults,
  CrewRoleConfig,
  CrewThreadMode,
  CrewWorkMode,
  ProjectCrewProfile,
  ProjectSetupStatus,
  WorktreeCleanup,
};

export const CREW_PROFILES_STORAGE_KEY = "orbyn.crew.profiles.v1";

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
  probeProject(
    projectId: string,
    installedEngines?: readonly EngineProbeInput[],
    modelsByEngine?: Record<string, EngineModels>,
    signal?: AbortSignal,
  ): Promise<ProjectCrewProfile>;
}

const ROLE_CYCLE: readonly BotRole[] = ["build", "review", "research", "chief"];

let globalSeq = 0;
let globalWriteChain: Promise<void> = Promise.resolve();
const projectSeq = new Map<string, number>();
const projectWriteChains = new Map<string, Promise<void>>();

const nextProjectSeq = (projectId: string): number => {
  const seq = (projectSeq.get(projectId) ?? 0) + 1;
  projectSeq.set(projectId, seq);
  return seq;
};

const isLatestProjectSeq = (projectId: string, seq: number): boolean =>
  projectSeq.get(projectId) === seq;

function enqueueGlobalWrite(task: () => Promise<void>): void {
  globalWriteChain = globalWriteChain.then(task, task).catch(() => undefined);
}

function enqueueProjectWrite(projectId: string, task: () => Promise<void>): void {
  const prev = projectWriteChains.get(projectId) ?? Promise.resolve();
  const next = prev.then(task, task).catch(() => undefined);
  projectWriteChains.set(projectId, next);
  void next.finally(() => {
    if (projectWriteChains.get(projectId) === next) {
      projectWriteChains.delete(projectId);
    }
  });
}

function syncGlobal(
  next: CrewGlobalDefaults,
  reconcile: (wire: CrewGlobalDefaults) => void,
): void {
  const seq = ++globalSeq;
  const payload = toWireGlobalSettings(next);
  enqueueGlobalWrite(async () => {
    if (seq !== globalSeq) return;
    try {
      const wire = await putCrewSettings(payload);
      if (seq === globalSeq) reconcile(fromWireGlobalSettings(wire, next));
    } catch {
      // Offline or isolated test environment; keep optimistic local state.
    }
  });
}

function syncProject(
  profile: ProjectCrewProfile,
  global: CrewGlobalDefaults,
  reconcile: (next: ProjectCrewProfile) => void,
  onError?: (error: unknown, seq: number) => void,
): number {
  const seq = nextProjectSeq(profile.projectId);
  const payload = toWireProjectProfile(profile, global);
  enqueueProjectWrite(profile.projectId, async () => {
    if (!isLatestProjectSeq(profile.projectId, seq)) return;
    try {
      const wire = await putProjectCrewProfile(profile.projectId, payload);
      if (isLatestProjectSeq(profile.projectId, seq)) {
        reconcile(fromWireProjectProfile(wire, global, profile, true));
      }
    } catch (error) {
      onError?.(error, seq);
    }
  });
  return seq;
}

function syncUiBotAnimations(mode: CrewGlobalDefaults["botAnimations"]): void {
  const on = mode !== "off";
  if (useUi.getState().botAnimations !== on) useUi.getState().setPrefs({ botAnimations: on });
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
        await globalWriteChain;
        if (signal?.aborted) return;
        const seq = ++globalSeq;
        try {
          const wire = await getCrewSettings(signal);
          if (signal?.aborted || seq !== globalSeq) return;
          const next = fromWireGlobalSettings(wire, get().global);
          set({ global: next });
          syncUiBotAnimations(next.botAnimations);
        } catch {
          // Offline or isolated test environment; keep persisted local defaults.
        }
      },

      async hydrateProject(projectId, signal) {
        await (projectWriteChains.get(projectId) ?? Promise.resolve());
        if (signal?.aborted) return get().getProjectProfile(projectId);
        const seq = nextProjectSeq(projectId);
        try {
          const wire = await getProjectCrewProfile(projectId, signal);
          if (signal?.aborted || !isLatestProjectSeq(projectId, seq)) {
            return get().getProjectProfile(projectId);
          }
          const next = fromWireProjectProfile(wire, get().global, get().projects[projectId], false);
          set((state) => ({
            projects: { ...state.projects, [projectId]: next },
          }));
          return next;
        } catch {
          return get().getProjectProfile(projectId);
        }
      },

      setGlobal(patch) {
        const next: CrewGlobalDefaults = {
          ...get().global,
          ...patch,
          ...(patch.roles ? { roles: cloneRoles(patch.roles) } : {}),
        };
        set({ global: next });
        syncUiBotAnimations(next.botAnimations);
        syncGlobal(next, (reconciled) => {
          syncUiBotAnimations(reconciled.botAnimations);
          set({ global: reconciled });
        });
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
            model: DEFAULT_CREW_MODEL,
            effort: "Default",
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
            staleReasons.length > 0
              ? "stale"
              : base.status === "stale" || base.status === "proposed" || base.status === "probing"
                ? base.status
                : "unconfigured";
          return {
            projects: {
              ...state.projects,
              [projectId]: { ...base, status, staleReasons: [...staleReasons] },
            },
          };
        });
      },

      resetProjectToDefaults(projectId) {
        const state = get();
        const existing = state.projects[projectId];
        const nextStatus: ProjectSetupStatus =
          existing && existing.status !== "unconfigured" ? existing.status : "unconfigured";
        const resetProfile: ProjectCrewProfile = {
          ...buildDefaultProjectProfile(projectId, state.global, nextStatus),
          useGlobalDefaults: true,
          defaultThreadMode: null,
          staleReasons: nextStatus === "stale" ? [...(existing?.staleReasons ?? [])] : [],
        };
        set((current) => ({
          projects: { ...current.projects, [projectId]: resetProfile },
        }));
        syncProject(
          resetProfile,
          get().global,
          (reconciled) =>
            set((current) => ({
              projects: { ...current.projects, [projectId]: reconciled },
            })),
          (error, seq) => {
            if (
              resetProfile.status === "ready"
              && isLatestProjectSeq(projectId, seq)
              && error instanceof ApiFailure
              && error.status === 400
            ) {
              const staleFallback: ProjectCrewProfile = {
                ...resetProfile,
                status: "stale",
                staleReasons: error.message ? [error.message] : [],
              };
              set((current) => ({
                projects: { ...current.projects, [projectId]: staleFallback },
              }));
              syncProject(staleFallback, get().global, (reconciled) =>
                set((current) => ({
                  projects: { ...current.projects, [projectId]: reconciled },
                })),
              );
            }
          },
        );
      },

      async probeProject(projectId, installedEngines, modelsByEngine, signal) {
        const seq = nextProjectSeq(projectId);
        const before = get();
        const base =
          before.projects[projectId]
          ?? buildDefaultProjectProfile(projectId, before.global, "unconfigured");
        set((current) => ({
          projects: { ...current.projects, [projectId]: { ...base, status: "probing" } },
        }));
        try {
          const proposal = await probeProjectCrewProfile(projectId, signal);
          if (signal?.aborted || !isLatestProjectSeq(projectId, seq)) {
            return get().getProjectProfile(projectId);
          }
          const latest = get();
          if (latest.projects[projectId]?.status === "ready") {
            return latest.projects[projectId]!;
          }
          const hydrated = fromWireProjectProfile(
            proposal.profile,
            latest.global,
            latest.projects[projectId],
            false,
          );
          const checks =
            proposal.detected_checks.length > 0 ? [...proposal.detected_checks] : hydrated.checks;
          const next =
            installedEngines || modelsByEngine
              ? {
                  ...buildProposedProfile(
                    projectId,
                    { ...hydrated, useGlobalDefaults: false },
                    latest.global,
                    installedEngines,
                    modelsByEngine,
                  ),
                  status: hydrated.status,
                  staleReasons: hydrated.staleReasons,
                  checks,
                }
              : { ...hydrated, checks };
          set((current) => ({
            projects: { ...current.projects, [projectId]: next },
          }));
          return next;
        } catch {
          if (signal?.aborted || !isLatestProjectSeq(projectId, seq)) {
            return get().getProjectProfile(projectId);
          }
          const latest = get();
          const fallback = buildProposedProfile(
            projectId,
            base,
            latest.global,
            installedEngines,
            modelsByEngine,
          );
          set((current) => ({
            projects: { ...current.projects, [projectId]: fallback },
          }));
          return fallback;
        }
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
        const defaultModelFor = () => DEFAULT_CREW_MODEL;
        const global = sanitizeGlobal(persisted.global, current.global, defaultModelFor);
        const projects = sanitizeProjects(persisted.projects, global, DEFAULT_CHECKS, defaultModelFor);
        syncUiBotAnimations(global.botAnimations);
        return { ...current, global, projects };
      },
    },
  ),
);
