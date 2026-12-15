import { useState } from "react";
import { pullsApi } from "../../api/pulls";
import { toFailure, useAsync } from "../../lib/useAsync";
import { Field } from "../../ui/controls";
import { NativeButton, NativeSelect } from "../../ui/native";
import { allowsPullAction, canRequestChanges, pullHostLink } from "../pulls";
import { ActionDialog } from "./ActionDialog";

/** What a dialog needs to act on ONE repository's pull request: the thread, the number and the `repo_id` (absent for the primary). */
export interface RepoPull {
  threadId: string;
  number: number;
  repoId: string | undefined;
  /** The repository's name, plain text, for the title. */
  name: string;
}

const REVIEWS = [
  { value: "approve", label: "Approve" },
  { value: "comment", label: "Comment" },
  { value: "request_changes", label: "Request changes" },
];

/** A review of the repository's pull request. Approve needs no note; a comment or requested changes need one. One click, one write. */
interface ReviewProps { projectId?: string; pull: RepoPull; onClose(): void; onDone(): void }

export function RepoReviewDialog(props: ReviewProps) {
  const { threadId, repoId, number } = props.pull;
  return <RepoReview key={JSON.stringify([props.projectId, threadId, repoId, number])} {...props} />;
}

function RepoReview({ projectId, pull, onClose, onDone }: ReviewProps) {
  const [event, setEvent] = useState("approve");
  const [note, setNote] = useState("");
  const [stale, setStale] = useState<string>();
  const [incomplete, setIncomplete] = useState(false);
  const detail = useAsync(
    JSON.stringify(["repo-review", projectId, pull.repoId, pull.number]),
    (signal) => pullsApi.detail(projectId!, pull.number, signal, undefined, true, pull.repoId),
    { enabled: Boolean(projectId), fresh: true },
  );
  const head = detail.data?.head_sha;
  const link = pullHostLink(detail.data);
  const denied = detail.status === "ready" && !allowsPullAction(detail.data, "review");
  const choices = detail.data && !denied ? REVIEWS.filter((one) =>
    one.value !== "request_changes" || canRequestChanges(detail.data)) : [];
  const ready = Boolean(head && !stale && !incomplete && !detail.refreshing && detail.status === "ready"
    && choices.some((one) => one.value === event));
  return (
    <ActionDialog title={`Review pull request #${pull.number} in ${pull.name}`} confirmLabel="Submit review" disabled={!ready || (event !== "approve" && note.trim() === "")} onClose={onClose}
      onFailure={(failure) => {
        const { code } = toFailure(failure);
        if (code === "review_incomplete") {
          setIncomplete(true);
          return true;
        }
        if (code !== "pull_head_changed" || !head) return false;
        setStale(head);
        void detail.reloadNow();
        return true;
      }}
      onConfirm={async () => { await pullsApi.threadReview(pull.threadId, pull.number, event, note.trim(), pull.repoId, head!); onDone(); }}>
      {link ? <a href={link} target="_blank" rel="noreferrer">Review on the forge {head?.slice(0, 8)}</a> : null}
      {incomplete ? <p role="alert">This review may already be on the host. Check the discussion before starting a new review.</p> : null}
      {denied ? <p role="alert">Reviews aren’t available for this pull request.</p> : null}
      {stale ? <p role="alert">This pull request changed. Review the updated diff and checks before submitting again.</p> : null}
      {denied || incomplete ? null : stale && head && head !== stale ? (
        <NativeButton size="sm" onClick={() => setStale(undefined)}>I reviewed {head.slice(0, 8)}</NativeButton>
      ) : (!head || !!stale) && !detail.refreshing && detail.status !== "loading" ? (
        <p role="alert">Current commit unavailable. {projectId ? <NativeButton size="sm" onClick={() => void detail.reloadNow()}>Refresh review</NativeButton> : null}</p>
      ) : null}
      {choices.length > 0 && <Field label="Review">
        {(field) => (
          <NativeSelect
            {...field}
            data-dialog-focus
            disabled={incomplete}
            value={event}
            options={[
              ...(!choices.some((one) => one.value === event) ? [{ value: event, label: "Choose another review", disabled: true }] : []),
              ...choices,
            ]}
            onChange={setEvent}
          />
        )}
      </Field>}
      <Field label="Note">{(field) => <textarea {...field} rows={3} readOnly={denied || incomplete} value={note} onChange={(change) => setNote(change.target.value)} />}</Field>
      <p className="field-hint">Reviews pull request #{pull.number} in {pull.name} only.</p>
    </ActionDialog>
  );
}

/**
 * Merges the repository's pull request now. The credit lines follow the account setting (no `remove_agent_credits` is sent):
 * the project's own merge dialog is where that choice is made per merge.
 */
export function RepoMergeDialog({ pull, onClose, onDone }: { pull: RepoPull; onClose(): void; onDone(): void }) {
  const [method, setMethod] = useState("squash");
  const [deleteBranch, setDeleteBranch] = useState(false);
  return (
    <ActionDialog title={`Merge pull request #${pull.number} in ${pull.name}`} confirmLabel="Merge" onClose={onClose}
      onConfirm={async () => { await pullsApi.threadMerge(pull.threadId, pull.number, { method, auto: false, delete_branch: deleteBranch, strip_credits: false }, pull.repoId); onDone(); }}>
      <Field label="Merge method">
        {(field) => (
          <NativeSelect
            {...field}
            data-dialog-focus
            value={method}
            options={[
              { value: "squash", label: "Squash and merge" },
              { value: "merge", label: "Create a merge commit" },
              { value: "rebase", label: "Rebase and merge" },
            ]}
            onChange={setMethod}
          />
        )}
      </Field>
      <label className="check">
        <input type="checkbox" checked={deleteBranch} onChange={(change) => setDeleteBranch(change.target.checked)} />
        <span>Delete the branch</span>
      </label>
      <p className="field-hint">Merges now, in {pull.name} only. Credit lines follow your account setting.</p>
    </ActionDialog>
  );
}
