import { useEffect, useMemo } from "react";
import { topics } from "../../../lib/dataRefresh";
import { useAsync } from "../../../lib/useAsync";
import { onForcedPullsList, pullsApi } from "../api";
import { usePullDetails } from "../model/usePullDetails";
import { waitingOnYou } from "../model/waitingCount";

/**
 * The number at the end of the left bar's Pull requests row: the open pull requests, in every project the page lists, that
 * wait on the person (`sidebar-pulls-count`). It reads the page's own open list and details, so a pull request that merges,
 * closes or gets reviewed leaves it as the list changes. Bare, in the muted ink, and nothing at zero or while it is not known.
 */
export function PullsCount() {
  // The page's own key for its default list, so the two share what was read.
  const list = useAsync("pulls:open:", (signal, how) => pullsApi.list("open", "", signal, how.background ? undefined : { priority: "foreground" }, how.force), {
    keep: true,
    refreshOn: topics("pulls"),
  });
  const forges = useAsync("pulls:forges", (signal) => pullsApi.forges(signal), { refreshOn: topics("forges") });
  const entries = useMemo(() => list.data?.pulls ?? [], [list.data]);
  const details = usePullDetails(entries);
  // The page's own Refresh asked the forge afresh: the service has just recounted the list, so this read takes its answer,
  // and the details come afresh with it (the reviewers and approvals may have moved without the row's time changing).
  const { reload } = list;
  const { markFresh } = details;
  useEffect(
    () =>
      onForcedPullsList(() => {
        markFresh();
        void reload();
      }),
    [reload, markFresh],
  );
  const viewers = useMemo(() => (forges.data ?? []).flatMap((forge) => (forge.signed_in && forge.viewer ? [forge.viewer] : [])), [forges.data]);
  // A pause for the rate limit withholds the reviewers, so the count waits for it to end.
  const count = details.paused.length > 0 ? null : waitingOnYou(entries, details.byKey, viewers);
  if (count === null || count === 0) return null;
  const label = `${count} ${count === 1 ? "pull request waits" : "pull requests wait"} for you`;
  const tooltip = `${count} open ${count === 1 ? "pull request" : "pull requests"} waiting on you`;
  return (
    <span className="nav-count" aria-label={label} title={tooltip}>
      {count}
    </span>
  );
}
