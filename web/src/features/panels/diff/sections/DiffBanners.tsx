import { CircleAlert, FileDiff as DiffIcon, GitPullRequest, Undo2 } from "lucide-react";
import type { BranchInfo, Thread } from "../../../../api/types";
import { createPullRequestPlan } from "../../../../product/git/plans";
import { Button } from "../../../../ui/controls";
import type { MenuItem } from "../../../../ui/Menu";
import { Presence } from "../../../../ui/Presence";
import { TrustRepo, type usePickedRepo } from "../../../repos";
import { openInEditor } from "../../files/openInEditor";
import { DIFF_SOURCES, type DiffSource } from "../ChangesHeader";
import { GitActionDialog } from "../GitActionDialog";
import { RestoreFilesDialog, type RestoreTurnIdentity } from "../RestoreFilesDialog";
import type { useHunkActions } from "../useHunkActions";
import { CappedMenu, NEAREST, Placeholders, pickerWidth } from "./DiffHelpers";
import type { FailedRepoDiff } from "./useDiffData";

export function DiffHunkAlerts({
  hunkActions,
  choice,
  projectId,
  trusting,
  setTrusting,
  onReload,
  onReloadRepos,
  pushToast,
}: {
  hunkActions: ReturnType<typeof useHunkActions>;
  choice: ReturnType<typeof usePickedRepo>;
  projectId: string;
  trusting: string | null;
  setTrusting: (repoId: string | null) => void;
  onReload: () => void;
  onReloadRepos: () => void;
  pushToast: (message: string) => void;
}) {
  return (
    <>
      {hunkActions.notice ? (
        <div className="hunk-banner" role="alert">
          <CircleAlert size={14} aria-hidden />
          <span><b>{hunkActions.notice.title}</b> {hunkActions.notice.detail}</span>
          {hunkActions.notice.untrusted && (hunkActions.notice.untrusted.repoId !== null || choice.multi) ? (
            <Button small onClick={() => setTrusting(hunkActions.notice?.untrusted?.repoId ?? choice.primary?.repo_id ?? projectId)}>Trust repository…</Button>
          ) : null}
          <Button small onClick={() => { hunkActions.clearNotice(); onReload(); }}>{hunkActions.notice.action}</Button>
        </div>
      ) : null}
      {hunkActions.reverted ? (
        <div className="hunk-toast" role="status">
          <span>Hunk reverted in {hunkActions.reverted.path}.</span>
          <span className="ta">
            <Button small tone="quiet" onClick={() => void hunkActions.undo()}>Undo · {hunkActions.reverted.seconds} s</Button>
            <Button small tone="quiet" onClick={hunkActions.dismissReverted}>Dismiss</Button>
          </span>
        </div>
      ) : null}
      {trusting ? (
        <TrustRepo
          projectId={projectId}
          repoId={trusting}
          name={choice.repos.find((one) => one.repo_id === trusting)?.name ?? "This repository"}
          onClose={() => setTrusting(null)}
          onDone={() => { hunkActions.clearNotice(); onReloadRepos(); onReload(); pushToast("Trusted. Try the change again."); }}
        />
      ) : null}
    </>
  );
}

export function DiffPickerMenu({
  pickerAt,
  pickerItems,
  source,
  pairBranches,
  onClose,
}: {
  pickerAt: { x: number; y: number } | null;
  pickerItems: MenuItem[];
  source: DiffSource;
  pairBranches: BranchInfo[] | null;
  onClose: () => void;
}) {
  return (
    <Presence>
      {pickerAt && pickerItems.length > 0 && (source === "turn" || source === "commit") ? (
        <CappedMenu
          x={pickerAt.x}
          y={pickerAt.y}
          label={source === "turn" ? "Turn" : "Commit"}
          heading={source === "turn" ? "Turns in this thread" : `Commits on ${pairBranches?.find((branch) => branch.current)?.name ?? "this branch"}`}
          minWidth={pickerWidth(source)}
          items={pickerItems}
          onClose={onClose}
        />
      ) : null}
    </Presence>
  );
}

