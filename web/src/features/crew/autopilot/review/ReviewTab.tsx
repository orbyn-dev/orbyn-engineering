import { useMemo } from "react";
import { useAsync } from "../../../../lib/useAsync";
import { ErrorState, Loading } from "../../../../product/ui/states";
import { needsApi } from "../../needsyou/api";
import { queueOf } from "./liveQueue";
import { EmptyState } from "./Parts";
import { ReviewQueue } from "./ReviewQueue";

/**
 * The after-merge Review queue on the service's own read (the Crew tab "Review"). Read-only for now: a merge has no page of its own in
 * the app yet, so a title is text and Looks good, Comment and Revert keep the "not connected" mark the preview screens use.
 */
export function ReviewTab() {
  const read = useAsync("review-queue-live", (signal) => needsApi.reviewPage(signal), { keep: true });
  const data = useMemo(() => (read.status === "ready" ? queueOf(read.data.items) : null), [read]);
  if (read.status === "loading") return <Loading label="Reading the Review queue" rows={4} />;
  if (read.status === "error") return <ErrorState title="Can’t read the Review queue" failure={read.error} onRetry={() => void read.reload()} />;
  if (!data || data.entries.length === 0) {
    return <EmptyState heading="Nothing to review" text="Every change that reached main has been looked at. When Crew merges the next one it appears here, ranked by risk, with its proof and what wasn’t verified." />;
  }
  return <ReviewQueue data={data} />;
}
