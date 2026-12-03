import type { ApiFailure } from "../../../api/client";
import { ErrorState } from "../../../product/ui/states";

/**
 * The Run tab a way in asked for by name (the list's Crew run marker), when the run link read that would name its run
 * failed. The failure establishes nothing about a run, so the requested tab stays and says so with Retry, instead of
 * opening the Summary as if the answer had named no run.
 */
export function RunTabUnavailable({ failure, onRetry }: { failure: ApiFailure; onRetry(): void }) {
  return <ErrorState title="Can’t read the Crew run for this pull request" failure={failure} onRetry={onRetry} />;
}
