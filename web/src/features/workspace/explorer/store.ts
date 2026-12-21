import { create } from "zustand";
import { ApiFailure } from "../../../api/client";
import { asBackground } from "../../../api/lanes";
import type { ExplorerTree } from "../../../generated/ExplorerTree";
import type { ExplorerWorktrees } from "../../../generated/ExplorerWorktrees";
import type { VcsBranch } from "../../../generated/VcsBranch";
import { toFailure } from "../../../lib/useAsync";
import { readRepoTree, readTree, readWorktrees } from "./api";

/** One read the explorer keeps: its last good data, whether it is on its way, and why it last failed. */
export interface Kept<T> {
  data: T | null;
  loading: boolean;
  error: ApiFailure | null;
}

/** A folder shows its first 200 children and a row to show the next 200. */
export const PAGE = 200;

export const levelKey = (projectId: string, worktreeId: string, path: string) => JSON.stringify([projectId, worktreeId, path]);

/**
 * A repository level's key: one folder of a multi-repository thread's chosen repository, under its project. The project comes
 * first so a project's reload reads all of its repository levels, exactly as it reads its worktree levels.
 */
export const repoLevelKey = (projectId: string, threadId: string, repoId: string | undefined, path: string) => JSON.stringify(["thread", projectId, threadId, repoId ?? "", path]);

interface Loads {
  /** The open thread, which makes another thread's worktrees read-only for it. */
  thread: string | null;
  quiet?: boolean;
  refresh?: boolean;
  /** A successful restore supersedes any worktree list read begun before the write. */
  afterRestore?: boolean;
}

interface ExplorerStore {
  worktrees: Record<string, Kept<ExplorerWorktrees>>;
  levels: Record<string, Kept<ExplorerTree>>;
  /** The open thread's chosen repository, folder by folder (a multi-repository thread only). */
  repoLevels: Record<string, Kept<ExplorerTree>>;
  /** Children shown of a folder; more are held than shown once it passes `PAGE`. Worktree and repository levels share it. */
  shown: Record<string, number>;
  loadWorktrees(projectId: string, loads: Loads): Promise<void>;
  loadLevel(projectId: string, worktreeId: string, path: string, loads?: Pick<Loads, "quiet" | "refresh">): Promise<void>;
  /** One folder level of one repository of a multi-repository thread; `repoId` absent is the thread's primary repository. */
  loadRepoLevel(projectId: string, threadId: string, repoId: string | undefined, path: string, loads?: Pick<Loads, "quiet" | "refresh">): Promise<void>;
  /** Reads again every repository level that thread has loaded. */
  reloadRepo(projectId: string, threadId: string, loads: Pick<Loads, "quiet" | "refresh">): Promise<void>;
  showMore(key: string): void;
  /** Where a followed checkout now stands, as the `vcs-branch:` stream sends it. A worktree this store does not hold is left alone. */
  applyBranch(branch: VcsBranch): void;
  /** Reads again what a project has loaded — its worktrees, their folders and its threads' repository folders: an event named it (`quiet`), or the person pressed Refresh. */
  reload(projectId: string, loads: Loads): Promise<void>;
  reset(): void;
}

/** Reads running now, by what they ask (slot, thread, refresh), so a row asking twice reads once and a different question is not answered by it. */
interface Flight {
  promise: Promise<void>;
  generation: number;
  again: boolean;
  accepting: boolean;
}
const running = new Map<string, Flight>();
/** Reset fences old completions even if a new request reuses the same slot generation. */
let epoch = 0;
/** The newest read of each slot owns its answer, whatever it asked. */
const generation = new Map<string, number>();

async function keep<T>(
  slot: string,
  asked: string,
  read: () => Promise<T>,
  current: () => Kept<T> | undefined,
  put: (next: Kept<T>) => void,
  quiet: boolean,
  supersede = false,
): Promise<void> {
  const held = supersede ? undefined : running.get(asked);
  if (held?.accepting && generation.get(slot) === held.generation) {
    // A pushed change is newer than the response already in flight. One rerun
    // absorbs the whole burst without queuing a callback for every event.
    if (quiet) held.again = true;
    return held.promise;
  }
  const id = (generation.get(slot) ?? 0) + 1;
  generation.set(slot, id);
  const startedIn = epoch;
  const owns = () => epoch === startedIn && generation.get(slot) === id;
  const flight: Flight = { promise: Promise.resolve(), generation: id, again: false, accepting: true };
  const before = current();
  if (!quiet) put({ data: before?.data ?? null, loading: true, error: null });
  const started = (async () => {
    try {
      let background = quiet;
      do {
        flight.again = false;
        try {
          const data = await (background ? asBackground(read) : read());
          if (owns()) put({ data, loading: false, error: null });
        } catch (error: unknown) {
          if (!owns()) return;
          const kept = current()?.data ?? null;
          if (background && kept) put({ data: kept, loading: false, error: null });
          else put({ data: kept, loading: false, error: toFailure(error) });
        }
        background = true;
      } while (flight.again && owns());
    } finally {
      // Close admission before this async body completes: an event in the
      // promise-finalizer microtask gap must start a fresh request.
      flight.accepting = false;
    }
  })().finally(() => {
    // A reset may already have started another request with this same key.
    if (running.get(asked) === flight) running.delete(asked);
  });
  flight.promise = started;
  running.set(asked, flight);
  return started;
}

