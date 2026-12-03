import type { ApiFailure } from "../../../api/client";
import { ErrorState, Loading } from "../../../product/ui/states";

/**
 * The Run tab a way in asked for by name (the list's Crew run marker), while the run link read that names its run has no
 * answer yet or failed. The tab stays drawn, selected and tabbable throughout: a pending read shows the page opening, and
 * a failure shows what happened with Retry, instead of the page silently opening the Summary as if no run were named.
 */
export function RunTabStatus({ failure, pending, onRetry }: { failure: ApiFailure | null; pending: boolean; onRetry(): void }) {
  if (failure !== null) return <ErrorState title="Can’t read the Crew run for this pull request" failure={failure} onRetry={onRetry} />;
  return pending ? <Loading label="Opening the run page" /> : null;
}
