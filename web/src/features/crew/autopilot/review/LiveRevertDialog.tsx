import { useId, useState } from "react";
import { toFailure, useAsync } from "../../../../lib/useAsync";
import { Button } from "../../../../ui/controls";
import { Dialog } from "../../../../ui/Dialog";
import type { AutopilotAnswerBody } from "../../../../generated/AutopilotAnswerBody";
import type { AutopilotRevertCheck } from "../../../../generated/AutopilotRevertCheck";
import type { AutopilotRevertEstimate } from "../../../../generated/AutopilotRevertEstimate";
import type { AutopilotRevertScope } from "../../../../generated/AutopilotRevertScope";
import { needsApi } from "../../needsyou/api";
import type { Sent } from "./LiveReviewDialogs";
import { Box, RiskChip, Tag } from "./Parts";
import type { QueueEntry } from "./model";

/** The longest reason the service takes. */
export const REASON_MAX = 2000;

const short = (commit: string) => commit.slice(0, 7);
const plural = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;

/**
 * What the revert would cost, as the revert check's typed estimate says it: only the parts the core knows. With none (the estimate
 * is `null` while the core stores no cost of a revert) the row says Not measured; the original task's cost is never shown here.
 */
export function costOf(estimate: AutopilotRevertEstimate | null | undefined): string {
  const parts: string[] = [];
  if (typeof estimate?.tokens === "number") parts.push(estimate.tokens >= 1000 ? `${Math.round(estimate.tokens / 1000)}k tokens` : `${estimate.tokens} tokens`);
  if (typeof estimate?.minutes === "number") parts.push(`${estimate.minutes} min`);
  if (typeof estimate?.usd === "number") parts.push(`$${estimate.usd.toFixed(2)}`);
  return parts.length === 0 ? "Not measured" : `About ${parts.join(" · ")}`;
}

/** The body of a revert: the merge commit the person saw, the reason when they wrote one, and the scope only when it is not the default. */
export function revertBody(commit: string, reason: string, scope: AutopilotRevertScope): AutopilotAnswerBody {
  const why = reason.trim();
  return { merge_commit: commit, ...(why ? { reason: why } : {}), ...(scope === "with_later" ? { scope } : {}) };
}

function CheckRows({ entry, check }: { entry: QueueEntry; check: ReturnType<typeof useAsync<AutopilotRevertCheck>> }) {
  const commit = entry.mergeCommit;
  const later = check.status === "ready" ? check.data.later_merges : [];
  const dependents = later.filter((one) => one.depends);
  const others = later.filter((one) => !one.depends);
  const state = check.status === "loading" ? "Checking" : check.status === "error" ? "Not read" : null;
  return (
    <Box>
      <dl className="crew-kv crew-kv-wide">
        <div>
          <dt>Reverts</dt>
          <dd>
            {entry.title}
            {commit ? ` · ${short(commit)}` : ""} <RiskChip tier={entry.tier} />
          </dd>
        </div>
        {dependents.length > 0 ? (
          <div>
            <dt>Depends on it</dt>
            <dd>{dependents.map((one) => `${short(one.merge_commit)} · ${one.task_id}`).join(", ")}</dd>
          </div>
        ) : null}
        {dependents.length > 0 ? (
          <div>
            <dt>Together</dt>
            <dd>This merge and the later merges that depend on it, one revert each, newest first</dd>
          </div>
        ) : null}
        <div>
          <dt>Later merges on top</dt>
          <dd>{state ?? (others.length === 0 ? (dependents.length === 0 ? "None" : "None besides these") : others.map((one) => short(one.merge_commit)).join(", "))}</dd>
        </div>
        <div>
          <dt>Cost</dt>
          <dd>{state ?? costOf(check.status === "ready" ? check.data.revert_estimate : null)}</dd>
        </div>
      </dl>
    </Box>
  );
}

/**
 * The revert of one merge (`review-revert`, and `review-revert-dependents` when a later merge depends on it). What sits on top is
 * read first, each later merge with the core's `depends` verdict. The service refuses to revert a merge alone while one depends on
 * it, so "Revert this one alone" is not offered then (held, with the sentence) and "Revert both together" asks for the scope
 * `with_later`. The reason is optional and goes in the body. A refusal that still comes back stays in the dialog with its sentence.
 */
export function LiveRevertDialog({ entry, onClose, onSent }: { entry: QueueEntry; onClose(): void; onSent: Sent }) {
  const check = useAsync(`review-revert-check:${entry.id}`, (signal) => needsApi.revertCheck(entry.id, signal));
  const [reason, setReason] = useState("");
  const [sending, setSending] = useState(false);
  const [refusal, setRefusal] = useState<string | null>(null);
  const field = useId();
  const commit = entry.mergeCommit;
  const later = check.status === "ready" ? check.data.later_merges : [];
  const depending = later.filter((one) => one.depends).length;
  const already = check.status === "ready" && check.data.already_reverted;
  const ready = check.status === "ready" && !already && commit !== undefined && reason.length <= REASON_MAX;
  const revert = async (scope: AutopilotRevertScope) => {
    if (!ready || sending || commit === undefined) return;
    setSending(true);
    setRefusal(null);
    try {
      onSent(await needsApi.answerReview("revert", entry.id, revertBody(commit, reason, scope)));
    } catch (failure) {
      setRefusal(toFailure(failure).message);
      setSending(false);
      // A later merge may have come to depend on this one since the check: read it again, keeping the reason, so the scope offered is the right one.
      void check.reloadNow();
    }
  };
  const held = `${plural(depending, "later merge depends", "later merges depend")} on this one, so Crew refuses to revert it alone`;
  return (
    <Dialog
      title={depending > 0 ? (depending === 1 ? "Another merge depends on this one" : "Other merges depend on this one") : "Revert this merge"}
      className="crew-dlg"
      busy={sending}
      onClose={onClose}
      footer={
        <>
          <Button small onClick={onClose} disabled={sending} data-dialog-focus>
            Cancel
          </Button>
          {depending > 0 ? (
            <>
              <Button small disabled aria-disabled title={held} aria-description={held}>
                Revert this one alone
              </Button>
              <Button small tone="primary" busy={sending} disabled={!ready} onClick={() => void revert("with_later")}>
                {depending === 1 ? "Revert both together" : "Revert all together"}
              </Button>
            </>
          ) : (
            <Button small tone="primary" busy={sending} disabled={!ready} onClick={() => void revert("alone")}>
              Open the revert
            </Button>
          )}
        </>
      }
    >
      {depending > 0 ? (
        <p>
          {held[0]!.toUpperCase() + held.slice(1)}. Reverting them together also undoes {depending === 1 ? "that merge" : "those merges"}, which you may not have looked at. Crew makes each revert in a scratch checkout and runs the checks on the result.
        </p>
      ) : (
        <p>Crew opens a revert task, verifies it, and merges it through the queue. Main isn’t changed until the revert passes its checks on the combined state.</p>
      )}
      <CheckRows entry={entry} check={check} />
      <label className="crew-field" htmlFor={field}>
        <span>Why? Optional</span>
        <textarea id={field} value={reason} maxLength={REASON_MAX} rows={2} onChange={(event) => setReason(event.target.value)} />
      </label>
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
