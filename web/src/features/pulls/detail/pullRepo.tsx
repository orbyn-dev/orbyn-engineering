import { createContext, useContext, useRef, type ReactNode } from "react";
import type { PullFile } from "../../../api/types";
import { useAsync, type AsyncOptions, type LoadContext } from "../../../lib/useAsync";
import { pullsApi, pullsIn } from "../api";

/**
 * Which repository of the project the open pull request is in: a number belongs to one repository, so a
 * project with several can have a #7 in each. Absent is the project's own repository, which sends nothing,
 * so a project with one is unchanged. The detail page's parts read it here instead of each taking a prop.
 */
const PullRepo = createContext<string | undefined>(undefined);

export function PullRepoScope({ repoId, children }: { repoId?: string; children: ReactNode }) {
  return <PullRepo.Provider value={repoId}>{children}</PullRepo.Provider>;
}

export const usePullRepo = () => useContext(PullRepo);

/** The part of a read's cache key that tells one repository's pull request from another's of the same number. */
export const repoPart = (repoId?: string) => (repoId ? `@${repoId}` : "");

/** The service cache is keyed by pull number. Read the forge for a new head or an explicit retry,
 * but retain the service's write-through copy immediately after a viewed mark. */
export function useFileReader(projectId: string, number: number, head?: string, expectedHead?: string) {
  const repoId = usePullRepo();
  const identity = head || expectedHead ? JSON.stringify([projectId, repoId, number, head, expectedHead]) : null;
  const loaded = useRef<string | null>(null);
  return async (signal: AbortSignal, how: LoadContext) => {
    const api = pullsIn(repoId);
    const force = how.force || loaded.current !== identity;
    const files = expectedHead
      ? await api.files(projectId, number, signal, undefined, force, expectedHead)
      : force
      ? await api.files(projectId, number, signal, undefined, true)
      : await api.files(projectId, number, signal);
    if (!signal.aborted) loaded.current = identity;
    return files;
  };
}

/** Never render the previous revision during the render before useAsync resets its key. */
export function useFileList(key: string, load: (signal: AbortSignal, how: LoadContext) => Promise<PullFile[]>, options: AsyncOptions) {
  const result = useAsync(key, async (signal, how) => ({ key, rows: await load(signal, how) }), options);
  const { reload, reloadNow } = result;
  if (result.status === "error") return { status: "error" as const, data: null, error: result.error, reload, reloadNow };
  if (result.data?.key !== key) return { status: "loading" as const, data: null, error: null, reload, reloadNow };
  return { status: "ready" as const, data: result.data.rows, error: null, reload, reloadNow };
}

/** Resolves the repository name when a project has several repositories or `repoId` is scoped (`pull-detail-repo`). */
export function usePullRepoName(projectId: string, repoId: string | undefined, enabled: boolean): string | null {
  const read = useAsync(`pull-project-repos:${projectId}:${enabled}`, (signal) =>
    enabled ? pullsApi.projectRepos(projectId, signal) : Promise.resolve([]),
  );
  const repos = read.data ?? [];
  if (repos.length <= 1 && repoId === undefined) return null;
  return repos.find((entry) => (repoId ? entry.id === repoId : entry.primary))?.name ?? null;
}

/** Appends the repository-only merge/review sentence (`pull-detail-repo`) when inside a multi-repository project. */
export function withRepoMergeHint(
  gate: { enabled: boolean; hint: string; tip?: string },
  repoName: string | null,
  hasLinkedThreads = false,
): { enabled: boolean; hint: string; tip?: string } {
  if (!repoName) return gate;
  const note = hasLinkedThreads
    ? `Merge and Review act on ${repoName} only; the other repositories\u2019 pull requests in this thread are not touched.`
    : `Merge and Review act on ${repoName} only.`;
  const base = gate.hint.trim();
  const prefix = base ? (/[.!?…]$/.test(base) ? base : `${base}.`) : "";
  return { ...gate, hint: prefix ? `${prefix} ${note}` : note };
}
