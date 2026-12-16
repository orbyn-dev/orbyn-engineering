import type { TaskFolder } from "../../generated/TaskFolder";

/** Task folders contain sibling checkouts. A repository name must identify exactly one trusted child. */
export function taskCheckout(folder: TaskFolder | null, cwd: string, repoId: string) {
  if (!folder || folder.root !== cwd || !repoId) return;
  const matches = folder.repos.filter(repo => repo.repo_id === repoId);
  const repo = matches[0];
  if (matches.length !== 1 || !repo?.trusted || !repo.name || repo.name === "." || repo.name === ".." ||
    /[\\/:]/.test(repo.name) || repo.name.includes("\0") || folder.repos.some(other => other !== repo && other.name === repo.name)) return;
  return { path: folder.root.replace(/[\\/]+$/, "") + "/" + repo.name, name: repo.name };
}