export const useExplorer = create<ExplorerStore>((set, get) => ({
  worktrees: {},
  levels: {},
  repoLevels: {},
  shown: {},
  loadRepoLevel: (projectId, threadId, repoId, path, { quiet = false, refresh = false } = {}) => {
    const key = repoLevelKey(projectId, threadId, repoId, path);
    return keep(
      `rl:${key}`,
      `rl:${key}:${refresh}`,
      () => readRepoTree(threadId, repoId, path),
      () => get().repoLevels[key],
      (next) => set((state) => ({ repoLevels: { ...state.repoLevels, [key]: next } })),
      quiet,
    );
  },
  async reloadRepo(projectId, threadId, loads) {
    const keys = Object.keys(get().repoLevels).filter((key) => {
      const [, project, thread] = JSON.parse(key) as string[];
      return project === projectId && thread === threadId;
    });
    await Promise.all(keys.map((key) => {
      const [, , , repoId, path] = JSON.parse(key) as [string, string, string, string, string];
      return get().loadRepoLevel(projectId, threadId, repoId === "" ? undefined : repoId, path, loads);
    }));
  },
  loadWorktrees: (projectId, { thread, quiet = false, refresh = false, afterRestore }) =>
    keep(
      `w:${projectId}`,
      `w:${projectId}:${thread ?? ""}:${refresh}`,
      () => readWorktrees(projectId, { thread, refresh }),
      () => get().worktrees[projectId],
      (next) => set((state) => ({ worktrees: { ...state.worktrees, [projectId]: next } })),
      quiet,
      afterRestore,
    ),
  loadLevel: (projectId, worktreeId, path, { quiet = false, refresh = false } = {}) => {
    const key = levelKey(projectId, worktreeId, path);
    return keep(
      `l:${key}`,
      `l:${key}:${refresh}`,
      () => readTree(projectId, worktreeId, path, { refresh }),
      () => get().levels[key],
      (next) => set((state) => ({ levels: { ...state.levels, [key]: next } })),
      quiet,
    );
  },
  applyBranch: (next) =>
    set((state) => {
      const kept = state.worktrees[next.project_id];
      const held = kept?.data?.worktrees.find((worktree) => worktree.id === next.worktree_id);
      if (!kept?.data || !held) return state;
      if (held.branch === next.branch && held.detached === next.detached && held.head === next.head) return state;
      const worktrees = kept.data.worktrees.map((worktree) => worktree === held ? { ...worktree, branch: next.branch, detached: next.detached, head: next.head } : worktree);
      return { worktrees: { ...state.worktrees, [next.project_id]: { ...kept, data: { ...kept.data, worktrees } } } };
    }),
  showMore: (key) => set((state) => ({ shown: { ...state.shown, [key]: (state.shown[key] ?? PAGE) + PAGE } })),
  async reload(projectId, loads) {
    const { worktrees, levels, repoLevels } = get();
    const keys = Object.keys(levels).filter((key) => (JSON.parse(key) as string[])[0] === projectId);
    const repoKeys = Object.keys(repoLevels).filter((key) => (JSON.parse(key) as string[])[1] === projectId);
    await Promise.all([
      worktrees[projectId] ? get().loadWorktrees(projectId, loads) : Promise.resolve(),
      ...keys.map((key) => {
        const [, worktreeId, path] = JSON.parse(key) as [string, string, string];
        return get().loadLevel(projectId, worktreeId, path, loads);
      }),
      ...repoKeys.map((key) => {
        const [, , threadId, repoId, path] = JSON.parse(key) as [string, string, string, string, string];
        return get().loadRepoLevel(projectId, threadId, repoId === "" ? undefined : repoId, path, loads);
      }),
    ]);
  },
  reset() {
    epoch += 1;
    running.clear();
    generation.clear();
    set({ worktrees: {}, levels: {}, repoLevels: {}, shown: {} });
  },
}));
