import { readProjects } from "../../lib/async/readProjects";
import { forgetProjectImages, invalidateProjectImages } from "../projects/projectImages";
import { useMemo } from "react";
import { create } from "zustand";
import { ApiFailure, api } from "../../api/client";
import { asBackground } from "../../api/lanes";
import type { Approval, EngineStatus, Project, Thread, UpdateStatus, WorkspaceStatus } from "../../api/types";
import { toFailure } from "../../lib/useAsync";
import { acceptPolledThreads, beginThreadPoll, claimThread, reuseThreads, sameData, touchThread } from "./workspaceThreadMerge";
import {
  advanceSteps, appHasUpdate, engineHasUpdate, noUpdateChannel, plannedSteps, settleSteps,
  type UpdateRun, type UpdateRunStep, type UpdateStepState,
} from "./update/run";

export { advanceSteps, appHasUpdate, engineHasUpdate, noUpdateChannel, plannedSteps, settleSteps };
export type { UpdateRun, UpdateRunStep, UpdateStepState };

export interface Loadable<T> {
  data: T | null;
  error: ApiFailure | null;
  loading: boolean;
}

function settled<T>(previous: Loadable<T>, data: T): Loadable<T> {
  if (!sameData(previous.data, data)) return { data, error: null, loading: false };
  return previous.loading || previous.error ? { data: previous.data, error: null, loading: false } : previous;
}

const projectImageChanged = (previous: Project, next: Project) =>
  JSON.stringify(previous.project_icon ?? null) !== JSON.stringify(next.project_icon ?? null)
  || (previous.favicon_path ?? null) !== (next.favicon_path ?? null);

function projectRevision(project: Project): bigint | null {
  const value = project.metadata_revision;
  if (typeof value !== "string" || value.length > 19 || !/^(0|[1-9][0-9]*)$/.test(value)) return null;
  const revision = BigInt(value);
  return revision <= 9223372036854775807n ? revision : null;
}

const idle = <T>(): Loadable<T> => ({ data: null, error: null, loading: false });

/** `force`: the person asked, so read now. `quiet`: an event asked, so show no loading state. */
interface ReadOptions { force?: boolean; quiet?: boolean }

interface WorkspaceState {
  projects: Loadable<Project[]>;
  /** Thread ids per project, in server order. */
  threadIds: Record<string, Loadable<string[]>>;
  threads: Record<string, Thread>;
  missingThreads: Record<string, ApiFailure>;
  approvals: Loadable<Approval[]>;
  /** Decisions this client received, so a card shows its outcome at once. */
  receipts: Record<string, Approval>;
  engines: Loadable<EngineStatus[]>;
  managed: Loadable<WorkspaceStatus>;
  /** The service predates the workspace API, so there's nothing to set up. */
  managedUnsupported: boolean;
  updates: Loadable<UpdateStatus>;
  updatesUnsupported: boolean;
  /** The Update all in progress, or the one that stopped. */
  updateRun: UpdateRun | null;

  runAllUpdates(): Promise<void>;
  /** Clears a stopped Update all so its failure stops showing in the sidebar. */
  dismissUpdateRun(): void;
  refreshManaged(options?: ReadOptions): Promise<void>;
  refreshUpdates(options?: ReadOptions): Promise<void>;
  putUpdates(status: UpdateStatus): void;
  putManaged(status: WorkspaceStatus): void;
  refreshProjects(signal?: AbortSignal): Promise<void>;
  refreshThreads(projectId: string): Promise<void>;
  refreshThread(id: string): Promise<void>;
  /** One global list read supplies every project's threads and the scratch threads; false when it failed. */
  refreshPolledThreads(
    projectIds: readonly string[] | Promise<readonly string[]>,
    onFailure?: () => void,
    signal?: AbortSignal,
  ): Promise<boolean>;
  refreshApprovals(): Promise<void>;
  refreshEngines(signal?: AbortSignal): Promise<void>;
  prefetchBoot(signal?: AbortSignal): void;
  /**
   * Reads projects, threads and approvals, and the workspace and update status unless `quick`. Those two are
   * answered by running Git over the library and every project's worktrees, which the 4 s poll must not repeat.
   */
  refreshAll(options?: { quick?: boolean }): Promise<void>;
  putProject(project: Project): void;
  dropProject(projectId: string): void;
  putThread(thread: Thread): void;
  dropThread(thread: Thread): void;
  putReceipt(approval: Approval): void;
}

