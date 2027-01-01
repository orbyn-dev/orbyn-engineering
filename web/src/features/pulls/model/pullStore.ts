import { create } from "zustand";
import { pullsApi, readChatHint } from "../api";
import type { PullRequest } from "../../../api/types";
import { asBackground } from "../../../api/lanes";
import { parsePullTopic } from "./pullTopics";
import { checksOf } from "../../../product/pulls/labels";
import { orderRows, PRIMARY_REPO, projectPullRepoId, repoKey, type PullRepo, type PullRow } from "./pullRows";

/** What the chip and every list of a thread's pull requests share, so a change in one shows in both. */
export interface ThreadPullsEntry {
  /** Every linked pull request, in the list's order; null until the first read answers. */
  pulls: PullRequest[] | null;
  /** The same pull requests tagged with the repository each belongs to. */
  rows: PullRow[] | null;
  /** Numbers the person is watching in the primary repository (the only repository of an ordinary thread). */
  watched: number[];
  /** Watches per repository, keyed by `repoKey`; a watch is kept by repository AND number. */
  watchedByRepo: Record<string, number[]>;
  /** `mergeable`, `conflicting` or `unknown` per open pull request that could be ready to merge, primary only. */
  mergeable: Record<string, string | null>;
  /** When the list was last read, in ms. */
  loadedAt: number | null;
  /** A read or a refresh is in flight. */
  busy: boolean;
  /** A read of the primary repository failed; the list is what was loaded before. */
  failed: boolean;
  /** The repositories whose last read failed, in the thread's repository order. */
  failedRepos: PullRepo[];
  /** The thread's repositories when there is more than one; null for a thread in one repository or none. */
  repos: PullRepo[] | null;
}

const empty: ThreadPullsEntry = {
  pulls: null,
  rows: null,
  watched: [],
  watchedByRepo: {},
  mergeable: {},
  loadedAt: null,
  busy: false,
  failed: false,
  failedRepos: [],
  repos: null,
};

interface ThreadRef {
  id: string;
  project_id: string;
}

/** The repositories useThreadRepos answers for a thread; absent is an ordinary thread or one in one repository. */
export interface ThreadRepoRef {
  repo_id: string;
  name: string;
}

interface HeldThread extends ThreadRef {
  /** Null for an ordinary thread or one in one repository: then every read keeps its old shape. */
  repos: PullRepo[] | null;
}

interface ReadOptions {
  mount?: boolean;
  /** Refresh asks the forge again; a load reads what it has. */
  fresh: boolean;
  /** An event-driven read shows no busy state and never reports a failure. */
  quiet?: boolean;
  /** Only these repositories, keyed by `repoKey`; omitted reads every repository. */
  only?: ReadonlySet<string>;
}

interface ThreadPullsStore {
  byThread: Record<string, ThreadPullsEntry>;
  /** Reads the list in the background. A list already known stays on screen. */
  load(thread: ThreadRef, mount?: boolean): Promise<void>;
  /** Asks the forge again, which is a refresh the person started. */
  refresh(thread: ThreadRef): Promise<void>;
  /** Re-reads only the repositories whose last read failed. */
  retryFailed(threadId: string): Promise<void>;
  /**
   * Tells the store how many repositories the thread works in. A list still on its way is treated as the primary
   * alone, exactly as before; once it settles with two rows the store reads every repository.
   */
  syncRepos(thread: ThreadRef, repos: readonly ThreadRepoRef[] | null): Promise<void>;
  setWatch(threadId: string, number: number, on: boolean, repoId?: string): Promise<void>;
  forget(threadId: string): void;
  /** A consumer shows this thread's list; the entry is dropped only when the last one lets go. */
  retain(threadId: string): () => void;
}

const byNumber = (pulls: readonly PullRequest[]) => [...pulls].sort((a, b) => a.number - b.number);

/** Open, not a draft, and its checks pass: the only ones worth asking whether they can merge. */
const couldBeReady = (pull: PullRequest) => pull.state === "open" && !pull.draft && checksOf(pull.checks_state) === "pass";

