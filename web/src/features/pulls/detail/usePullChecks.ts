import { useRef } from "react";
import type { PullCheck, PullRequest } from "../../../api/types";
import { useAsync } from "../../../lib/useAsync";
import { pullsIn } from "../api";
import { pullChanged } from "../model/pullTopics";
import { repoPart, usePullRepo } from "./pullRepo";

/** The service caches checks by PR number, while the page needs evidence for one displayed commit. */
export function usePullChecks(projectId: string, number: number, enabled: boolean, onStale: () => void, scopedHead?: string) {
  const repoId = usePullRepo();
  const scoped = scopedHead !== undefined;
  const key = `pull-checklist:${projectId}${repoPart(repoId)}:${number}:${scopedHead ?? "legacy"}`;
  const loaded = useRef<string | null>(null);
  const result = useAsync(key, async (signal, how) => {
    const api = pullsIn(repoId);
    const rows = scoped
      ? await api.checks(projectId, number, signal, undefined, how.force || loaded.current !== key, scopedHead || undefined)
      : await api.checks(projectId, number, signal);
    if (!signal.aborted) loaded.current = key;
    return { key, rows };
  }, { enabled, fresh: scoped, refreshOn: pullChanged(projectId, number) });
  // A changed key renders once before useAsync's effect clears the previous result.
  const changing = result.data !== null && result.data.key !== key;
  return {
    data: changing ? null : result.data?.rows ?? null,
    status: changing ? "loading" as const : result.status,
    error: changing ? null : result.error,
    reloadNow: result.reloadNow,
    reload: scoped && result.error?.code === "pull_head_changed" ? onStale : scoped ? result.reloadNow : result.reload,
  };
}

/** Optional Azure policies are still visible in the check list, but never gate merging. */
export function withCurrentChecks(pull: PullRequest, rows: PullCheck[] | null): PullRequest {
  const required = rows?.filter((row) => row.blocking !== false);
  if (!required?.length) return { ...pull, checks: undefined, checks_state: null };
  const failures = required.filter((row) => row.state === "fail");
  const running = required.filter((row) => row.state === "pending").length;
  const passing = required.filter((row) => row.state === "pass").length;
  return {
    ...pull,
    checks_state: failures.length ? "fail" : running ? "pending" : passing ? "pass" : null,
    checks: { total: required.length, passing, running, failing: failures.length, failing_names: failures.slice(0, 20).map((row) => row.name) },
  };
}
