import { createContext, useContext, type ReactNode } from "react";
import { useAsync } from "../../../lib/useAsync";
import { pullsApi } from "../api";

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
): { enabled: boolean; hint: string; tip?: string } {
  if (!repoName) return gate;
  const note = `Merge and Review act on ${repoName} only; the other repositories\u2019 pull requests in this thread are not touched.`;
  return { ...gate, hint: gate.hint ? `${gate.hint} ${note}` : note };
}
