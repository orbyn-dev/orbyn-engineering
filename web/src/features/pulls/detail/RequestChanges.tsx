import type { ReviewRevision } from "./reviewRevision";
import { ProviderNotice } from "./ProviderNotice";
import { canRequestChanges, matchedReviewHead, PullHost, reviewHead } from "./pullHost";
import { Lock, RefreshCw, TriangleAlert } from "lucide-react";
import { useContext, useEffect, useId, useRef, useState } from "react";
import { pullsIn } from "../api";
import { usePullRepo } from "./pullRepo";
import { toFailure } from "../../../lib/useAsync";
import { Button } from "../../../ui/controls";
import { ConfirmDialog } from "../../../ui/Dialog";

/**
 * The review card under the merge row. The note is required, and Escape asks before throwing one away.
 * An answer that is not "sent" keeps the text and says so.
 */
export function RequestChangesCard({
  review,
  projectId,
  number,
  own,
  ownKnown,
  note,
  onNote,
  forge,
  onCancel,
  onDone,
  onUnknown,
  reviewPending = false,
  onReviewPendingChange,
}: {
  review: ReviewRevision;
  projectId: string;
  number: number;
  /** The person opened this pull request, which a forge does not let them review. */
  own: boolean;
  /** Who is signed in is read: until then the card cannot tell if this pull request is the person's own. */
  ownKnown: boolean;
  /** The note lives with the page, so closing the card and opening it again keeps it. */
  note: string;
  onNote(next: string): void;
  forge: string;
  onCancel(): void;
  onDone(note: string): void;
  /** The forge did not answer: the review may have gone through, so the page reads its reviews again. */
  onUnknown(): void;
  /** Another review submission on this pull request is currently in flight. */
  reviewPending?: boolean;
  /** Shares pending state with the pull request banner so Approve stays disabled while this review is in flight. */
  onReviewPendingChange?(pending: boolean): void;
}) {
  const detail = useContext(PullHost);
  const allowed = canRequestChanges(detail) && !!matchedReviewHead(detail, review.head);
  const currentHead = reviewHead(detail);
  const [originalHead] = useState(currentHead);
  const stale = originalHead !== currentHead;
  const repoId = usePullRepo(), api = pullsIn(repoId, originalHead);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [incomplete, setIncomplete] = useState(false);
  const [discarding, setDiscarding] = useState(false);
  const ownNoticeId = useId();
  const ownNoticeRef = useRef<HTMLParagraphElement>(null);
  const [opener] = useState<HTMLElement | null>(() =>
    document.activeElement instanceof HTMLElement ? document.activeElement : null,
  );
  const locked = busy || reviewPending;

  useEffect(() => {
    if (!own) return;
    const notice = ownNoticeRef.current;
    if (!notice) return;
    notice.scrollIntoView?.({ block: "nearest" });
    notice.focus();
  }, [own]);
  const send = async () => {
    if (!review.head || !allowed || stale || incomplete || locked || own || !ownKnown || !note.trim()) return;
    setBusy(true);
    onReviewPendingChange?.(true);
    setError(null);
    try {
      await api.review(projectId, number, "request_changes", note.trim(), [], undefined, review.head);
      onDone(note.trim());
    } catch (failure) {
      if (review.reject(failure)) return;
      const known = toFailure(failure);
      // No answer, a timeout or a gateway error: the forge may have taken the review.
      const unknown = known.code === "review_incomplete" || known.status === 0 || known.status === 408 || known.status >= 502;
      setError(
        known.code === "pull_head_changed" ? "A new commit arrived. Review the changes before trying again."
        : known.code === "unsupported"
          ? `${forge} doesn’t provide that here.`
          : unknown
            ? "Couldn’t confirm the review. It may have been sent: check the conversation before trying again."
            : "Couldn’t submit the review. Nothing was sent.",
      );
      if (known.code === "review_incomplete") setIncomplete(true);
      else if (unknown) onUnknown();
    } finally {
      setBusy(false);
      onReviewPendingChange?.(false);
    }
  };
  const close = () => {
    onCancel();
    if (opener?.isConnected) opener.focus();
  };
  const leave = () => (note.trim() ? setDiscarding(true) : close());
  return (
    <section
      className="pull-card pull-review"
      aria-label="Request changes"
      onKeyDown={(event) => {
        // From anywhere in the card: Escape closes it, and asks first when there is a note.
        if (event.key === "Escape" && !discarding && !locked) {
          event.stopPropagation();
          leave();
        }
      }}
    >
      <b>Request changes</b>
      {own ? (
        <p ref={ownNoticeRef} id={ownNoticeId} tabIndex={-1} role="status" className="pull-review-note" data-tone="t2">
          <Lock size={14} aria-hidden />
          You can{"’"}t review your own pull request.
        </p>
      ) : null}
      <textarea
        aria-label="What needs to change?"
        aria-describedby={own ? ownNoticeId : undefined}
        placeholder="What needs to change?"
        required
        rows={4}
        value={note}
        disabled={locked || own || !ownKnown}
        onChange={(event) => onNote(event.target.value)}
        autoFocus={!own}
      />
      {own ? null : incomplete ? (
        <ProviderNotice message="Check the discussion on the host before starting a new review." />
      ) : stale ? (
        <p role="alert">A new commit arrived. Review the changes before starting a new review.</p>
      ) : error ? (
        <p className="pull-review-note" data-tone="danger" role="alert">
          <TriangleAlert size={14} aria-hidden />
          {error}
        </p>
      ) : (
        <p className="pull-review-note">Your note is sent to the author.</p>
      )}
      <div className="pull-review-actions">
        <Button small disabled={locked} onClick={leave}>
          Cancel
        </Button>
        <Button
          small
          tone="primary"
          busy={busy}
          disabled={!review.head || !allowed || incomplete || stale || locked || own || !ownKnown || !note.trim()}
          icon={error && !busy ? <RefreshCw size={14} aria-hidden /> : undefined}
          onClick={() => void send()}
        >
          {busy ? "Requesting…" : error && !incomplete ? "Try again" : "Request changes"}
        </Button>
      </div>
      {discarding ? (
        <ConfirmDialog title="Discard your note?" confirmLabel="Discard" tone="danger" cancelFocus onClose={() => setDiscarding(false)} onConfirm={async () => close()}>
          <p>What you wrote is not sent.</p>
        </ConfirmDialog>
      ) : null}
    </section>
  );
}

/** What the card becomes once the review is in: an entry in the left column with the note. */
export function RequestedChangesEntry({ note }: { note: string }) {
  return (
    <section className="pull-card pull-review-done" aria-label="You requested changes">
      <b>You requested changes {"\u00b7"} just now</b>
      <span className="pull-review-note-text">{note}</span>
    </section>
  );
}
