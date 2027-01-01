import type { PullRequest } from "../../../api/types";

/**
 * One repository of a thread as the pull request chip reads and labels it. A thread in one repository has a
 * single primary repository with no name: its rows look exactly as they did before repositories existed.
 */
export interface PullRepo {
  /** The `repo_id` its reads and writes carry; absent for the primary repository, which sends no parameter. */
  id?: string;
  /** The repository's own `repo_id` (present on multi-repository entries, including position 0). */
  repoId?: string;
  /** Project-scoped PR `repo` param (`undefined` when `repo_id === projectId`, explicit otherwise including position 0). */
  detailRepoId?: string;
  /** The repository's name, drawn on its rows only when the thread works in more than one repository. */
  name?: string;
  /** The thread's primary repository (`repos[0]`, position 0): no `repo_id` is sent for it. */
  primary: boolean;
}

/** The `repo` param for project-scoped PR routes: omits `projectId`, keeps any other repo including position-0 `A`. */
export function projectPullRepoId(
  repo: { id?: string; repoId?: string },
  projectId: string,
): string | undefined {
  const logical = repo.repoId ?? repo.id;
  return logical && logical !== projectId ? logical : undefined;
}

/** One linked pull request with the repository it belongs to. */
export interface PullRow {
  pull: PullRequest;
  repo: PullRepo;
}

/** The repository list a thread in one repository (or an ordinary thread) reads as: one unnamed primary. */
export const PRIMARY_REPO: PullRepo = { primary: true };

/** The key a repository's watches, failures and mergeable states are kept under. */
export const repoKey = (repo: PullRepo) => (repo.primary ? "" : (repo.id ?? ""));

/** React and the list use this: two repositories may both link a #12. */
export const rowKey = (row: PullRow) => `${repoKey(row.repo)}:${row.pull.number}`;

/** The primary keeps the number alone, so a thread in one repository keeps its old keys. */
export const mergeableKey = (repo: PullRepo, number: number) => (repo.primary ? String(number) : `${repoKey(repo)}:${number}`);

/**
 * Rows in repository order and, within a repository, by number ascending. A row of a repository that is no longer
 * in the list keeps its place after the repositories the thread still works in, so a stale read cannot drop it.
 */
export function orderRows(repos: readonly PullRepo[], rows: readonly PullRow[]): PullRow[] {
  const byRepo = new Map<string, PullRow[]>();
  for (const row of rows) {
    const key = repoKey(row.repo);
    const held = byRepo.get(key);
    if (held) held.push(row);
    else byRepo.set(key, [row]);
  }
  const ordered: PullRow[] = [];
  for (const repo of repos) {
    const key = repoKey(repo);
    const held = byRepo.get(key);
    if (!held) continue;
    held.sort((a, b) => a.pull.number - b.pull.number);
    ordered.push(...held.map((row) => ({ ...row, repo })));
    byRepo.delete(key);
  }
  for (const held of byRepo.values()) {
    held.sort((a, b) => a.pull.number - b.pull.number);
    ordered.push(...held);
  }
  return ordered;
}
