import { useMemo } from "react";
import { routeHref } from "../../../../product/state/route";
import { useAsync } from "../../../../lib/useAsync";
import { ErrorState, Loading } from "../../../../product/ui/states";
import { useCapacityState } from "../../capacity/live/useCapacity";
import { needsApi } from "../../needsyou/api";
import { useRepo } from "../approvals/AutonomyAreas";
import { CapacityBanner } from "./CapacityBanner";
import { queueOf } from "./liveQueue";
import { EmptyState } from "./Parts";
import { ReviewQueue } from "./ReviewQueue";
import { WatchSection } from "./WatchSection";

/**
 * The capacity banner above the queue, read on its own: while the read is on its way or after it failed, the queue is not held back
 * and nothing of it changes. It never writes.
 */
function CapacityNotice({ project }: { project: string }) {
  const read = useCapacityState(project);
  if (read.status !== "ready") return null;
  return <CapacityBanner state={read.data} />;
}

/**
 * The after-merge Review queue on the service's own read (the Crew tab "Review"). Read-only for now: a merge has no page of its own in
 * the app yet, so a title is text and Looks good, Comment and Revert keep the "not connected" mark the preview screens use.
 */
export function ReviewTab() {
  const read = useAsync("review-queue-live", (signal) => needsApi.reviewPage(signal), { keep: true });
  const data = useMemo(() => (read.status === "ready" ? queueOf(read.data.items) : null), [read]);
  const repo = useRepo();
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
  const notice = repo === "loading" || repo === null ? null : <CapacityNotice project={repo.id} />;
  if (!data || data.entries.length === 0) {
    return (
      <>
        {watch}
        {line}
        {notice}
        <EmptyState heading="Nothing to review" text="Every change that reached main has been looked at. When Crew merges the next one it appears here, ranked by risk, with its proof and what wasn’t verified." />
      </>
    );
  }
  return (
    <>
      {watch}
      {line}
      {notice}
      <ReviewQueue data={data} />
    </>
  );
}
