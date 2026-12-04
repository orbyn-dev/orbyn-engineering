import { GitPullRequest } from "lucide-react";
import { useState, type ComponentType } from "react";
import type { Thread } from "../../../api/types";
import { useAsync } from "../../../lib/useAsync";
import { PLANS, createPullRequestPlan, type Plan } from "../../../product/git/plans";
import { useWorkspace } from "../../../product/state/workspace";
import { Button, Field } from "../../../ui/controls";
import { ErrorState, Loading } from "../../../product/ui/states";
import { pullsApi, threadApi } from "../api";
import { PullDetail } from "./PullDetail";
import { PullPageHead } from "./PullDetailParts";

/** The git dialog of a thread's header. The shell hands it in: the panels feature already depends on this one, so it cannot be imported here. */
export type BranchGitDialog = ComponentType<{ thread: Thread; plan: Plan; initialTitle?: string; onClose(): void }>;

const PUSH_PLAN: Plan = PLANS.find((entry) => entry.label === "Push")!.plan;

const files = (count: number) => `${count} ${count === 1 ? "file" : "files"} changed`;

/**
 * The thread that works on this branch of this project, when there is one: it holds the drafted title and the checkout the dialog
 * acts on. Only a thread with its own worktree names its branch. A thread in the project checkout carries just a `cwd`, and the
 * client has no read of the branch that checkout is on, so matching it would offer to push whatever branch happens to be checked out.
 */
const useBranchThread = (projectId: string, branch: string): Thread | undefined =>
  useWorkspace((state) =>
    Object.values(state.threads).find((thread) => thread.project_id === projectId && thread.worktree?.branch === branch && !thread.lifecycle?.archived_at),
  );

/**
 * A branch with no pull request yet (`pr-detail-none`): the drafted title, what changed and whether origin has the branch. Open a
 * pull request and Push go through the git dialog the thread's header uses. A pull request that already comes from the branch
 * opens in its place.
 */
export function BranchNoPull({ projectId, branch, GitDialog }: { projectId: string; branch: string; GitDialog: BranchGitDialog }) {
  const detail = useAsync(`branch-detail:${projectId}:${branch}`, (signal) => pullsApi.branchDetail(projectId, branch, signal));
  const thread = useBranchThread(projectId, branch);
  const projectName = useWorkspace((state) => state.projects.data?.find((project) => project.id === projectId)?.name ?? "");
  const diff = useAsync(`branch-diff:${thread?.id ?? ""}`, (signal) => (thread ? threadApi.diff(thread.id, signal) : Promise.resolve([])));
  const [typed, setTyped] = useState<string | null>(null);
  const [acting, setActing] = useState<Plan | null>(null);

  const head = (sub: string) => <PullPageHead title={`No pull request for ${branch}`} sub={sub} />;
  if (detail.status === "loading") return <article className="pull-page" aria-label={`Branch ${branch}`}>{head(projectName)}<Loading label="Loading branch" rows={2} /></article>;
  if (detail.status === "error" && !detail.data) {
    return (
      <article className="pull-page" aria-label={`Branch ${branch}`}>
        {head(projectName)}
        <ErrorState title="Couldn't read the branch" failure={detail.error} onRetry={() => void detail.reloadNow()} />
      </article>
    );
  }
  const read = detail.data!;
  if (read.pull_request) return <PullDetail layout="page" projectId={projectId} number={Number(read.pull_request.number)} />;

  const title = typed ?? thread?.title ?? "";
  const rows = diff.data ?? [];
  const added = rows.reduce((sum, row) => sum + row.additions, 0);
  const deleted = rows.reduce((sum, row) => sum + row.deletions, 0);
  const pushed = read.remote_ref !== null;
  const counted = diff.status === "ready" && rows.length > 0;
  const summary = [counted ? `${files(rows.length)}, +${added} −${deleted}` : null, pushed ? "pushed" : "not pushed"].filter(Boolean).join(", ");
  return (
    <article className="pull-page" aria-label={`Branch ${branch}`}>
      {head(projectName)}
      <div className="pull-none">
        <span className="pull-none-summary">{summary[0]!.toUpperCase() + summary.slice(1)}.</span>
        {diff.status === "loading" ? <p className="muted" role="status">Reading what changed…</p> : null}
        {diff.status === "error" ? <ErrorState title="Couldn't read what changed" failure={diff.error} onRetry={() => void diff.reloadNow()} /> : null}
        {thread ? (
          <>
            <Field label="Title">{(props) => <input {...props} value={title} onChange={(event) => setTyped(event.target.value)} />}</Field>
            <div className="pull-none-actions">
              <Button tone="primary" icon={<GitPullRequest size={14} aria-hidden />} onClick={() => setActing(createPullRequestPlan())}>
                Open a pull request
              </Button>
              {pushed ? null : <Button tone="quiet" onClick={() => setActing(PUSH_PLAN)}>Push</Button>}
            </div>
          </>
        ) : (
          <p className="muted">No thread works on this branch here, so Orbyn has nothing to push it from.</p>
        )}
      </div>
      {acting && thread ? (
        <GitDialog
          thread={thread}
          plan={acting}
          initialTitle={title}
          onClose={() => {
            setActing(null);
            void detail.reloadNow();
          }}
        />
      ) : null}
    </article>
  );
}
