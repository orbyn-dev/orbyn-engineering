import { createContext, useContext, type ReactNode } from "react";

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
