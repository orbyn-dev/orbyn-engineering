import { useState } from "react";
import type { PullRequestDetail } from "../../../api/types";
import { Button } from "../../../ui/controls";
import { hostLink } from "./pullHost";
import { useReviewRevision } from "./reviewRevision";

/** Review state belongs to one visit. Tab changes and a refreshed head preserve the notes. */
export function usePullReview(
  current: PullRequestDetail | null,
  reloadDetail: () => void,
  reloadEvidence: (() => void)[],
  reloadReviews: () => void,
  reloadActivity: () => void,
  draftKey?: string,
) {
  const [reviewing, setReviewing] = useState(false);
  const [requested, setRequested] = useState<string | null>(null);
  const [note, onNote] = useState("");
  const refreshReview = () => {
    reloadDetail();
    for (const reload of reloadEvidence) reload();
  };
  const { review, changed: reviewChanged, accept } = useReviewRevision(current?.head_sha, refreshReview, draftKey);
  const link = hostLink(current);
  // A known first head is recorded after paint. Keep actions gated without flashing a missing-commit alert.
  const reviewNotice = !current || (current.head_sha && !reviewChanged) ? null : (
    <section className="pull-card" aria-label="Review revision">
      <p role="alert">{reviewChanged ? "This pull request changed. Check the latest diff and checks before submitting a review." : "Review unavailable until the current commit is known."}</p>
      {link ? (
        <>
          <a href={link} target="_blank" rel="noreferrer">Review on the forge</a>{" "}
        </>
      ) : null}
      {reviewChanged && accept && current.head_sha ? (
        <Button small onClick={accept}>I reviewed {current.head_sha.slice(0, 8)}</Button>
      ) : <Button small onClick={refreshReview}>Refresh review</Button>}
    </section>
  );
  const card = {
    note,
    onNote,
    onCancel: () => setReviewing(false),
    onDone(sent: string) {
      setReviewing(false);
      onNote("");
      setRequested(sent);
      reloadReviews();
      reloadActivity();
    },
    onUnknown: reloadReviews,
  };
  return { review, reviewNotice, reviewing, setReviewing, requested, card };
}
