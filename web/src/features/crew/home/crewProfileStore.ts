import { create } from "zustand";
import { persist, type PersistStorage, type StorageValue } from "zustand/middleware";
import type { EngineModels } from "../../../api/types";
import { sameJson } from "../../../lib/useAsync";
import { useUi } from "../../../product/state/ui";
import { syncBotSunglasses } from "../bot-faces/BotFace";
import { toCanonicalBotRole, type CustomBotRole } from "./botRole";
import {
  type WireProjectCrewProfile,
  deleteProjectCrewProfile,
  getCrewSettings,
  getProjectCrewProfile,
  probeProjectCrewProfile,
  putCrewSettings,
  putProjectCrewProfile,
} from "./crewChannelApi";
import {
  DEFAULT_CREW_MODEL,
  buildCustomCrewRole,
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
  buildDefaultProjectProfile,
  buildProposedProfile,
  cloneRoles,
  defaultModelForProvider,
  formatCrewModelLabel,
  modelOptionsForProvider,
  modelsForProvider,
  normalizeProviderName,
  resolveConfiguredBotAvatar,
  resolveConfiguredFaceStyle,
  resolveEffectiveRoles,
  type ConfiguredBotAvatar,
  type CrewModelOption,
  type EngineProbeInput,
  type WireBotAvatarOverride,
} from "./crewProfileModel";
import { isRecord, sanitizeGlobal, sanitizeProjects } from "./crewProfileSanitize";
import type {
  BotAnimMode,
  BotFaceStyle,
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
  DEFAULT_CREW_GLOBAL,
  DEFAULT_CREW_MODEL,
  DEFAULT_CREW_ROLES,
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
  resolveConfiguredBotAvatar,
  resolveConfiguredFaceStyle,
  resolveEffectiveRoles,
  type ConfiguredBotAvatar,
  type CrewEffortOption,
  type CrewModelOption,
  type EngineProbeInput,
  type WireBotAvatarOverride,
};

