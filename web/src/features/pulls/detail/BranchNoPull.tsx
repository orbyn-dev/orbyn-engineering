import { GitPullRequest } from "lucide-react";
import { useState } from "react";
import type { BranchAction } from "../../../generated/BranchAction";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { useWorkspace } from "../../../product/state/workspace";
import { Button, Field } from "../../../ui/controls";
import { ErrorState, Loading } from "../../../product/ui/states";
import { pullsApi } from "../api";
import { PullDetail } from "./PullDetail";
import { PullPageHead } from "./PullDetailParts";

const files = (count: number) => `${count} ${count === 1 ? "file" : "files"} changed`;

/**
 * A branch with no pull request yet (`pr-detail-none`): the drafted title, what changed and whether origin has the branch. All of it
 * comes from the branch itself, and Open a pull request and Push act on the branch through the service, so no thread has to work
 * on it. A pull request that already comes from the branch opens in its place.
 */
export function BranchNoPull({ projectId, branch }: { projectId: string; branch: string }) {
  const detail = useAsync(`branch-detail:${projectId}:${branch}`, (signal) => pullsApi.branchDetail(projectId, branch, signal));
  const projectName = useWorkspace((state) => state.projects.data?.find((project) => project.id === projectId)?.name ?? "");
  const [typed, setTyped] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);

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

  const title = typed ?? read.title;
  const pushed = read.remote_ref !== null;
  const changes = read.changes && read.changes.files > 0 ? read.changes : null;
  const summary = [changes ? `${files(changes.files)}, +${changes.additions} −${changes.deletions}` : null, pushed ? "pushed" : "not pushed"].filter(Boolean).join(", ");
  const act = async (body: BranchAction) => {
    setBusy(true);
    setProblem(null);
    try {
      const done = await pullsApi.branchAction(projectId, body);
      const failed = done.phases.find((phase) => !phase.ok);
      if (failed) setProblem(failed.message ?? "That did not work.");
    } catch (failure) {
      setProblem(toFailure(failure).message);
    } finally {
      setBusy(false);
    }
    // A push moves the remote ref, and a pull request makes the page its detail: read the branch again either way.
    void detail.reloadNow();
  };
  return (
    <article className="pull-page" aria-label={`Branch ${branch}`}>
      {head(projectName)}
      <div className="pull-none">
        <span className="pull-none-summary">{summary[0]!.toUpperCase() + summary.slice(1)}.</span>
        <Field label="Title">{(props) => <input {...props} value={title} onChange={(event) => setTyped(event.target.value)} />}</Field>
        <div className="pull-none-actions">
          <Button
            tone="primary"
            icon={<GitPullRequest size={14} aria-hidden />}
            disabled={busy}
            onClick={() => void act({ branch, push: !pushed, pull_request: { title, body: "" } })}
          >
            Open a pull request
          </Button>
          {pushed ? null : (
            <Button tone="quiet" disabled={busy} onClick={() => void act({ branch, push: true })}>
              Push
            </Button>
          )}
        </div>
        {problem ? (
          <p className="field-error" role="alert">
            {problem}
          </p>
        ) : null}
      </div>
    </article>
  );
}
