import { toFailure } from "../../../lib/useAsync";
import { useUi, type FileTarget } from "../../../product/state/ui";
import { api } from "../api";
import { openInEditor, openThreadFileInCode } from "../files/openInEditor";

/**
 * The checkout-relative path of a file the diff names from the repository's root, or null when the
 * checkout doesn't hold it. `repoId` names one repository of a multi-repository thread, so the
 * service resolves the path in that repository's worktree; absent is its primary repository.
 */
export async function checkoutPath(threadId: string, cwd: string, path: string, signal?: AbortSignal, repoId?: string) {
  const resolved = await api.resolveThreadPath(threadId, { path, basis: "repository", cwd, ...(repoId === undefined ? {} : { repo_id: repoId }) }, signal);
  return resolved.checkout_path;
}

/**
 * Opens a changed file in Code mode (`code`), an external OS editor (`editor`), or a side-panel tab (`tab`).
 * `repoId` names another repository of a multi-repository thread; `primaryRepoId` names the primary repository.
 */
export async function openChanged(
  threadId: string,
  cwd: string,
  path: string,
  how: "code" | "editor" | "tab",
  repoId?: string,
  primaryRepoId?: string,
  signal?: AbortSignal,
) {
  try {
    if (how === "code") {
      await openThreadFileInCode(threadId, path, { cwd, repoId, basis: "repository", signal });
      return;
    }
    const inside = await checkoutPath(threadId, cwd, path, signal, repoId);
    if (signal?.aborted) return;
    if (inside === null && repoId === undefined) {
      useUi.getState().pushToast("Couldn't open it. That file is outside this thread's folder.");
      return;
    }
    const target = inside ?? path;
    if (how === "tab" || repoId !== undefined || primaryRepoId !== undefined) {
      const tab: FileTarget =
        primaryRepoId !== undefined ? { kind: "thread", path: target, repoId: primaryRepoId, primary: true }
          : repoId !== undefined ? { kind: "thread", path: target, repoId }
            : { kind: "thread", path: target };
      useUi.getState().openFileTab(tab);
    } else await openInEditor(threadId, target, undefined, undefined, signal);
  } catch (failure) {
    if (signal?.aborted) return;
    if (repoId !== undefined) useUi.getState().openFileTab({ kind: "thread", path, repoId });
    else useUi.getState().pushToast(`Couldn't open it. ${toFailure(failure).message}`);
  }
}