export function DiffEmptyOrError({
  loading,
  untrusted,
  failed,
  errorMessage,
  scopeLabel,
  source,
  onReload,
  onSource,
}: {
  loading: boolean;
  untrusted: boolean;
  failed: boolean;
  errorMessage?: string;
  scopeLabel: string;
  source: DiffSource;
  onReload: () => void;
  onSource: (next: DiffSource) => void;
}) {
  if (loading) return <Placeholders />;
  if (untrusted) {
    return (
      <div className="x2empty">
        <DiffIcon size={22} aria-hidden />
        <h4>Untrusted folder</h4>
      </div>
    );
  }
  if (failed) {
    const detail = errorMessage && errorMessage !== "Couldn’t read the changes." ? ` ${errorMessage}` : "";
    return (
      <div className="x2banner err" role="alert" title={errorMessage}>
        <span>Couldn’t read the changes.{detail}</span>
        <Button small tone="quiet" onClick={onReload}>Try again</Button>
      </div>
    );
  }
  return (
    <div className="x2empty">
      <DiffIcon size={22} aria-hidden />
      <h4>No {scopeLabel.toLowerCase()} changes</h4>
      <button type="button" className="linkish" onClick={() => onSource(NEAREST[source])}>
        Show {DIFF_SOURCES.find((entry) => entry.id === NEAREST[source])?.label} changes
      </button>
    </div>
  );
}

export function DiffPartialReadBanner({
  failedRepos,
  onRetry,
}: {
  failedRepos: readonly FailedRepoDiff[];
  onRetry: () => void;
}) {
  if (failedRepos.length === 0) return null;
  const names = failedRepos.map((repo) => repo.name).join(", ");
  const details = failedRepos.map((repo) => `${repo.name}: ${repo.message}`).join("\n");
  const detail = failedRepos.length === 1 && failedRepos[0]?.message ? ` ${failedRepos[0].message}` : "";
  return (
    <div className="x2banner err" role="alert" title={details}>
      <span>{`Couldn’t read changes for ${names}.${detail}`}</span>
      <Button small tone="quiet" onClick={onRetry}>Retry</Button>
    </div>
  );
}

export function DiffConflictBanner({ conflicts, threadId }: { conflicts: number; threadId: string }) {
  if (conflicts <= 0) return null;
  return (
    <div className="x2banner">
      <span>{conflicts === 1 ? "Merge conflict in 1 file." : `Merge conflict in ${conflicts} files.`} Resolve them in the editor, then refresh.</span>
      <span className="sp" />
      <Button small tone="quiet" onClick={() => void openInEditor(threadId, ".")}>Open in External Editor</Button>
    </div>
  );
}

export function DiffFooterAndDialogs({
  foot,
  source,
  latestRun,
  offerPull,
  restoreTarget,
  openRestore,
  closeRestore,
  restoreNotice,
  restoreInvalidated,
  restoreVerifying,
  restoreFallbackFocus,
  creating,
  creatingRepo,
  openCreating,
  closeCreating,
  threadId,
  thread,
}: {
  foot: boolean;
  source: DiffSource;
  latestRun: string | null;
  offerPull: boolean;
  restoreTarget: RestoreTurnIdentity | null;
  openRestore: () => void;
  closeRestore: () => void;
  restoreNotice: string | null;
  restoreInvalidated: string | null;
  restoreVerifying: boolean;
  restoreFallbackFocus?: () => HTMLElement | null;
  creating: boolean;
  creatingRepo: { id: string | undefined; name: string } | undefined;
  openCreating: () => void;
  closeCreating: () => void;
  threadId: string;
  thread: Thread | undefined;
}) {
  return (
    <>
      {foot ? (
        <div className="x2foot">
          {source === "turn" && latestRun ? (
            <Button small tone="quiet" icon={<Undo2 size={14} aria-hidden />} onClick={openRestore}>
              Restore files to before this response
            </Button>
          ) : null}
          {offerPull ? (
            <Button small tone="quiet" icon={<GitPullRequest size={14} aria-hidden />} onClick={openCreating}>
              Create pull request
            </Button>
          ) : null}
        </div>
      ) : null}
      {restoreTarget ? (
        <RestoreFilesDialog
          threadId={threadId}
          runId={restoreTarget.runId}
          turnLabel={restoreTarget.turnLabel}
          summary={restoreTarget.summary}
          notice={restoreNotice}
          invalidatedReason={restoreInvalidated}
          verifying={restoreVerifying}
          fallbackFocus={restoreFallbackFocus}
          onClose={closeRestore}
        />
      ) : null}
      {creating && thread ? <GitActionDialog thread={thread} plan={createPullRequestPlan()} repo={creatingRepo} onClose={closeCreating} /> : null}
    </>
  );
}
