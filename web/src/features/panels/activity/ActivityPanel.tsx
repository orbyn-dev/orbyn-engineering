import { memo, useEffect, useMemo, useRef, useState } from "react";
import { clockTime, fullTime } from "../../../lib/format";
import { useUi } from "../../../product/state/ui";
import { useThreadLogs } from "../../../product/state/threadLogs";
import type { ThreadLog, TimelineEntry, ToolItem } from "../../../product/timeline/types";
import { Empty } from "../../../product/ui/states";
import { toolFailed } from "../../../product/timeline/toolTrace";
import { BackgroundTasks } from "./BackgroundTasks";
import { FailedCall } from "./FailedCall";
import { hasThreadLedger, RedactionLedgerView, useRedactionLedger } from "./RedactionLedger";
import { ThisRun } from "./ThisRun";
import { filterActivity, summarizeActivity, type ActivityFilter } from "./activityView";

const FILTERS: { id: ActivityFilter; label: string }[] = [
  { id: "all", label: "All" },
  { id: "commands", label: "Commands" },
  { id: "edits", label: "Edits" },
];
/** A thread that has no log yet shares this one empty timeline: a selector that makes a new array on every
 *  store snapshot re-renders forever (the log stays unset until a thread's first event arrives). */
const NO_TIMELINE: ThreadLog["timeline"] = [];
const NO_ITEMS: ThreadLog["items"] = [];
const NO_BACKGROUND_TASKS: ThreadLog["backgroundTasks"] = {};

/** How many rows mount at first, and how many more each time the end of the list nears the view. */
const BATCH = 60;
type TimestampFormat = Parameters<typeof clockTime>[1];

const Row = memo(function Row({ entry, failed, threadId, format }: { entry: TimelineEntry; failed: ToolItem | undefined; threadId: string; format: TimestampFormat }) {
  return (
    <li data-tone={failed ? "error" : entry.tone}>
      <time dateTime={entry.ts} title={fullTime(entry.ts)}>
        {clockTime(entry.ts, format)}
      </time>
      <div>
        <span className="timeline-label">{entry.label}</span>
        {entry.detail ? <span className="timeline-detail">{entry.detail}</span> : null}
        {failed ? <FailedCall tool={failed} threadId={threadId} /> : null}
      </div>
    </li>
  );
});

/** The thread's activity. Remount it per thread so the filter starts at All. */
export function ActivityPanel({ threadId }: { threadId: string }) {
  const timeline = useThreadLogs((state) => state.logs[threadId]?.timeline ?? NO_TIMELINE);
  const items = useThreadLogs((state) => state.logs[threadId]?.items ?? NO_ITEMS);
  const backgroundTasks = useThreadLogs((state) => state.logs[threadId]?.backgroundTasks ?? NO_BACKGROUND_TASKS);
  const hasHeartbeat = useThreadLogs((state) => (state.logs[threadId]?.toolHeartbeat ?? null) !== null);
  const hasBackgroundTasks = Object.keys(backgroundTasks).length > 0;
  const ledger = useRedactionLedger(threadId);
  const showLedger = hasThreadLedger(ledger);
  const [filter, setFilter] = useState<ActivityFilter>("all");
  const [limit, setLimit] = useState(BATCH);
  const end = useRef<HTMLLIElement>(null);
  const timestampFormat = useUi((state) => state.timestampFormat);
  const newest = useMemo(() => filterActivity(timeline, filter).reverse(), [timeline, filter]);
  const summary = useMemo(() => summarizeActivity(timeline), [timeline]);
  const failedCalls = useMemo(() => new Map(items.flatMap((item) => (item.kind === "tool" && toolFailed(item) ? [[item.key, item] as const] : []))), [items]);
  const more = newest.length > limit;
  useEffect(() => {
    const mark = end.current;
    if (!mark || typeof IntersectionObserver === "undefined") return;
    const watch = new IntersectionObserver((seen) => seen.some((e) => e.isIntersecting) && setLimit((n) => n + BATCH), { rootMargin: "600px" });
    watch.observe(mark);
    return () => watch.disconnect();
  }, [more, limit]);
  if (timeline.length === 0 && !hasBackgroundTasks && !hasHeartbeat && !showLedger) return <Empty title="No activity yet" />;
  return (
    <>
      <ThisRun threadId={threadId} />
      <BackgroundTasks threadId={threadId} />
      {timeline.length > 0 ? (
        <>
          <div className="activity-head">
            <div className="segment" role="radiogroup" aria-label="Activity filter">
              {FILTERS.map(({ id, label }) => (
                <button key={id} type="button" role="radio" aria-checked={filter === id} onClick={() => { setFilter(id); setLimit(BATCH); }}>
                  {label}
                </button>
              ))}
            </div>
            {summary ? <span className="activity-summary">{summary}</span> : null}
          </div>
          {newest.length === 0 ? (
            <Empty title="Nothing matches this filter" />
          ) : (
            <ol className="timeline">
              {newest.slice(0, limit).map((entry) => (
                <Row key={`${entry.seq}-${entry.label}`} entry={entry} failed={entry.call ? failedCalls.get(entry.call) : undefined} threadId={threadId} format={timestampFormat} />
              ))}
              {more ? <li ref={end} aria-hidden /> : null}
            </ol>
          )}
        </>
      ) : null}
      {showLedger ? (
        <RedactionLedgerView
          state={ledger}
          onRetry={() => void ledger.reloadNow()}
          threadId={threadId}
          title="Crew ledger"
          hideWhenEmpty
        />
      ) : null}
    </>
  );
}
