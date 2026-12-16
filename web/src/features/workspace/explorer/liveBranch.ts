import { useEffect, useRef } from "react";
import { followVcsBranch, type WorktreePair } from "../../../api/vcsBranch";
import type { Thread } from "../../../api/types";
import { useExplorer } from "./store";

/** The part of a thread that says which worktree it runs in. */
type ThreadRef = Pick<Thread, "id" | "project_id" | "lifecycle">;

// The explorer only lists active threads. Keep the saved branch while archived
// and resume the scoped lookup as soon as this conversation is restored.
const activeThreadId = (thread?: ThreadRef) => thread?.lifecycle?.archived_at ? "" : thread?.id ?? "";

/** The most worktrees one branch stream follows, as many as the explorer's own lease. */
const MOST = 32;

/** The worktrees the explorer holds that are checkouts of a Git repository, in a fixed order so the same set is the same stream. */
function pairsKey(worktrees: ReturnType<typeof useExplorer.getState>["worktrees"]): string {
  const pairs: WorktreePair[] = [];
  for (const [projectId, kept] of Object.entries(worktrees)) {
    // A folder outside Git and a folder that is gone are refused, and one refusal ends the whole stream.
    if (!kept.data || !kept.data.git) continue;
    for (const worktree of kept.data.worktrees) {
      if (worktree.read_only_reason !== "missing") pairs.push([projectId, worktree.id]);
    }
  }
  return JSON.stringify(pairs.sort((a, b) => (a[0] + a[1] < b[0] + b[1] ? -1 : 1)).slice(0, MOST));
}

/**
 * Keeps the explorer's worktrees current with their checkouts, however the branch changed: a stream event rewrites the branch
 * and HEAD the store holds. One stream per set of worktrees, shared by every caller; a stream that fails leaves the last branch.
 */
export function useBranchWatch(): void {
  const key = useExplorer((state) => pairsKey(state.worktrees));
  useEffect(() => followVcsBranch(JSON.parse(key) as WorktreePair[], (branch) => useExplorer.getState().applyBranch(branch)), [key]);
}

/**
 * The branch the thread's checkout is on now, or null until the explorer has read its worktree (the caller keeps the branch it
 * already had). A detached HEAD is its abbreviated commit, as the explorer's own row draws it. Follows the checkout live.
 */
export function useThreadBranch(thread: ThreadRef | undefined): string | null {
  const projectId = thread?.project_id ?? "";
  const threadId = activeThreadId(thread);
  const loaded = useExplorer((state) => state.worktrees[projectId] !== undefined);
  useEffect(() => {
    if (!loaded && threadId) void useExplorer.getState().loadWorktrees(projectId, { thread: threadId, quiet: true });
  }, [loaded, projectId, threadId]);
  useBranchWatch();
  return useExplorer((state) => {
    const found = state.worktrees[projectId]?.data?.worktrees.find((worktree) => worktree.threads.some((one) => one.id === threadId));
    return found ? (found.branch ?? (found.head || null)) : null;
  });
}

/**
 * Where the thread's checkout stands, HEAD included: a commit made outside the app moves it though the branch name stays. For
 * telling that what was read earlier is old; `useThreadBranch` is what is drawn. Null until the explorer has read the worktree.
 */
function useCheckoutPrint(thread: ThreadRef | undefined): string | null {
  const projectId = thread?.project_id ?? "";
  const threadId = activeThreadId(thread);
  return useExplorer((state) => {
    const found = state.worktrees[projectId]?.data?.worktrees.find((worktree) => worktree.threads.some((one) => one.id === threadId));
    return found ? JSON.stringify([found.branch, found.detached, found.head]) : null;
  });
}

/**
 * Runs `refresh` when what was read earlier no longer matches the thread's checkout: the checkout moved to another branch after
 * it was first seen, or the branch list (`listed`, its current branch) was read before an outside checkout and the first branch
 * seen differs from it. Each branch is acted on once, so a list that never names it cannot loop.
 */
export function useOnBranchChange(thread: ThreadRef | undefined, refresh: () => unknown, listed?: string | null): void {
  const branch = useThreadBranch(thread);
  const print = useCheckoutPrint(thread);
  const seen = useRef<string | null>(null);
  const handled = useRef<string | null>(null);
  const latest = useRef(refresh);
  latest.current = refresh;
  useEffect(() => {
    if (branch === null) return;
    const moved = seen.current !== null && seen.current !== print;
    const stale = listed !== undefined && listed !== branch && handled.current !== branch;
    seen.current = print;
    if (!moved && !stale) return;
    handled.current = branch;
    void latest.current();
  }, [branch, print, listed]);
}
