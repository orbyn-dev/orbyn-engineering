import { useEffect, useState } from "react";
import { runLinkClient, useCrewFlag } from "../../crew";
import { detailsKey, type PullRowEntry } from "./pullModel";

/** How many run link reads run at once, the top of the list first. */
const CONCURRENT = 4;

const NONE: ReadonlySet<string> = new Set();

/**
 * Which of these pull requests a crew run made, by `detailsKey`, from the run link client. The read answers one pull
 * request at a time and only from the ledger of the device that ran the crew, so a pull request it does not name (a
 * `404`, another device, or a read that failed) keeps no marker rather than an empty one. Crew Preview is in the key
 * and the client asks nothing while it is off, so no Crew route is called then and the browser logs no `404`.
 */
export function usePullRuns(entries: readonly PullRowEntry[]): ReadonlySet<string> {
  const crewPreview = useCrewFlag();
  const [runs, setRuns] = useState<ReadonlySet<string>>(NONE);
  useEffect(() => {
    const abort = new AbortController();
    const keys = new Set(entries.map((entry) => detailsKey(entry.project_id, entry.pull.number, entry.repo_id)));
    // A row that left the list takes its marker with it; the rows still here keep theirs while this read runs.
    setRuns((known) => {
      const kept = new Set([...known].filter((key) => keys.has(key)));
      return kept.size === known.size ? known : kept;
    });
    // Crew Preview off: the client asks nothing, so no marker survives it.
    if (!crewPreview) {
      setRuns(NONE);
      return;
    }
    // `crew_run_link` resolves by project path (primary repository only), so secondary-repository rows stay unlinked.
    const primary = entries.filter((entry) => !entry.repo_id);
    if (primary.length === 0) return;
    // Each answered read settles its own row: a hit adds the marker, a miss or a failure takes it away, so a row keeps its
    // marker until its own read says otherwise and nothing flickers while the pass runs.
    const settle = (key: string, made: boolean) =>
      setRuns((known) => {
        if (known.has(key) === made) return known;
        const next = new Set(known);
        if (made) next.add(key);
        else next.delete(key);
        return next;
      });
    let next = 0;
    const worker = async () => {
      while (next < primary.length && !abort.signal.aborted) {
        const entry = primary[next++]!;
        try {
          const link = await runLinkClient().forPull(entry.project_id, entry.pull.number, abort.signal);
          if (abort.signal.aborted) continue;
          settle(detailsKey(entry.project_id, entry.pull.number, entry.repo_id), link !== null);
        } catch {
          // A read that failed says no crew run made it, which is the same row: no marker at all.
          if (!abort.signal.aborted) settle(detailsKey(entry.project_id, entry.pull.number, entry.repo_id), false);
        }
      }
    };
    void Promise.all(Array.from({ length: Math.min(CONCURRENT, primary.length) }, worker));
    return () => abort.abort();
  }, [entries, crewPreview]);
  return runs;
}