/** Most pull requests asked about at once: the rest keep the label they would have without it. */
const MAX_MERGEABLE_READS = 8;
/** A thread works in at most eight repositories; a list longer than that reads the first eight. */
const MAX_REPOS = 8;

const repoSignature = (repos: PullRepo[] | null) =>
  repos === null ? "" : repos.map((repo) => `${repo.primary ? "0" : "1"}:${repo.id ?? ""}:${repo.repoId ?? ""}:${repo.detailRepoId ?? ""}:${repo.name ?? ""}`).join("|");

/** The thread's repositories as the pull request store reads them; one row is still an ordinary thread. Position 0 omits `repo_id`, matching `orbyn-core`'s `pull_repo`. */
function normalizedRepos(thread: ThreadRef, repos: readonly ThreadRepoRef[] | null): PullRepo[] | null {
  if (repos === null || repos.length < 2) return null;
  const limited = repos.slice(0, MAX_REPOS);
  return limited.map((repo, index) => {
    const primary = index === 0;
    const detailRepoId = projectPullRepoId({ id: repo.repo_id, repoId: repo.repo_id }, thread.project_id);
    return { id: primary ? undefined : repo.repo_id, repoId: repo.repo_id, detailRepoId, name: repo.name, primary };
  });
}

/** Reads again the lists a mounted chip shows, when the service says pull requests changed. Set by the store. */
let quietReloadHeld: (heard: string[]) => void = () => undefined;
export const reloadHeldPulls = (heard: string[]) => quietReloadHeld(heard);