/** Reads running per resource, and the ones an event asked for meanwhile. */
const running = { managed: 0, updates: 0 };
const waiting = { managed: false, updates: false };

/** Newest-request-wins per resource key. */
const generations = new Map<string, number>();
const claim = (key: string) => {
  const next = (generations.get(key) ?? 0) + 1;
  generations.set(key, next);
  return () => generations.get(key) === next;
};
let bootPrefetch: { fetchRef: typeof globalThis.fetch; signal?: AbortSignal; projects: Promise<void>; threads: Promise<boolean> } | null = null;
let bootEngines: { fetchRef: typeof globalThis.fetch; signal?: AbortSignal; promise: Promise<void> } | null = null;
export function clearBootPrefetch(): void {
  bootPrefetch = null;
  bootEngines = null;
}

const PROGRESS_POLL_MS = 1000;
/** Nothing to list yet, which the quiet notice explains; not a failure to show on every surface. */
const LIBRARY_MISSING = "workspace_required";

/** Approvals expire with their run, and an open thread's stream reads one as it lands: a poll reads them only
 * while the thread list shows a run to wait on, or one is still on screen to clear. A never-read load is read. */
export const approvalsToWatch = (threads: Record<string, Thread>, approvals: Loadable<Approval[]>): boolean =>
  approvals.data === null || approvals.error !== null || approvals.data.length > 0
  || Object.values(threads).some((thread) => Boolean(thread.active_run));

