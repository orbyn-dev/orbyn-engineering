import { Folder, GitBranch, ShieldOff } from "lucide-react";
import type { EngineStatus, PermissionMode, Thread } from "../../../api/types";
import { ACCESS } from "../../../product/composer/access";
import { UnmanagedLabel } from "../../../product/engines/UnmanagedLabel";
import { isUnmanaged } from "../../../product/engines/unmanaged";
import type { AccessView, useTraitsMenu } from "./chips/ComposerTraits";

/** The checkout, branch and access row under the composer. */
export function ComposerContext({
  thread,
  hidden,
  branch,
  branchPending,
  engine,
  access,
  accessView,
  busy,
  traits,
}: {
  thread: Thread;
  hidden: boolean;
  branch: string | null;
  branchPending: boolean;
  engine: EngineStatus | null;
  access: PermissionMode;
  accessView: AccessView;
  busy: boolean;
  traits: Pick<ReturnType<typeof useTraitsMenu>, "openAt">;
}) {
  const AccessIcon = ACCESS[access].icon;
  const unmanaged = isUnmanaged(engine);
  return (
    <div className="composer-context" hidden={hidden}>
      <dl>
        <div title={thread.cwd}>
          <dt className="sr-only">Checkout</dt>
          <dd>
            <Folder size={12} aria-hidden />
            {thread.worktree ? "Worktree" : "Current checkout"}
          </dd>
        </div>
        {branch ? (
          <div>
            <dt className="sr-only">Branch</dt>
            <dd title={branch}>
              <GitBranch size={12} aria-hidden />
              <span className="composer-context-branch">{branch}</span>
            </dd>
          </div>
        ) : branchPending ? (
          <div className="composer-branch-pending" aria-hidden>
            <dd>
              <GitBranch size={12} aria-hidden />
              main
            </dd>
          </div>
        ) : null}
      </dl>
      <dl>
        <div>
          <dt className="sr-only">Access</dt>
          <dd className={unmanaged ? "tone-warn" : undefined}>
            {unmanaged ? (
              <UnmanagedLabel engine={engine} variant="text" icon={<ShieldOff size={12} aria-hidden />} note />
            ) : (
              <button
                type="button"
                className="context-action"
                aria-haspopup="menu"
                aria-label={`Permissions: ${accessView.label}`}
                title={accessView.locked ?? undefined}
                data-dimmed={accessView.dimmed || undefined}
                disabled={busy || !thread.lifecycle || !!accessView.locked}
                onClick={(event) => traits.openAt(event.currentTarget, true)}
              >
                <AccessIcon size={12} aria-hidden />
                {accessView.label}
              </button>
            )}
          </dd>
        </div>
      </dl>
    </div>
  );
}
