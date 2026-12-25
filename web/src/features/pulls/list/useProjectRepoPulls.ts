import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { RepoRow } from "../../../generated/RepoRow";
import { topics } from "../../../lib/dataRefresh";
import { useRefreshOn } from "../../../lib/dataRefresh";
import { toFailure } from "../../../lib/useAsync";
import { pullsApi } from "../api";
import type { PullRowEntry } from "../model/pullModel";

export interface RepoPullBucket {
  status: "loading" | "ready" | "error";
  pulls: PullRowEntry[];
  error: string | null;
}

export interface ProjectRepoPullsState {
  active: boolean;
  /** Combined rows from ready targeted repositories. */
  pulls: PullRowEntry[];
  /** Number of targeted repositories currently reading (initial load or retry). */
  loadingRepos: number;
  /** True once at least one targeted repository has answered, so arrived rows and counts can draw while others load. */
  anyReady: boolean;
  /** Open PR count per repository id (kept across state pills once read, undefined while never read or on error). */
  openCounts: Readonly<Record<string, number | undefined>>;
  /** Error message per repository id when its latest read failed. */
  repoErrors: Readonly<Record<string, string | undefined>>;
  /** Repositories failing among the targeted ones. */
  failedRepos: readonly { id: string; name: string; message: string }[];
  allFailed: boolean;
  loading: boolean;
  refreshing: boolean;
  loadedAt: number | null;
  reload(): void;
  reloadNow(): void;
  retryRepo(repoId: string): void;
}

function repoParam(repo: RepoRow): string | undefined {
  return repo.primary ? undefined : repo.id;
}

/**
 * Per-repository pull request reads for a chosen multi-repository project (`#2735`, `pulls-repo-*` frames). Each
 * repository reads `/api/projects/{id}/pulls` independently so rows appear as each answers, failures isolate to that
 * repository, and counts reflect arrived repositories only.
 */
