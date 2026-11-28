import { useMemo } from "react";
import { useAsync } from "../../../../lib/useAsync";
import { needsApi } from "../../needsyou/api";
import { watchOf } from "./liveWatch";
import { WatchOnMain } from "./Watch";

/**
 * Watch on main, above the Review queue: the strip, and while main is broken the merges that may have caused it. Read-only; a read that
 * fails draws nothing here and leaves the queue as it was.
 */
export function WatchSection() {
  const read = useAsync("watch-on-main-live", (signal) => needsApi.watch(signal), { keep: true });
  const data = useMemo(() => (read.status === "ready" ? watchOf(read.data) : null), [read]);
  if (!data) return null;
  return (
    <section aria-label="Watch on main">
      <WatchOnMain data={data} />
    </section>
  );
}
