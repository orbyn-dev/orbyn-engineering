import { useMemo } from "react";
import { useAsync } from "../../../../lib/useAsync";
import { ErrorState, Loading } from "../../../../product/ui/states";
import { needsApi } from "../../needsyou/api";
import { mergeQueueOf } from "./liveMergeQueue";
import { MergeQueueList } from "./MergeQueue";
import type { MergeQueueRow } from "./model";
import { EmptyState } from "./Parts";

/**
 * The Merge queue sub-view of the Crew Review tab (`#/crew/review/merge-queue`), on the service's own queue read. Read-only: a
 * candidate is merged by the queue when the required checks pass on the combined state, and nothing here answers for it. The frame
 * is `mergequeue-main`, with `mergequeue-removed` for a candidate that left the queue with its reason and `mergequeue-empty` for a
 * queue with nothing in it. In `compact` mode it renders single-column 320 px cards for the side panel without the notes sidebar.
 */
export function MergeQueueView({
  compact,
  onOpenInCrew,
}: {
  compact?: boolean;
  onOpenInCrew?(row?: MergeQueueRow): void;
} = {}) {
  const read = useAsync("review-merge-queue-live", (signal) => needsApi.mergeQueue(signal), { keep: true });
  const data = useMemo(() => (read.status === "ready" ? mergeQueueOf(read.data) : null), [read]);
  if (read.status === "loading") return <Loading label="Reading the merge queue" rows={3} />;
  if (read.status === "error") return <ErrorState compact={compact} title="Can’t read the merge queue" failure={read.error} onRetry={() => void read.reload()} />;
  if (!data || data.rows.length === 0) {
    return (
      <EmptyState
        heading="Nothing in the merge queue"
        text="Verified work joins here, in order. Each candidate is checked again on the combined state before main moves."
      />
    );
  }
  return <MergeQueueList data={data} compact={compact} onOpenInCrew={onOpenInCrew} />;
}
