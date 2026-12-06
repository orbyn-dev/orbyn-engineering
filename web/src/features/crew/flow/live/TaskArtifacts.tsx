import { useState } from "react";
import type { FlowArtifact } from "../../../../generated/FlowArtifact";
import type { FlowCheck } from "../../../../generated/FlowCheck";
import type { FlowTaskArtifacts } from "../../../../generated/FlowTaskArtifacts";
import { Empty, ErrorState, Loading } from "../../../../product/ui/states";
import { Button } from "../../../../ui/controls";
import { checkName, plain, shortCommit } from "./model";
import { TaskArtifactDiff } from "./TaskArtifactDiff";
import { useTaskArtifacts } from "./useFlow";
import "./flow-live.css";

/** A field this read does not carry: the chip says Planned and its tooltip names the read that would. */
const Planned = ({ why }: { why: string }) => (
  <span className="fv-label fv-plan" title={why}>Planned</span>
);

/** Why there is no diff: the read's own three fixed reasons, in the person's words. */
const DIFF_ABSENT: Record<string, string> = {
  no_checkout: "This task has no checkout, so there is no change to read.",
  no_base: "The commit this task started from is not recorded, so there is no change to read.",
  unreadable: "The checkout could not be read this time; ask again.",
};

const noDiff = (reason: string | null | undefined): string =>
  (reason ? DIFF_ABSENT[reason] : undefined) ?? "There is no change to read.";

/**
 * A row pinned to `pinned` is stale once the checkout has moved on to a different `head`. Only a real, differing head
 * marks one: with no head served (`head_absent`), or a row with no commit, nothing is claimed — the read never says the
 * checkout moved, only which commit it is on, so an absent head is "unknown", not "stale".
 */
const isStale = (pinned: string | null | undefined, head: string | null | undefined): boolean =>
  !!head && !!pinned && pinned !== head;

/** The mark a stale row carries: the commit it is pinned to no longer matches the checkout's head. */
const StaleMark = ({ head }: { head: string }) => (
  <span className="fv-label fv-stale" title={`The checkout has moved on to ${shortCommit(head)}; this is pinned to an earlier commit.`}>Stale</span>
);

/**
 * The artifacts view of one Flow task (Crew Designs, frame `flow-artifacts`): the checks the build under way ran, the
 * artifacts those rows named and the change the checks read, pinned to the commit the task started from. Each value comes
 * from `GET /api/crew/flow/tasks/{id}/artifacts`; a field the read does not carry stays Planned with the read that would,
 * and a brief, findings or pull request is never filled in from another read. Read only: nothing is written.
 */
export function TaskArtifacts({ id, name, onBack }: { id: string; name?: string; onBack(): void }) {
  const [showDiff, setShowDiff] = useState(false);
  const read = useTaskArtifacts(id);
  const missing = read.error?.status === 404;
  if (showDiff) {
    return <TaskArtifactDiff id={id} name={name} onBack={() => setShowDiff(false)} />;
  }
  return (
    <section className="fv-body fv-zoom" aria-label="Artifacts">
      <div className="fv-crumb">
        <Button small onClick={onBack}>Task</Button>
        <h2 tabIndex={-1} data-page-title>Artifacts</h2>
        {name ? <span className="fv-muted">{name}</span> : null}
      </div>
      {read.status === "loading" ? <Loading label="Reading the task’s artifacts" rows={4} /> : null}
      {read.status === "error" && !read.data ? (
        missing ? (
          <>
            <Empty title="This service has no artifacts read" />
            <p className="fv-muted">The checks, the artifacts they named and the change they read stay Planned.</p>
          </>
        ) : (
          <ErrorState title="Can’t read this task’s artifacts" failure={read.error} onRetry={() => void read.reload()} />
        )
      ) : null}
      {read.data ? <ArtifactsBody read={read.data} onOpenDiff={() => setShowDiff(true)} /> : null}
    </section>
  );
}

/** The frame's five artifacts and its rules, as far as this read carries them. */
function ArtifactsBody({ read, onOpenDiff }: { read: FlowTaskArtifacts; onOpenDiff(): void }) {
  const head = read.head ?? null;
  return (
    <>
      {read.truncated ? <p className="fv-note" role="note">A list was cut at this read’s cap; the newest are shown.</p> : null}
      <div className="fv-two">
        <section className="fv-box" aria-label="Brief">
          <h3>Brief</h3>
          <p className="fv-muted">
            The brief and the route are on the task view. <Planned why="The artifacts read carries the checks, the artifacts and the change, never the brief" />
          </p>
        </section>
        <DiffCard read={read} onOpenDiff={onOpenDiff} />
        <ChecksCard checks={read.checks} head={head} finished={read.finished} />
        <section className="fv-box" aria-label="Findings">
          <h3>Findings · Code review → Security review</h3>
          <p className="fv-muted">
            The findings are on the task view. <Planned why="The artifacts read carries no findings" />
          </p>
        </section>
        <section className="fv-box" aria-label="Pull request">
          <h3>PR · after the PR opens</h3>
          <p className="fv-muted">
            The Run page carries the pull request a task made. <Planned why="The artifacts read carries no pull request" />
          </p>
        </section>
        <section className="fv-box" aria-label="Rules for every artifact">
          <h3>Rules for every artifact</h3>
          <p>Pinned to a commit. Reviewers are given the diff, the purpose and the check results; not the author’s transcript or verdict.</p>
          <p className="fv-muted">
            {read.head
              ? <>Stale when the commit moves on, and marked so: the checkout is on <code className="fv-path">{shortCommit(read.head)}</code>, and a check that ran on an earlier commit carries a Stale mark.</>
              : <>Stale when the commit moves on, and marked so. <span className="fv-label fv-plan" title="The read did not report the checkout’s head this time, so no row can be marked stale">Head not read</span></>}
          </p>
        </section>
      </div>
    </>
  );
}

