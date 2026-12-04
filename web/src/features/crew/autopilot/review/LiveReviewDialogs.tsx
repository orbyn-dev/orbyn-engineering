import { useId, useState } from "react";
import { toFailure, useAsync } from "../../../../lib/useAsync";
import { Button } from "../../../../ui/controls";
import { Dialog } from "../../../../ui/Dialog";
import type { AutopilotAnswered } from "../../../../generated/AutopilotAnswered";
import { needsApi } from "../../needsyou/api";
import { Box, RiskChip, Tag } from "./Parts";
import type { QueueEntry } from "./model";

/** The longest comment the service takes. */
export const COMMENT_MAX = 2000;

const short = (commit: string) => commit.slice(0, 7);

/** What a dialog hands back when the service took the answer. */
export type Sent = (answered: AutopilotAnswered) => void;

/**
 * The comment on one merge, on the service's own answer (`review-comment`): the text becomes a fix brief and is proven like any
 * other change. A refused answer stays in the dialog with the service's sentence and the text kept, so it can be sent again.
 */
export function LiveCommentDialog({ entry, onClose, onSent }: { entry: QueueEntry; onClose(): void; onSent: Sent }) {
  const [text, setText] = useState("");
  const [sending, setSending] = useState(false);
  const [refusal, setRefusal] = useState<string | null>(null);
  const field = useId();
  const ready = text.trim().length > 0 && text.length <= COMMENT_MAX && entry.mergeCommit !== undefined;
  const send = async () => {
    if (!ready || sending || entry.mergeCommit === undefined) return;
    setSending(true);
    setRefusal(null);
    try {
      onSent(await needsApi.answerReview("comment", entry.id, { merge_commit: entry.mergeCommit, text: text.trim() }));
    } catch (failure) {
      setRefusal(toFailure(failure).message);
      setSending(false);
    }
  };
  return (
    <Dialog
      title="Comment on this merge"
      className="crew-dlg"
      busy={sending}
      onClose={onClose}
      footer={
        <>
          <Button small onClick={onClose} disabled={sending}>
            Cancel
          </Button>
          <Button small tone="primary" busy={sending} disabled={!ready} onClick={() => void send()}>
            Send as a fix brief
          </Button>
        </>
      }
    >
      <p>Your comment becomes a fix brief. Crew opens a task, routes it, builds it and verifies it like any other, and the result comes back to your Review queue.</p>
      <p className="crew-health">{entry.title}</p>
      <label className="crew-field" htmlFor={field}>
        <span>What should change?</span>
        <textarea id={field} data-dialog-focus value={text} maxLength={COMMENT_MAX} rows={4} onChange={(event) => setText(event.target.value)} />
      </label>
      {refusal ? (
        <p className="field-error" role="alert">
          {refusal}
        </p>
      ) : null}
    </Dialog>
  );
}

/**
 * The revert of one merge (`review-revert`, and `review-revert-dependents` when merges landed on top). What sits on top is read
 * first; the revert itself is the service's: it is made and checked in a scratch checkout and refused when a later merge needs the
 * one reverted, and that refusal is shown here.
 */
export function LiveRevertDialog({ entry, onClose, onSent }: { entry: QueueEntry; onClose(): void; onSent: Sent }) {
  const check = useAsync(`review-revert-check:${entry.id}`, (signal) => needsApi.revertCheck(entry.id, signal));
  const [sending, setSending] = useState(false);
  const [refusal, setRefusal] = useState<string | null>(null);
  const commit = entry.mergeCommit;
  const later = check.status === "ready" ? check.data.later_merges : [];
  const already = check.status === "ready" && check.data.already_reverted;
  const ready = check.status === "ready" && !already && commit !== undefined;
  const revert = async () => {
    if (!ready || sending || commit === undefined) return;
    setSending(true);
    setRefusal(null);
    try {
      onSent(await needsApi.answerReview("revert", entry.id, { merge_commit: commit }));
    } catch (failure) {
      setRefusal(toFailure(failure).message);
      setSending(false);
    }
  };
  const dependents = later.length > 0;
  return (
    <Dialog
      title={dependents ? "Merges landed on top of this one" : "Revert this merge"}
      className="crew-dlg"
      busy={sending}
      onClose={onClose}
      footer={
        <>
          <Button small onClick={onClose} disabled={sending} data-dialog-focus>
            Cancel
          </Button>
          <Button small tone={dependents ? "secondary" : "primary"} busy={sending} disabled={!ready} onClick={() => void revert()}>
            {dependents ? "Revert this one alone" : "Open the revert"}
          </Button>
        </>
      }
    >
      {dependents ? (
        <p>
          These merges came after this one on the same branch, and any of them may depend on it. Crew makes the revert in a scratch checkout and runs the checks on the result; if a later merge needs this one, it refuses and says so. Main isn’t changed until the revert passes its checks on the combined state.
        </p>
      ) : (
        <p>Crew opens a revert task, verifies it, and merges it through the queue. Main isn’t changed until the revert passes its checks on the combined state.</p>
      )}
      <Box>
        <dl className="crew-kv crew-kv-wide">
          <div>
            <dt>Reverts</dt>
            <dd>
              {entry.title}
              {commit ? ` · ${short(commit)}` : ""} <RiskChip tier={entry.tier} />
            </dd>
          </div>
          <div>
            <dt>Later merges on top</dt>
            <dd>{check.status === "loading" ? "Checking" : check.status === "error" ? "Not read" : later.length === 0 ? "None" : later.map((one) => short(one.merge_commit)).join(", ")}</dd>
          </div>
        </dl>
      </Box>
      {check.status === "ready" && check.data.truncated ? <p className="crew-health">More merges sit on top than are listed here.</p> : null}
      {already ? (
        <p className="crew-health">
          <Tag>Reverted</Tag> This merge has already been reverted.
        </p>
      ) : null}
      {check.status === "error" ? (
        <p className="field-error" role="alert">
          Can’t check what sits on top of this merge. {check.error.message}
        </p>
      ) : null}
      {refusal ? (
        <p className="field-error" role="alert">
          {refusal}
        </p>
      ) : null}
    </Dialog>
  );
}
