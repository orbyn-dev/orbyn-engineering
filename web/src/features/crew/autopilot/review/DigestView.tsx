import { useMemo } from "react";
import { useAsync } from "../../../../lib/useAsync";
import { ErrorState, Loading } from "../../../../product/ui/states";
import { Button } from "../../../../ui/controls";
import { navigate } from "../../../../product/state/route";
import { needsApi } from "../../needsyou/api";
import { DigestBody } from "./Digest";
import { digestOf } from "./liveDigest";

/** The heading of the group whose rows the queue read supplies (`liveDigest.ts`). */
const WAITING = "Waiting for your review";

/** The digest is a day: the service's own window is 1 to 720 hours and its default is 24. */
const HOURS = 24;

/**
 * The Digest sub-view of the Crew Review tab (`#/crew/review/digest`), on the service's own digest read for the last day (Crew
 * Designs v19 `digest-daily` and `digest-empty`). The waiting group's rows come from the queue's read, which is where the merges that
 * wait for review are; the digest read counts them but carries no rows. Neither read can state the frame's agent-time line or a
 * revert's own time, so the page draws none of them.
 */
export function DigestView() {
  const read = useAsync("review-digest-live", (signal) => needsApi.digest(HOURS, signal), { keep: true });
  // The queue's own read, kept under the same key the queue sub-view uses, so switching between them shows what was read.
  const queue = useAsync("review-queue-live", (signal) => needsApi.reviewPage(signal), { keep: true });
  const data = useMemo(
    () => (read.status === "ready" ? digestOf(read.data, queue.status === "ready" ? queue.data.items : []) : null),
    [read, queue],
  );
  if (read.status === "loading") return <Loading label="Reading the digest" rows={3} />;
  if (read.status === "error") return <ErrorState title="Can’t read the digest" failure={read.error} onRetry={() => void read.reload()} />;
  if (!data) return null;
  // The waiting group's rows are the queue's: when that read failed the group keeps the digest's count, so say the rows are missing
  // and let the person read them again, rather than leave a count over an empty list. A read still on its way draws no notice.
  const rowsMissing = queue.status === "error" && data.groups.some((group) => group.heading === WAITING && group.count > 0);
  return (
    <>
      {rowsMissing ? (
        <p className="crew-muted crew-pad" role="alert">
          The merges waiting for your review could not be listed.{" "}
          <Button small onClick={() => void queue.reload()}>Try again</Button>
        </p>
      ) : null}
      <DigestBody data={data} withDate onReview={() => navigate({ name: "crew", tab: "review" })} />
    </>
  );
}