export const useWorkspace = create<WorkspaceState>((set, get) => ({
  projects: idle(),
  threadIds: {},
  threads: {},
  missingThreads: {},
  approvals: idle(),
  receipts: {},
  engines: idle(),
  managed: idle(),
  managedUnsupported: false,
  updates: idle(),
  updatesUnsupported: false,
  updateRun: null,

  async runAllUpdates() {
    const { updates, engines, updateRun } = get();
    if (!updates.data || updateRun?.running) return;
    const planned = plannedSteps(updates.data, engines.data ?? []);
    set({ updateRun: { running: true, steps: planned, error: null } });
    const poll = setInterval(() => {
      void get()
        .refreshUpdates()
        .then(() => {
          const status = get().updates.data;
          const run = get().updateRun;
          if (status && run?.running) {
            set({ updateRun: { ...run, steps: advanceSteps(run.steps, status) } });
          }
        });
    }, PROGRESS_POLL_MS);
    try {
      const result = await api.applyAllUpdates();
      const failed = result.steps.find((step) => !step.ok);
      const steps = settleSteps(planned, result);
      set({ updateRun: failed ? { running: false, steps, error: null } : null });
    } catch (error) {
      set({
        updateRun: {
          running: false,
          steps: planned.map((step) => ({ ...step, state: "pending" })),
          error: toFailure(error).message,
        },
      });
    } finally {
      clearInterval(poll);
      const { refreshUpdates, refreshEngines, refreshManaged } = get();
      await Promise.all([refreshUpdates(), refreshEngines(), refreshManaged()]);
    }
  },
  dismissUpdateRun() {
    if (get().updateRun?.running) return;
    set({ updateRun: null });
  },
  async refreshUpdates(options) {
    const quiet = options?.quiet === true;
    // An event's read never takes over one that is running: it waits and reads once that one ends.
    if (quiet && running.updates > 0) {
      waiting.updates = true;
      return;
    }
    const current = claim("updates");
    running.updates += 1;
    let failed = false;
    try {
      const data = await (quiet ? asBackground(() => api.updates(undefined, false)) : api.updates(undefined, options?.force === true));
      if (!current()) return;
      const updates = settled(get().updates, data);
      if (updates !== get().updates || get().updatesUnsupported) set({ updates, updatesUnsupported: false });
    } catch (error) {
      if (!current() || options?.quiet === true) return;
      failed = true;
      const failure = toFailure(error);
      set((state) => ({
        updates: { data: state.updates.data, error: failure, loading: false },
        updatesUnsupported: failure.status === 404,
      }));
    } finally {
      running.updates -= 1;
      // After a failure the error stays on screen until the next ordinary read.
      if (failed) waiting.updates = false;
      if (running.updates === 0 && waiting.updates) {
        waiting.updates = false;
        void get().refreshUpdates({ quiet: true });
      }
    }
  },

  putUpdates(status) {
    claim("updates");
    set({ updates: { data: status, error: null, loading: false } });
  },
  async refreshManaged(options) {
    const quiet = options?.quiet === true;
    if (quiet && running.managed > 0) {
      waiting.managed = true;
      return;
    }
    const current = claim("managed");
    running.managed += 1;
    let failed = false;
    if (!quiet && !get().managed.data) set((state) => ({ managed: { ...state.managed, loading: true } }));
    try {
      const data = await (quiet ? asBackground(() => api.workspace(undefined, false)) : api.workspace(undefined, options?.force === true));
      if (!current()) return;
      const managed = settled(get().managed, data);
      if (managed !== get().managed || get().managedUnsupported) set({ managed, managedUnsupported: false });
    } catch (error) {
      if (!current() || options?.quiet === true) return;
      failed = true;
      const failure = toFailure(error);
      set((state) => ({
        managed: { data: state.managed.data, error: failure, loading: false },
        managedUnsupported: failure.status === 404,
      }));
    } finally {
      running.managed -= 1;
      // After a failure the error stays on screen until the next ordinary read.
      if (failed) waiting.managed = false;
      if (running.managed === 0 && waiting.managed) {
        waiting.managed = false;
        void get().refreshManaged({ quiet: true });
      }
    }
  },

  putManaged(status) {
    claim("managed");
    set({ managed: { data: status, error: null, loading: false } });
  },
  async refreshProjects(signal) {
    const current = claim("projects");
    // Loading means the first read. A poll over data already on screen must not replace the objects the
    // sidebar holds, or every row re-renders for nothing.
    if (!get().projects.data) set((state) => ({ projects: { ...state.projects, loading: true } }));
    try {
      const data = await api.projects(signal);
      if (!current()) return;
      if (signal?.aborted) { set((state) => (state.projects.loading ? { projects: { ...state.projects, loading: false } } : state)); return; }
      const previous = get().projects;
      if (previous.data && sameData(previous.data, data)) {
        if (previous.error || previous.loading) set({ projects: { data: previous.data, error: null, loading: false } });
        return;
      }
      for (const project of previous.data ?? []) {
        const next = data.find((entry) => entry.id === project.id);
        if (!next || next.path !== project.path || projectImageChanged(project, next)) invalidateProjectImages(project.id);
      }
      set({ projects: { data, error: null, loading: false } });
      if (previous.error) invalidateProjectImages();
    } catch (error) {
      if (!current()) return;
      const failure = toFailure(error);
      if (signal?.aborted || failure.status === 401) { set((state) => (state.projects.loading ? { projects: { ...state.projects, loading: false } } : state)); return; }
      if (failure.code === LIBRARY_MISSING) set({ projects: { data: [], error: null, loading: false } });
      else set((state) => ({ projects: { data: state.projects.data, error: failure, loading: false } }));
    }
  },
  async refreshThreads(projectId) {
    const current = claim(`threads:${projectId}`);
    const pollGen = beginThreadPoll();
    if (!get().threadIds[projectId]?.data) {
      set((state) => ({
        threadIds: {
          ...state.threadIds,
          [projectId]: { ...(state.threadIds[projectId] ?? idle()), loading: true },
        },
      }));
    }
    try {
      const list = await api.threads(projectId);
      if (!current()) return;
      const state = get();
      const known = state.threadIds[projectId];
      const ids = list.map((t) => t.id);
      const orderChanged =
        !known?.data || known.data.length !== ids.length || known.data.some((id, at) => id !== ids[at]);
      const merged = reuseThreads(state.threads, acceptPolledThreads(list, pollGen));
      const entryChanged = orderChanged || !known || known.loading || known.error;
      if (!merged.changed && !entryChanged) return;
      set({
        ...(merged.changed ? { threads: merged.threads } : {}),
        ...(entryChanged
          ? {
              threadIds: {
                ...state.threadIds,
                [projectId]: { data: orderChanged ? ids : (known?.data ?? ids), error: null, loading: false },
              },
            }
          : {}),
      });
    } catch (error) {
      if (!current()) return;
      set((state) => ({
        threadIds: {
          ...state.threadIds,
          [projectId]: {
            data: state.threadIds[projectId]?.data ?? null,
            error: toFailure(error),
            loading: false,
          },
        },
      }));
    }
  },
  /** One global read supplies the project lists and the scratch threads. */
  async refreshPolledThreads(projectIdsInput, onFailure, signal) {
    const pollStart = new Map(generations);
    const scratchCurrent = claim("scratch");
    const pollGen = beginThreadPoll();
    if (Array.isArray(projectIdsInput)) {
      set((state) => {
        let threadIds = state.threadIds;
        for (const id of projectIdsInput) {
          if (threadIds[id]?.data) continue;
          if (threadIds === state.threadIds) threadIds = { ...threadIds };
          threadIds[id] = { ...(threadIds[id] ?? idle()), loading: true };
        }
        return threadIds === state.threadIds ? state : { threadIds };
      });
    }
    const allThreadsPromise = api.allThreads(signal).then(
      (list) => ({ ok: true as const, list }),
      (error: unknown) => ({ ok: false as const, error }),
    );
    const [listResult, projectIds] = await Promise.all([allThreadsPromise, Promise.resolve(projectIdsInput)]);
    if (signal?.aborted) return false;
    const current = new Map<string, () => boolean>();
    for (const id of projectIds) {
      if ((generations.get(`threads:${id}`) ?? 0) === (pollStart.get(`threads:${id}`) ?? 0)) {
        current.set(id, claim(`threads:${id}`));
      }
    }
    if (!listResult.ok) {
      if (listResult.error instanceof ApiFailure && listResult.error.status === 401) return false;
      // Preserve independent project failures and keep scratch on a global-read failure.
      onFailure?.();
      await readProjects(projectIds, async (id) => {
        if (current.get(id)?.()) await get().refreshThreads(id);
      });
      return false;
    }
    const list = listResult.list;
    const byProject = new Map<string, string[]>();
    for (const [id, valid] of current) if (valid()) byProject.set(id, []);
    const accepted: Thread[] = [];
    const includeScratch = scratchCurrent();
    for (const thread of list) {
      const ids = byProject.get(thread.project_id);
      if (ids) ids.push(thread.id);
      else if (!includeScratch || !thread.scratch || current.has(thread.project_id)) continue;
      accepted.push(thread);
    }
    const state = get();
    let threadIds = state.threadIds;
    for (const [id, ids] of byProject) {
      const known = state.threadIds[id];
      const changed = !known?.data || known.data.length !== ids.length || known.data.some((value, at) => value !== ids[at]);
      if (!changed && !known.loading && !known.error) continue;
      if (threadIds === state.threadIds) threadIds = { ...threadIds };
      threadIds[id] = { data: changed ? ids : known.data, error: null, loading: false };
    }
    const merged = reuseThreads(state.threads, acceptPolledThreads(accepted, pollGen));
    if (merged.changed || threadIds !== state.threadIds) set({ threads: merged.threads, threadIds });
    return true;
  },

  async refreshThread(id) {
    const current = claimThread(id);
    try {
      const thread = await api.thread(id);
      if (!current()) return;
      // A run's events ask for this often; writing an identical answer would replace the
      // object every subscriber below it renders.
      const unchanged = get().threads[id] !== undefined && sameData(get().threads[id], thread);
      if (unchanged && get().missingThreads[id] === undefined) return;
      set((state) => {
        const { [id]: _gone, ...missing } = state.missingThreads;
        return {
          threads: unchanged ? state.threads : { ...state.threads, [id]: thread },
          missingThreads: missing,
        };
      });
    } catch (error) {
      if (current()) {
        set((state) => ({
          missingThreads: { ...state.missingThreads, [id]: toFailure(error) },
        }));
      }
    }
  },

  async refreshApprovals() {
    const current = claim("approvals");
    if (!get().approvals.data) set((state) => ({ approvals: { ...state.approvals, loading: true } }));
    try {
      const data = await api.pendingApprovals();
      if (!current()) return;
      const previous = get().approvals;
      if (previous.data && sameData(previous.data, data)) {
        if (previous.error || previous.loading) set({ approvals: { data: previous.data, error: null, loading: false } });
        return;
      }
      set({ approvals: { data, error: null, loading: false } });
    } catch (error) {
      if (current()) {
        set((state) => ({
          approvals: { data: state.approvals.data, error: toFailure(error), loading: false },
        }));
      }
    }
  },

  async refreshEngines(signal) {
    if (!signal && bootEngines && bootEngines.fetchRef === globalThis.fetch && !bootEngines.signal?.aborted) {
      const pending = bootEngines.promise;
      bootEngines = null;
      return pending;
    }
    const current = claim("engines");
    if (!get().engines.data) set((state) => ({ engines: { ...state.engines, loading: true } }));
    const accept = (data: EngineStatus[]) => {
      const engines = settled(get().engines, data);
      if (engines !== get().engines) set({ engines });
    };
    try {
      const data = await api.engines(signal);
      if (!current()) return;
      if (signal?.aborted) { set((state) => (state.engines.loading ? { engines: { ...state.engines, loading: false } } : state)); return; }
      accept(data);
    } catch (error) {
      if (!current()) return;
      const failure = toFailure(error);
      if (signal?.aborted || failure.status === 401) { set((state) => (state.engines.loading ? { engines: { ...state.engines, loading: false } } : state)); return; }
      if (failure.code === LIBRARY_MISSING) accept([]);
      else set((state) => ({ engines: { data: state.engines.data, error: failure, loading: false } }));
    }
  },

  prefetchBoot(signal) {
    const fetchRef = globalThis.fetch;
    const projects = get().refreshProjects(signal);
    const projectIds = projects.then(() => (get().projects.data ?? []).map((p) => p.id));
    const threads = get().refreshPolledThreads(projectIds, undefined, signal);
    bootPrefetch = { fetchRef, signal, projects, threads };
    bootEngines = { fetchRef, signal, promise: get().refreshEngines(signal) };
  },

  async refreshAll(options) {
    const { refreshProjects, refreshManaged, refreshUpdates } = get();
    const quick = options?.quick === true;
    // The workspace status names each project's branch, so it starts with the projects.
    const managed = quick ? Promise.resolve() : refreshManaged();
    // Neither a slow catalog nor the fallback queue should hold up a known approval.
    let pending: Promise<void> | undefined;
    const watch = () => pending ??= get().refreshApprovals();
    if (approvalsToWatch(get().threads, get().approvals)) void watch();
    const pre = bootPrefetch && bootPrefetch.fetchRef === globalThis.fetch && !bootPrefetch.signal?.aborted ? bootPrefetch : null;
    bootPrefetch = null;
    const projectsDone = pre ? pre.projects : refreshProjects();
    const threads = pre
      ? pre.threads
      : get().refreshPolledThreads(projectsDone.then(() => (get().projects.data ?? []).map((p) => p.id)), watch);
    const projectErr = projectsDone.then(() => { if (get().projects.error) void watch(); });
    const approvals = threads.then(() => pending ?? (approvalsToWatch(get().threads, get().approvals) ? watch() : undefined));
    await Promise.all([
      projectErr,
      threads,
      approvals,
      managed,
      quick ? Promise.resolve() : refreshUpdates(),
    ]);
  },

  putProject(project) {
    const previous = get().projects.data?.find((entry) => entry.id === project.id);
    const before = previous ? projectRevision(previous) : null;
    const after = projectRevision(project);
    if (before !== null && (after === null || after < before)) return;
    claim("projects");
    if (previous && projectImageChanged(previous, project)) invalidateProjectImages(project.id);
    set((state) => {
      const list = state.projects.data ?? [];
      const known = list.some((p) => p.id === project.id);
      return {
        projects: {
          ...state.projects,
          data: known ? list.map((p) => (p.id === project.id ? project : p)) : [...list, project],
          loading: false,
        },
      };
    });
  },

  dropProject(projectId) {
    claim("projects");
    forgetProjectImages(projectId);
    set((state) => {
      const { [projectId]: _gone, ...threadIds } = state.threadIds;
      return {
        projects: {
          ...state.projects,
          data: (state.projects.data ?? []).filter((p) => p.id !== projectId),
          loading: false,
        },
        threadIds,
        threads: Object.fromEntries(
          Object.entries(state.threads).filter(([, thread]) => thread.project_id !== projectId),
        ),
      };
    });
  },

  putThread(thread) {
    touchThread(thread.id);
    const { threads, threadIds } = get();
    const known = threadIds[thread.project_id] ?? idle<string[]>();
    const ids = known.data ?? [];
    const listed = ids.includes(thread.id);
    const unchanged = sameData(threads[thread.id], thread);
    if (unchanged && listed) return;
    set({
      threads: unchanged ? threads : { ...threads, [thread.id]: thread },
      threadIds: listed ? threadIds : { ...threadIds, [thread.project_id]: { ...known, data: [thread.id, ...ids] } },
    });
  },

  dropThread(thread) {
    touchThread(thread.id);
    set((state) => {
      const { [thread.id]: _gone, ...threads } = state.threads;
      const known = state.threadIds[thread.project_id];
      return {
        threads,
        threadIds: known
          ? {
              ...state.threadIds,
              [thread.project_id]: {
                ...known,
                data: (known.data ?? []).filter((id) => id !== thread.id),
              },
            }
          : state.threadIds,
      };
    });
  },

  putReceipt(approval) {
    set((state) => ({
      receipts: { ...state.receipts, [approval.id]: approval },
      approvals: {
        ...state.approvals,
        data: (state.approvals.data ?? []).filter((a) => a.id !== approval.id),
      },
    }));
  },
}));

/** Projects as the person sees them: the skills library stays out of project flows. */
export function useVisibleProjects(): Project[] | null {
  const projects = useWorkspace((state) => state.projects.data);
  const library = useWorkspace((state) => state.managed.data?.library?.path);
  return useMemo(
    () => projects?.filter((project) => !project.library && project.path !== library && !project.scratch) ?? null,
    [projects, library],
  );
}

/** The engine record for a thread, if the engine list has loaded. */
export const engineById = (engines: readonly EngineStatus[] | null, id: string) =>
  engines?.find((engine) => engine.id === id) ?? null;

// A run that ends may have committed, switched branch or added a worktree, and the
// managed status is otherwise read only every few minutes.
useWorkspace.subscribe((state, before) => {
  const ended = Object.values(state.threads).some((thread) => before.threads[thread.id]?.active_run && !thread.active_run);
  if (ended) void state.refreshManaged();
});