export type {
  BotAnimMode,
  BotFaceStyle,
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

// Read-only surfaces can use cached settings offline. An editable setup draft needs a fresh read.
type ProfileRead = "allow-cache" | "require-fresh";

export interface CrewProfileStoreState {
  // Seed roles are editable before a default roster exists on the service.
  savedGlobalRoleIds: string[];
  global: CrewGlobalDefaults;
  projects: Record<string, ProjectCrewProfile>;
  hydrateGlobal(signal?: AbortSignal, read?: ProfileRead): Promise<void>;
  hydrateProject(projectId: string, signal?: AbortSignal, read?: ProfileRead): Promise<ProjectCrewProfile>;
  setGlobal(patch: Partial<CrewGlobalDefaults>): void;
  updateGlobalRole(id: string, patch: Partial<CrewRoleConfig>): void;
  addGlobalRole(
    role?: CustomBotRole,
    initial?: { faceStyle?: BotFaceStyle; savedFace?: CrewRoleConfig["savedFace"] },
  ): void;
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

type CrewSaveStatus =
  | { state: "saving" | "saved" }
  | { state: "failed"; retry(): void };

// Transient feedback is separate from the persisted profiles. A null key is the global scope.
export const useCrewProfileWrites = create<ReadonlyMap<string | null, CrewSaveStatus>>(() => new Map());

function reportWrite(project: string | null, status: CrewSaveStatus | null) {
  if (!status && !useCrewProfileWrites.getState().has(project)) return;
  const next = new Map(useCrewProfileWrites.getState());
  if (status) next.set(project, status);
  else next.delete(project);
  useCrewProfileWrites.setState(next, true);
  if (status?.state === "saved") {
    window.setTimeout(() => {
      if (useCrewProfileWrites.getState().get(project) === status) reportWrite(project, null);
    }, 2500);
  }
}

let globalSeq = 0;
let globalWriteChain: Promise<void> = Promise.resolve();
const projectSeq = new Map<string, number>();
const projectWriteChains = new Map<string, Promise<void>>();
// A read of the same confirmed setup must not transfer ownership away from its pending selection.
const setupResponses = new WeakMap<ProjectCrewProfile, WireProjectCrewProfile>();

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

export function enqueueProjectWrite(projectId: string, task: () => Promise<void>): Promise<void> {
  const prev = projectWriteChains.get(projectId) ?? Promise.resolve();
  const next = prev.then(task, task).catch(() => undefined);
  projectWriteChains.set(projectId, next);
  void next.finally(() => {
    if (projectWriteChains.get(projectId) === next) {
      projectWriteChains.delete(projectId);
    }
  });
  return next;
}

function syncGlobal(
  next: CrewGlobalDefaults,
  reconcile: (state: Pick<CrewProfileStoreState, "global" | "savedGlobalRoleIds">) => void,
): void {
  const seq = ++globalSeq;
  const payload = toWireGlobalSettings(next);
  reportWrite(null, { state: "saving" });
  enqueueGlobalWrite(async () => {
    if (seq !== globalSeq) return;
    try {
      const wire = await putCrewSettings(payload);
      if (seq !== globalSeq) return;
      const global = fromWireGlobalSettings(wire, next);
      syncUiCrewPrefs(global);
      reconcile({ global, savedGlobalRoleIds: wire.default_roster.map((bot) => bot.id) });
      reportWrite(null, { state: "saved" });
    } catch {
      if (seq === globalSeq) reportWrite(null, { state: "failed", retry: () => syncGlobal(next, reconcile) });
    }
  });
}

function syncProject(
  profile: ProjectCrewProfile,
  global: CrewGlobalDefaults,
  reconcile: (next: ProjectCrewProfile, wire: WireProjectCrewProfile) => void,
  allowRetry = true,
): Promise<void> {
  const seq = nextProjectSeq(profile.projectId);
  reportWrite(profile.projectId, { state: "saving" });
  const payload = toWireProjectProfile(profile, global);
  return enqueueProjectWrite(profile.projectId, async () => {
    if (!isLatestProjectSeq(profile.projectId, seq)) return;
    try {
      const wire = await putProjectCrewProfile(profile.projectId, payload);
      if (isLatestProjectSeq(profile.projectId, seq)) {
        reconcile(fromWireProjectProfile(wire, global, profile, true), wire);
        reportWrite(profile.projectId, { state: "saved" });
      }
    } catch {
      if (isLatestProjectSeq(profile.projectId, seq)) {
        reportWrite(profile.projectId, allowRetry ? { state: "failed", retry: () => syncProject(profile, global, reconcile) } : null);
      }
    }
  });
}

/** Setup keeps a private draft until the service accepts it. Retry from the edited form. */
export async function saveTeamSetup(profile: ProjectCrewProfile): Promise<ProjectCrewProfile | undefined> {
  let saved: ProjectCrewProfile | undefined;
  await syncProject(profile, useCrewProfiles.getState().global, (next, wire) => {
    setupResponses.set(next, wire);
    useCrewProfiles.setState((state) => ({
      projects: { ...state.projects, [profile.projectId]: next },
    }));
    saved = next;
  }, false);
  return saved;
}

/** Deletes the server's stored profile so a reset survives a reload instead of saving defaults back. */
function syncProjectDelete(
  profile: ProjectCrewProfile,
  global: CrewGlobalDefaults,
  reconcile: (next: ProjectCrewProfile) => void,
): void {
  const seq = nextProjectSeq(profile.projectId);
  reportWrite(profile.projectId, { state: "saving" });
  enqueueProjectWrite(profile.projectId, async () => {
    if (!isLatestProjectSeq(profile.projectId, seq)) return;
    try {
      const wire = await deleteProjectCrewProfile(profile.projectId);
      if (isLatestProjectSeq(profile.projectId, seq)) {
        reconcile(fromWireProjectProfile(wire, global, profile, true));
        reportWrite(profile.projectId, { state: "saved" });
      }
    } catch {
      if (isLatestProjectSeq(profile.projectId, seq)) {
        reportWrite(profile.projectId, { state: "failed", retry: () => syncProjectDelete(profile, global, reconcile) });
      }
    }
  });
}

function syncUiCrewPrefs(global: CrewGlobalDefaults): void {
  const on = global.botAnimations !== "off", ui = useUi.getState();
  if (ui.botAnimations !== on || ui.botAnimMode !== global.botAnimations || ui.botFaceStyle !== global.defaultFaceStyle) {
    ui.setPrefs({ botAnimations: on, botAnimMode: global.botAnimations, botFaceStyle: global.defaultFaceStyle });
  }
  const shades: Record<string, boolean> = {};
  for (const r of global.roles) { const s = r.sunglasses === true, c = toCanonicalBotRole(r.role); shades[r.id] = s; if (!(c in shades)) shades[c] = s; }
  syncBotSunglasses(shades);
}

export const useCrewProfiles = create<CrewProfileStoreState>()(
  persist(
    (set, get) => ({
      global: { ...DEFAULT_CREW_GLOBAL, roles: cloneRoles(DEFAULT_CREW_GLOBAL.roles) },
      savedGlobalRoleIds: [],
      projects: {},

      async hydrateGlobal(signal, read = "allow-cache") {
        const beforeWait = globalSeq;
        await globalWriteChain;
        if (signal?.aborted) return;
        if (beforeWait !== globalSeq) {
          if (read === "require-fresh") throw new Error("Crew settings changed while loading.");
          return;
        }
        const seq = ++globalSeq;
        try {
          const wire = await getCrewSettings(signal, read === "require-fresh");
          if (signal?.aborted) return;
          if (seq !== globalSeq) {
            if (read === "require-fresh") throw new Error("Crew settings changed while loading.");
            return;
          }
          // A fresh read supersedes the previous write. Never offer to replay an old
          // whole-profile edit or deletion against newly loaded settings.
          reportWrite(null, null);
          const next = fromWireGlobalSettings(wire, get().global);
          set({ global: next, savedGlobalRoleIds: wire.default_roster.map((bot) => bot.id) });
          syncUiCrewPrefs(next);
        } catch (error) {
          if (read === "require-fresh") throw error;
        }
      },

      async hydrateProject(projectId, signal, read = "allow-cache") {
        const fallback = () => {
          if (read === "require-fresh") throw new Error("Could not read the latest project profile.");
          return get().getProjectProfile(projectId);
        };
        const beforeWait = projectSeq.get(projectId);
        await (projectWriteChains.get(projectId) ?? Promise.resolve());
        if (signal?.aborted || beforeWait !== projectSeq.get(projectId)) return fallback();
        const seq = nextProjectSeq(projectId);
        const existing = get().projects[projectId];
        try {
          const wire = await getProjectCrewProfile(projectId, signal, read === "require-fresh");
          if (signal?.aborted || !isLatestProjectSeq(projectId, seq) || projectWriteChains.has(projectId)
            || get().projects[projectId] !== existing) return fallback();
          reportWrite(projectId, null);
          if (existing && sameJson(setupResponses.get(existing), wire)) return existing;
          const next = fromWireProjectProfile(wire, get().global, existing, false);
          set((state) => ({ projects: { ...state.projects, [projectId]: next } }));
          return next;
        } catch (error) {
          if (read === "require-fresh") throw error;
          return get().getProjectProfile(projectId);
        }
      },

      setGlobal(patch) {
        const prev = get().global;
        const nextFace = patch.defaultFaceStyle;
        const roles = patch.roles
          ? cloneRoles(patch.roles)
          : nextFace && nextFace !== prev.defaultFaceStyle
            ? prev.roles.map((r) => (r.faceStyle === prev.defaultFaceStyle ? { ...r, faceStyle: nextFace } : r))
            : prev.roles;
        const explicit = patch.defaultFaceStyleExplicit ?? (nextFace !== undefined ? true : prev.defaultFaceStyleExplicit);
        const next: CrewGlobalDefaults = { ...prev, ...patch, roles, ...(explicit !== undefined ? { defaultFaceStyleExplicit: explicit } : {}) };
        set({ global: next });
        syncUiCrewPrefs(next);
        syncGlobal(next, set);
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
        if (nextGlobal) { syncUiCrewPrefs(nextGlobal); syncGlobal(nextGlobal, set); }
      },

      addGlobalRole(role = "build", initial) {
        let nextGlobal: CrewGlobalDefaults | null = null;
        set((state) => {
          const existing = state.global.roles;
          const next = buildCustomCrewRole(
            role,
            existing,
            "Claude SDK",
            DEFAULT_CREW_MODEL,
            "Default",
            initial?.faceStyle ?? state.global.defaultFaceStyle,
            initial?.savedFace,
          );
          nextGlobal = { ...state.global, roles: [...existing, next] };
          return { global: nextGlobal };
        });
        if (nextGlobal) { syncUiCrewPrefs(nextGlobal); syncGlobal(nextGlobal, set); }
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
        if (nextGlobal) { syncUiCrewPrefs(nextGlobal); syncGlobal(nextGlobal, set); }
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
          chiefCommsMode: null,
          staleReasons: nextStatus === "stale" ? [...(existing?.staleReasons ?? [])] : [],
        };
        set((current) => ({
          projects: { ...current.projects, [projectId]: resetProfile },
        }));
        syncProjectDelete(
          resetProfile,
          get().global,
          (reconciled) =>
            set((current) => ({
              projects: { ...current.projects, [projectId]: reconciled },
            })),
        );
      },

      async probeProject(projectId, installedEngines, modelsByEngine, signal) {
        reportWrite(projectId, null);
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
        syncUiCrewPrefs(global);
        return { ...current, global, projects };
      },
    },
  ),
);
