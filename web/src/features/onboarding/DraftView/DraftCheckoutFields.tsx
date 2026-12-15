import { Folder, GitBranch } from "lucide-react";
import type { Ref } from "react";

/** The selected checkout and the branch inputs for a new worktree. */
export function DraftCheckoutFields({ git, checkoutButton, onChoose, worktree, reused, branch, setWorktree, baseBranch, setBaseBranch }: {
  git: boolean;
  checkoutButton: Ref<HTMLButtonElement>;
  onChoose(button: HTMLButtonElement): void;
  worktree: string | null;
  reused: string | null;
  branch: string | null;
  setWorktree(value: string): void;
  baseBranch: string;
  setBaseBranch(value: string): void;
}) {
  return <>
    <div>
      <dt className="sr-only">Checkout</dt>
      <dd>
        {git ? (
          <button
            ref={checkoutButton}
            type="button"
            className="context-action"
            aria-haspopup="menu"
            onClick={(event) => onChoose(event.currentTarget)}
          >
            <Folder size={12} strokeWidth={1.5} aria-hidden />
            {worktree === null ? "Current checkout" : worktree === reused ? "This worktree" : "New worktree"}
          </button>
        ) : (
          // Worktrees need Git, so a plain folder offers no choice.
          <span title="Worktrees need a Git repository">
            <Folder size={12} strokeWidth={1.5} aria-hidden />
            This folder
          </span>
        )}
      </dd>
    </div>
    {worktree === null && branch ? (
      <div>
        <dt className="sr-only">Branch</dt>
        <dd>
          <GitBranch size={12} strokeWidth={1.5} aria-hidden />
          {branch}
        </dd>
      </div>
    ) : null}
    {worktree !== null ? (
      <div>
        <dt className="sr-only">Worktree purpose</dt>
        <dd>
          <GitBranch size={12} strokeWidth={1.5} aria-hidden />
          {worktree === reused ? (
            worktree
          ) : (
            <input
              className="worktree-purpose"
              aria-label="Worktree purpose"
              placeholder="purpose"
              value={worktree}
              spellCheck={false}
              onChange={(event) => setWorktree(event.target.value)}
            />
          )}
        </dd>
      </div>
    ) : null}
    {worktree !== null && worktree !== reused ? (
      <div>
        <dt className="sr-only">Base branch</dt>
        <dd>
          <input
            className="worktree-purpose"
            aria-label="Base branch"
            placeholder="from default"
            value={baseBranch}
            spellCheck={false}
            onChange={(event) => setBaseBranch(event.target.value)}
          />
        </dd>
      </div>
    ) : null}
  </>;
}