export const useThreadPulls = create<ThreadPullsStore>((set, get) => {
  // The newest read per thread wins; an older one that lands late is ignored.
  const newest = new Map<string, number>();
  const pending = new Map<string, Set<number>>();
  const holders = new Map<string, number>();
  const threads = new Map<string, HeldThread>();
  // Threads whose chip heard of a change while a read was running: one more read follows it.
  const deferred = new Set<string>();
  /** One quiet read for a thread, however many topics of a burst named it. It never takes over a running read. */
  const reloadQuietly = (thread: HeldThread) => {
    if ((pending.get(thread.id)?.size ?? 0) > 0) {
      deferred.add(thread.id);
      return;
    }
    // The change may have moved a pull request's mergeable state, so those are read again too.
    void asBackground(() => read(thread, { fresh: false, quiet: true }));
  };
  quietReloadHeld = (heard) => {
    for (const [id, thread] of threads) {
      if ((holders.get(id) ?? 0) <= 0) continue;
      if (heard.some((what) => what === "pulls" || parsePullTopic(what)?.project === thread.project_id)) reloadQuietly(thread);
    }
  };
  let counter = 0;
  const patch = (id: string, change: Partial<ThreadPullsEntry>) =>
    set((state) => ({ byThread: { ...state.byThread, [id]: { ...(state.byThread[id] ?? empty), ...change } } }));

  async function mergeables(thread: HeldThread, pulls: PullRequest[], known: Record<string, string | null>, fresh: boolean, quiet: boolean) {
    const wanted = pulls.filter(couldBeReady);
    const asked = wanted.filter((pull) => fresh || !(String(pull.number) in known)).slice(0, MAX_MERGEABLE_READS);
    const primaryRepo = (thread.repos ?? [PRIMARY_REPO]).find((repo) => repo.primary);
    const detailRepoId = primaryRepo ? projectPullRepoId(primaryRepo, thread.project_id) : undefined;
    const fetchDetail = (number: number) => detailRepoId === undefined
      ? pullsApi.detail(thread.project_id, number)
      : pullsApi.detail(thread.project_id, number, undefined, undefined, false, detailRepoId);
    const entries = await Promise.all(
      asked.map((pull) =>
        (quiet ? asBackground(() => fetchDetail(pull.number)) : fetchDetail(pull.number)).then(
          (detail) => [String(pull.number), detail.mergeable] as const,
          () => [String(pull.number), null] as const,
        ),
      ),
    );
    return {
      ...Object.fromEntries(wanted.filter((pull) => String(pull.number) in known).map((pull) => [String(pull.number), known[String(pull.number)] ?? null])),
      ...Object.fromEntries(entries),
    };
  }

  async function read(thread: HeldThread, options: ReadOptions) {
    threads.set(thread.id, thread);
    const repos = thread.repos ?? [PRIMARY_REPO];
    const targets = options.only === undefined ? repos : repos.filter((repo) => options.only!.has(repoKey(repo)));
    if (targets.length === 0) return;
    const mine = ++counter;
    newest.set(thread.id, mine);
    const active = pending.get(thread.id);
    if (active) active.add(mine);
    else pending.set(thread.id, new Set([mine]));
    // An event-driven read shows no busy state.
    if (!options.quiet) patch(thread.id, { busy: true });
    const current = () => newest.get(thread.id) === mine;
    try {
      const results = await Promise.all(
        targets.map(async (repo) => {
          try {
            // The primary sends no repo_id, byte for byte as before; every other repository names itself.
            const linked = () => repo.primary ? pullsApi.linked(thread.id) : pullsApi.linked(thread.id, undefined, repo.id);
            const raw = options.fresh
              ? await (repo.primary ? pullsApi.refreshLinked(thread.id) : pullsApi.refreshLinked(thread.id, repo.id))
              : options.mount ? await readChatHint(JSON.stringify(["linked", thread.project_id, thread.id, repoKey(repo)]),
                  linked, (rows) => !rows.length, () => []) : await linked();
            // A watch only appears on a linked row. Never ask for watch state on an empty queue.
            const watches = !raw.length ? [] : await (repo.primary ? pullsApi.watches(thread.id)
              : pullsApi.watches(thread.id, undefined, repo.id)).catch(() => []);
            return { repo, pulls: byNumber(raw), watched: watches.map((watch) => watch.number) };
          } catch {
            return { repo, failed: true as const };
          }
        }),
      );
      if (!current()) return;
      const prior = get().byThread[thread.id];
      const wantedKeys = new Set(repos.map(repoKey));
      // A repository that left the thread takes its rows and failures with it.
      const rowsByRepo = new Map<string, PullRow[]>();
      for (const row of prior?.rows ?? []) {
        if (!wantedKeys.has(repoKey(row.repo))) continue;
        const held = rowsByRepo.get(repoKey(row.repo));
        if (held) held.push(row);
        else rowsByRepo.set(repoKey(row.repo), [row]);
      }
      const watchedByRepo: Record<string, number[]> = {};
      for (const [key, numbers] of Object.entries(prior?.watchedByRepo ?? {})) {
        if (wantedKeys.has(key)) watchedByRepo[key] = numbers;
      }
      const failed = new Map<string, PullRepo>();
      // A refresh that fails keeps what was loaded; a quiet read never adds a failure it did not report before.
      if (options.only !== undefined || options.quiet) {
        for (const repo of prior?.failedRepos ?? []) {
          if (wantedKeys.has(repoKey(repo))) failed.set(repoKey(repo), repo);
        }
      }
      let any = false;
      let primary: PullRequest[] | null = null;
      for (const result of results) {
        if ("failed" in result) {
          if (!options.quiet) failed.set(repoKey(result.repo), result.repo);
          continue;
        }
        any = true;
        rowsByRepo.set(repoKey(result.repo), result.pulls.map((pull) => ({ pull, repo: result.repo })));
        watchedByRepo[repoKey(result.repo)] = result.watched;
        failed.delete(repoKey(result.repo));
        if (result.repo.primary) primary = result.pulls;
      }
      const loaded = any || (prior !== undefined && prior.pulls !== null);
      const rows = loaded ? orderRows(repos, [...rowsByRepo.values()].flat()) : null;
      const pulls = rows === null ? null : rows.map((row) => row.pull);
      const failedRepos = repos.flatMap((repo) => {
        const one = failed.get(repoKey(repo));
        return one === undefined ? [] : [one];
      });
      const primaryRepoChanged =
        prior?.repos?.find((repo) => repo.primary)?.detailRepoId !== thread.repos?.find((repo) => repo.primary)?.detailRepoId;
      const keptMergeable = primaryRepoChanged ? {} : (prior?.mergeable ?? {});
      patch(thread.id, {
        rows,
        pulls,
        watched: watchedByRepo[""] ?? [],
        watchedByRepo,
        mergeable: keptMergeable,
        loadedAt: any ? Date.now() : (prior?.loadedAt ?? null),
        failed: failedRepos.some((repo) => repo.primary),
        failedRepos,
        repos: thread.repos,
      });
      if (primary !== null) {
        // A quiet read did not ask the forge for the list, but mergeable states still matter.
        const mergeable = await mergeables(thread, primary, keptMergeable, options.fresh || options.quiet === true, options.quiet === true);
        if (current()) patch(thread.id, { mergeable });
      }
    } catch {
      if (current() && !options.quiet) patch(thread.id, { failed: true });
    } finally {
      const active = pending.get(thread.id);
      if (active && active.delete(mine) && active.size === 0) {
        pending.delete(thread.id);
        // A thread that was forgotten meanwhile stays forgotten.
        if (newest.has(thread.id)) patch(thread.id, { busy: false });
        const held = threads.get(thread.id);
        if (deferred.delete(thread.id) && held && newest.has(thread.id)) reloadQuietly(held);
      }
    }
  }

  const held = (thread: ThreadRef): HeldThread => threads.get(thread.id) ?? { id: thread.id, project_id: thread.project_id, repos: null };

  return {
    byThread: {},
    load: (thread, mount) => read(held(thread), { fresh: false, mount }),
    refresh: (thread) => read(held(thread), { fresh: true }),
    async retryFailed(threadId) {
      const thread = threads.get(threadId);
      const only = new Set(get().byThread[threadId]?.failedRepos.map(repoKey) ?? []);
      if (thread === undefined || only.size === 0) return;
      await read(thread, { fresh: false, only });
    },
    async syncRepos(thread, repos) {
      const next = normalizedRepos(thread, repos);
      const prior = threads.get(thread.id);
      if (prior !== undefined && repoSignature(prior.repos) === repoSignature(next)) return;
      const heldThread: HeldThread = { id: thread.id, project_id: thread.project_id, repos: next };
      threads.set(thread.id, heldThread);
      // Before the first read a one-repository or ordinary answer changes nothing: the primary read is already on its way.
      if (prior === undefined && next === null) return;
      await read(heldThread, { fresh: false });
    },
    async setWatch(threadId, number, on, repoId) {
      const entry = get().byThread[threadId];
      const key = repoId ?? "";
      const before = entry?.watchedByRepo[key] ?? (key === "" ? (entry?.watched ?? []) : []);
      // The switch changes at once; a failure puts it back.
      const next = on ? [...new Set([...before, number])] : before.filter((one) => one !== number);
      const update = (numbers: number[]) =>
        patch(threadId, { watchedByRepo: { ...(get().byThread[threadId]?.watchedByRepo ?? {}), [key]: numbers }, ...(key === "" ? { watched: numbers } : {}) });
      update(next);
      try {
        await (on
          ? (repoId === undefined ? pullsApi.watch(threadId, number) : pullsApi.watch(threadId, number, repoId))
          : (repoId === undefined ? pullsApi.unwatch(threadId, number) : pullsApi.unwatch(threadId, number, repoId)));
      } catch (failure) {
        update(before);
        throw failure;
      }
    },
    retain(threadId) {
      holders.set(threadId, (holders.get(threadId) ?? 0) + 1);
      return () => {
        holders.set(threadId, (holders.get(threadId) ?? 1) - 1);
        // A swap of one consumer for another unmounts before it mounts: look again once it has.
        setTimeout(() => {
          if ((holders.get(threadId) ?? 0) <= 0) {
            holders.delete(threadId);
            get().forget(threadId);
          }
        }, 0);
      };
    },
    forget(threadId) {
      newest.delete(threadId);
      pending.delete(threadId);
      threads.delete(threadId);
      deferred.delete(threadId);
      set((state) => {
        const { [threadId]: _gone, ...rest } = state.byThread;
        return { byThread: rest };
      });
    },
  };
});

/** The entry a consumer renders for one thread, including an empty one before the first read. */
export function useThreadPullEntry(threadId: string): ThreadPullsEntry {
  return useThreadPulls((state) => state.byThread[threadId] ?? empty);
}