/** The change the checks read: the base commit it is pinned to and its counts. Its author and branch are served, as names; its lease is not, and no patch is. */
function DiffCard({ read, onOpenDiff }: { read: FlowTaskArtifacts; onOpenDiff(): void }) {
  const diff = read.diff;
  return (
    <section className="fv-box" aria-label="Diff">
      <h3>Diff · Build → Checks</h3>
      {diff ? (
        <dl>
          <dt>Pinned to</dt>
          <dd><code className="fv-path">{shortCommit(diff.base)}</code></dd>
          <dt>Changed</dt>
          <dd>{diff.files_total} {diff.files_total === 1 ? "file" : "files"} · +{diff.added} −{diff.removed}</dd>
        </dl>
      ) : (
        <p className="fv-muted">{noDiff(read.diff_absent)}</p>
      )}
      <dl>
        <dt>Author</dt>
        <dd>{read.author ? read.author : <Planned why="The artifacts read names no author for this task" />}</dd>
        <dt>Branch</dt>
        <dd>{read.branch ? <code className="fv-path">{read.branch}</code> : <Planned why="This task's run has not published a branch yet" />}</dd>
        <dt>Lease</dt>
        <dd><Planned why="The artifacts read carries no file lease" /></dd>
      </dl>
      <div className="fv-diff-actions">
        <button type="button" className="fv-off" onClick={onOpenDiff}>Open the diff</button>
      </div>
    </section>
  );
}

/** The checks bar: each row by its kind and id, post-close command/proves once finished, and named artifacts. */
function ChecksCard({ checks, head, finished }: { checks: FlowCheck[]; head: string | null; finished: boolean }) {
  const commits = [...new Set(checks.map((one) => one.commit).filter((one) => one !== ""))];
  const named = checks.some((one) => one.artifacts.length > 0);
  return (
    <section className="fv-box" aria-label="Check results">
      <h3>Check results · Checks → Code review</h3>
      {checks.length === 0 ? (
        <p className="fv-muted">No check has run for this build yet.</p>
      ) : (
        <>
          <dl>
            <dt>On commit</dt>
            <dd>{commits.length > 0 ? commits.map(shortCommit).join(" · ") : "Not recorded"}</dd>
          </dl>
          <ol className="fv-checks">
            {checks.map((check, at) => (
              <li key={`${check.id}:${at}`}>
                <span className="fv-check-n">Check {at + 1} of {checks.length}</span>
                <span className="fv-check-run"><b>{checkName(check)}</b> · {check.outcome}{isStale(check.commit, head) ? <> <StaleMark head={head!} /></> : null}</span>
                {finished && check.label ? <code className="fv-check-cmd">{check.label}</code> : null}
                {finished && check.proves ? <span className="fv-check-proves">{check.proves}</span> : null}
                {check.artifacts.length > 0 ? (
                  <ul className="fv-artifacts" aria-label="Artifacts this check named">
                    {check.artifacts.map((artifact, index) => (
                      <li key={`${artifact.hash}:${index}`}><Artifact artifact={artifact} /></li>
                    ))}
                  </ul>
                ) : null}
              </li>
            ))}
          </ol>
        </>
      )}
      {checks.length > 0 && !named ? <p className="fv-muted">No artifact captured</p> : null}
      <p className="fv-muted">
        An artifact keeps its hash only; its bytes are not served.
      </p>
    </section>
  );
}

/** One artifact a check named: its kind, the name its producer wrote when it wrote one, and the hash it is kept by. */
function Artifact({ artifact }: { artifact: FlowArtifact }) {
  const prunedTitle = artifact.pruned_at
    ? artifact.pruned_reason
      ? `Pruned ${artifact.pruned_at} (${artifact.pruned_reason})`
      : `Pruned ${artifact.pruned_at}`
    : undefined;
  return (
    <>
      <span>{artifact.name ? `${plain(artifact.kind)} · ${artifact.name}` : plain(artifact.kind)}</span>
      <code className="fv-path">{artifact.hash}</code>
      {artifact.pruned_at ? (
        <span className="fv-muted fv-artifact-pruned" title={prunedTitle}>
          Pruned after 30 days (not stored on this device)
        </span>
      ) : null}
    </>
  );
}
