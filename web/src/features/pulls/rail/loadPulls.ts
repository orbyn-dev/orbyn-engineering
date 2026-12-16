import type { PullList } from "../../../api/types";
import type { LoadContext } from "../../../lib/useAsync";
import { pullsApi } from "../api";

/** One request per state the service is asked for, merged into one list. */
export async function loadPulls(
  states: readonly string[],
  query: string,
  signal: AbortSignal,
  how: LoadContext,
): Promise<PullList> {
  // The shown list is the visible screen's own read; one an event started is background work.
  const options = how.background ? undefined : { priority: "foreground" as const };
  const lists = await Promise.all(states.map((state) => pullsApi.list(state, query, signal, options, how.force)));
  const seen = new Set<string>();
  const pulls = lists
    .flatMap((list) => list.pulls)
    .filter((entry) => {
      const key = `${entry.project_id}:${entry.pull.number}`;
      return seen.has(key) ? false : (seen.add(key), true);
    });
  const failed = lists
    .flatMap((list) => list.failed)
    .filter((one, at, all) => all.findIndex((other) => other.project_id === one.project_id) === at);
  return { pulls, failed };
}

export const joinSentence = (parts: string[]) =>
  parts.length < 2 ? (parts[0] ?? "") : `${parts.slice(0, -1).join(", ")} and ${parts.at(-1)}`;