export function useProjectRepoPulls({
  projectId,
  repos,
  states,
  query,
  selectedRepoId,
}: {
  projectId: string | null;
  repos: readonly RepoRow[];
  states: readonly string[];
  query: string;
  selectedRepoId: string | null;
}): ProjectRepoPullsState {
  const active = projectId !== null && repos.length > 1;
  const asksOpen = states.includes("open");
  const statesKey = [...states].sort().join("+");
  const reposKey = repos.map((repo) => repo.id).join(",");
  const scopeKey = active ? `${projectId}:${statesKey}:${query}:${reposKey}` : "inactive";

  const [buckets, setBuckets] = useState<{ scope: string; byRepo: Record<string, RepoPullBucket> }>({
    scope: "",
    byRepo: {},
  });
  const [openCountsState, setOpenCountsState] = useState<{ project: string; counts: Record<string, number> }>({
    project: "",
    counts: {},
  });
  const [loadedAtState, setLoadedAtState] = useState<{ scope: string; at: number | null }>({ scope: "", at: null });
  const [refreshing, setRefreshing] = useState(false);

  // Batches own the refresh indicator. Only a replacement read for the same
  // repository or a scope change may invalidate a repository's response.
  const refreshGeneration = useRef(0);
  const controllers = useRef<Map<string, AbortController>>(new Map());
  const latest = useRef({ projectId, repos, states, query, scopeKey, selectedRepoId });
  latest.current = { projectId, repos, states, query, scopeKey, selectedRepoId };

  const abortAll = useCallback(() => {
    for (const controller of controllers.current.values()) controller.abort();
    controllers.current.clear();
  }, []);

  const loadRepo = useCallback(async (repo: RepoRow, force: boolean, keepExisting: boolean, scope: string) => {
    const { projectId: pid, states: askedStates, query: q } = latest.current;
    if (!pid) return;
    controllers.current.get(repo.id)?.abort();
    const controller = new AbortController();
    controllers.current.set(repo.id, controller);

    setBuckets((prev) => {
      const prior = prev.scope === scope ? prev.byRepo[repo.id] : undefined;
      return {
        scope,
        byRepo: {
          ...(prev.scope === scope ? prev.byRepo : {}),
          [repo.id]: {
            status: "loading",
            pulls: keepExisting && prior ? prior.pulls : [],
            error: null,
          },
        },
      };
    });

    try {
      const lists = await Promise.all(
        askedStates.map((state) => pullsApi.projectPulls(pid, q, controller.signal, repoParam(repo), state, force)),
      );
      if (controller.signal.aborted || latest.current.scopeKey !== scope) return;
      const seen = new Set<number>();
      const pulls: PullRowEntry[] = [];
      for (const list of lists) {
        for (const pull of list) {
          if (seen.has(pull.number)) continue;
          seen.add(pull.number);
          pulls.push({
            project_id: pid,
            ...(repo.primary ? {} : { repo_id: repo.id }),
            repo_name: repo.name,
            pull,
          });
        }
      }
      setBuckets((prev) => {
        if (prev.scope !== scope) return prev;
        return {
          scope,
          byRepo: {
            ...prev.byRepo,
            [repo.id]: { status: "ready", pulls, error: null },
          },
        };
      });
      if (askedStates.includes("open")) {
        const openN = pulls.filter((entry) => entry.pull.state === "open").length;
        setOpenCountsState((prev) => ({
          project: pid,
          counts: { ...(prev.project === pid ? prev.counts : {}), [repo.id]: openN },
        }));
      }
      setLoadedAtState({ scope, at: Date.now() });
    } catch (error) {
      if (controller.signal.aborted || latest.current.scopeKey !== scope) return;
      const message = toFailure(error).message;
      setBuckets((prev) => {
        if (prev.scope !== scope) return prev;
        return {
          scope,
          byRepo: {
            ...prev.byRepo,
            [repo.id]: { status: "error", pulls: [], error: message },
          },
        };
      });
    } finally {
      if (controllers.current.get(repo.id) === controller) {
        controllers.current.delete(repo.id);
      }
    }
  }, []);

  const runTargets = useCallback(
    (targets: readonly RepoRow[], force: boolean, keepExisting: boolean) => {
      const { scopeKey: scope } = latest.current;
      if (scope === "inactive") return;
      const gen = ++refreshGeneration.current;
      if (keepExisting) setRefreshing(true);
      void Promise.all(targets.map((repo) => loadRepo(repo, force, keepExisting, scope))).finally(() => {
        if (gen === refreshGeneration.current) setRefreshing(false);
      });
    },
    [loadRepo],
  );

  useEffect(() => {
    abortAll();
    ++refreshGeneration.current;
    setRefreshing(false);
    if (!active) {
      setBuckets({ scope: "", byRepo: {} });
      setLoadedAtState({ scope: "", at: null });
      return;
    }
    const initial: Record<string, RepoPullBucket> = {};
    for (const repo of repos) initial[repo.id] = { status: "loading", pulls: [], error: null };
    setBuckets({ scope: scopeKey, byRepo: initial });
    setLoadedAtState({ scope: scopeKey, at: null });
    void Promise.all(repos.map((repo) => loadRepo(repo, false, false, scopeKey)));
    return () => {
      abortAll();
    };
  }, [active, scopeKey, abortAll, loadRepo, repos]);

  const targetedRepos = useMemo(
    () => (!active ? [] : selectedRepoId ? repos.filter((repo) => repo.id === selectedRepoId) : repos),
    [active, repos, selectedRepoId],
  );

  const reload = useCallback(() => {
    if (!active) return;
    runTargets(targetedRepos.length > 0 ? targetedRepos : repos, false, true);
  }, [active, repos, runTargets, targetedRepos]);

  const reloadNow = useCallback(() => {
    if (!active) return;
    runTargets(targetedRepos.length > 0 ? targetedRepos : repos, true, true);
  }, [active, repos, runTargets, targetedRepos]);

  const retryRepo = useCallback(
    (repoId: string) => {
      if (!active) return;
      const repo = repos.find((entry) => entry.id === repoId);
      if (!repo) return;
      void loadRepo(repo, true, false, latest.current.scopeKey);
    },
    [active, loadRepo, repos],
  );

  useRefreshOn(active ? topics("pulls") : undefined, reload);

  return useMemo(() => {
    if (!active) {
      return {
        active: false,
        pulls: [],
        loadingRepos: 0,
        anyReady: false,
        openCounts: {},
        repoErrors: {},
        failedRepos: [],
        allFailed: false,
        loading: false,
        refreshing: false,
        loadedAt: null,
        reload,
        reloadNow,
        retryRepo,
      };
    }
    const byRepo = buckets.scope === scopeKey ? buckets.byRepo : {};
    const effective = targetedRepos.length > 0 ? targetedRepos : repos;
    const pulls: PullRowEntry[] = [];
    const failedRepos: { id: string; name: string; message: string }[] = [];
    let loadingRepos = 0;
    let readyRepos = 0;
    for (const repo of effective) {
      const bucket = byRepo[repo.id];
      if (!bucket || bucket.status === "loading") {
        loadingRepos += 1;
        if (bucket && bucket.pulls.length > 0) pulls.push(...bucket.pulls);
      } else if (bucket.status === "ready") {
        readyRepos += 1;
        pulls.push(...bucket.pulls);
      } else {
        failedRepos.push({ id: repo.id, name: repo.name, message: bucket.error ?? "Failed" });
      }
    }
    const openCounts: Record<string, number | undefined> = {};
    const repoErrors: Record<string, string | undefined> = {};
    const storedOpen = openCountsState.project === projectId ? openCountsState.counts : {};
    for (const repo of repos) {
      const bucket = byRepo[repo.id];
      if (bucket?.status === "error") {
        repoErrors[repo.id] = bucket.error ?? "Could not read";
      } else if (asksOpen && bucket?.status === "ready") {
        openCounts[repo.id] = bucket.pulls.filter((entry) => entry.pull.state === "open").length;
      } else if (storedOpen[repo.id] !== undefined) {
        openCounts[repo.id] = storedOpen[repo.id];
      }
    }
    return {
      active: true,
      pulls,
      loadingRepos,
      anyReady: readyRepos > 0,
      openCounts,
      repoErrors,
      failedRepos,
      allFailed: loadingRepos === 0 && readyRepos === 0 && failedRepos.length > 0,
      loading: loadingRepos > 0 && readyRepos === 0,
      refreshing,
      loadedAt: loadedAtState.scope === scopeKey ? loadedAtState.at : null,
      reload,
      reloadNow,
      retryRepo,
    };
  }, [active, asksOpen, buckets, loadedAtState, openCountsState, projectId, refreshing, reload, reloadNow, repos, retryRepo, scopeKey, targetedRepos]);
}
