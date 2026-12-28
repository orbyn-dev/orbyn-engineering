import { useMemo } from "react";
import { useAsync } from "../../../../lib/useAsync";
import { navigate } from "../../../../product/state/route";
import { ErrorState, Loading } from "../../../../product/ui/states";
import { Button } from "../../../../ui/controls";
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
  onBack,
}: {
  compact?: boolean;
  onOpenInCrew?(row?: MergeQueueRow): void;
  onBack?(): void;
} = {}) {
  const read = useAsync("review-merge-queue-live", (signal) => needsApi.mergeQueue(signal), { keep: true });
  const data = useMemo(() => (read.status === "ready" ? mergeQueueOf(read.data) : null), [read]);
  const exit = () => (onBack ? onBack() : navigate({ name: "crew", tab: "activity" }));
  if (read.status === "loading") return <Loading label="Reading the merge queue" rows={3} />;
  if (read.status === "error") return <ErrorState compact={compact} title="Can’t read the merge queue" failure={read.error} onRetry={() => void read.reload()} />;
  if (!data || data.rows.length === 0) {
    return (
      <EmptyState
        heading="Nothing in the merge queue"
        text={!compact ? "Queued pull requests appear here once checks start." : undefined}
        action={
          !compact ? (
            <Button small tone="secondary" onClick={exit}>
              ← Back to Activity
            </Button>
          ) : undefined
        }
      />
    );
  }
  return (
    <>
      {!compact ? (
        <div className="ch-subview-bar">
          <Button small tone="quiet" onClick={exit}>
            ← Back to Activity
          </Button>
        </div>
      ) : null}
      <MergeQueueList data={data} compact={compact} reloading={read.refreshing} onOpenInCrew={onOpenInCrew} />
    </>
  );
}
