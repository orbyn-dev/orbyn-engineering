import { useMemo } from "react";
import { routeHref } from "../../../../product/state/route";
import { useAsync } from "../../../../lib/useAsync";
import { ErrorState, Loading } from "../../../../product/ui/states";
import { needsApi } from "../../needsyou/api";
import { queueOf } from "./liveQueue";
import { EmptyState } from "./Parts";
import { ReviewQueue } from "./ReviewQueue";
import { WatchSection } from "./WatchSection";

/**
 * The after-merge Review queue on the service's own read (the Crew tab "Review"). Read-only for now: a merge has no page of its own in
 * the app yet, so a title is text and Looks good, Comment and Revert keep the "not connected" mark the preview screens use.
 */
export function ReviewTab() {
  const read = useAsync("review-queue-live", (signal) => needsApi.reviewPage(signal), { keep: true });
  const data = useMemo(() => (read.status === "ready" ? queueOf(read.data.items) : null), [read]);
  if (read.status === "loading") return <Loading label="Reading the Review queue" rows={4} />;
  if (read.status === "error") return <ErrorState title="Can’t read the Review queue" failure={read.error} onRetry={() => void read.reload()} />;
  const elsewhere = read.data.waiting_elsewhere?.reduce((sum, row) => sum + (Number.isFinite(row.count) && row.count > 0 ? Math.floor(row.count) : 0), 0) ?? 0;
  const watch = <WatchSection />;
  const line =
    elsewhere > 0 ? (
      <p className="crew-health" data-testid="waiting-elsewhere">
        {elsewhere} more {elsewhere === 1 ? "waits" : "wait"} for you in <a href={routeHref({ name: "crew", tab: "inbox" })}>the Inbox</a>
      </p>
    ) : null;
  if (!data || data.entries.length === 0) {
    return (
      <>
        {watch}
        {line}
        <EmptyState heading="Nothing to review" text="Every change that reached main has been looked at. When Crew merges the next one it appears here, ranked by risk, with its proof and what wasn’t verified." />
      </>
    );
  }
  return (
    <>
      {watch}
      {line}
      <ReviewQueue data={data} />
    </>
  );
}
