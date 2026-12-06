import type { PullListEntry } from "../../../api/types";
import { stateWord } from "../list/PullRows";
import { detailsKey, ownPull, reviewAskedOf, type DetailsByKey } from "./pullModel";

/**
 * How many open pull requests, in every project the list covers, wait on the person: a review is asked of them, or the
 * pull request is theirs and ready to merge (the word its row shows). A draft waits on its author, so it never counts.
 * `null` while that is not known: no signed-in login yet, or an open row whose details have not arrived.
 */
export function waitingOnYou(entries: readonly PullListEntry[], details: DetailsByKey, viewers: readonly string[]): number | null {
  if (viewers.length === 0) return null;
  let count = 0;
  for (const { project_id, pull } of entries) {
    if (pull.state !== "open") continue;
    const own = details.get(detailsKey(project_id, pull.number));
    if (own === undefined) return null;
    if (pull.draft) continue;
    if (reviewAskedOf(own, viewers) || (ownPull(pull, viewers) && stateWord(pull, own.mergeable) === "Ready to merge")) count += 1;
  }
  return count;
}
