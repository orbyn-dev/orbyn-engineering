import type { VcsBranch } from "../generated/VcsBranch";
import { followTopic } from "./streamHub";

const RETRY_BASE_MS = 3000;
const RETRY_MAX_MS = 60_000;

/** A project and one of its worktrees, as the service names them. */
export type WorktreePair = readonly [projectId: string, worktreeId: string];

/** The topic of one set of worktrees on the window's shared stream: `vcs-branch:<json [[project, worktree], ...]>`. */
export const vcsBranchTopic = (pairs: readonly WorktreePair[]) => `vcs-branch:${JSON.stringify(pairs)}`;

const isBranch = (value: unknown): value is VcsBranch =>
  typeof value === "object" && value !== null
  && "project_id" in value && typeof value.project_id === "string"
  && "worktree_id" in value && typeof value.worktree_id === "string"
  && "branch" in value && (value.branch === null || typeof value.branch === "string")
  && "head" in value && typeof value.head === "string"
  && "detached" in value && typeof value.detached === "boolean";

/**
 * Follows where each of these worktrees' checkout stands (branch or detached HEAD) on the window's shared stream: the first
 * frame per worktree is its state now, a later one follows each change made inside or outside the app. A watch the service says
 * is gone is followed again after a backoff; a refusal is not retried. A service with no shared stream has no such feed, so
 * nothing follows and the caller keeps what it reads. Returns a stop function.
 */
export function followVcsBranch(pairs: readonly WorktreePair[], onBranch: (branch: VcsBranch) => void): () => void {
  if (pairs.length === 0) return () => undefined;
  let stopHub: (() => void) | undefined;
  let retry: ReturnType<typeof setTimeout> | undefined;
  let stopped = false;
  let failures = 0;
  const connect = () => {
    retry = undefined;
    if (stopped || stopHub) return;
    stopHub = followTopic(
      vcsBranchTopic(pairs),
      {
        frames: (events) => events.forEach((event) => { if (isBranch(event)) onBranch(event); }),
        status: (status) => {
          if (status === "live") failures = 0;
        },
        closed: (reason) => {
          stopHub = undefined;
          failures += 1;
          if ((reason !== "gone" && reason !== "unavailable") || stopped) return;
          retry = setTimeout(connect, Math.min(RETRY_BASE_MS * 2 ** (failures - 1), RETRY_MAX_MS));
        },
      },
      () => () => undefined,
    );
  };
  connect();
  return () => {
    stopped = true;
    if (retry !== undefined) clearTimeout(retry);
    stopHub?.();
    stopHub = undefined;
  };
}
