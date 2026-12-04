import { useState } from "react";
import { clockTime, fullTime } from "../../../lib/format";
import { useUi } from "../../../product/state/ui";
import { useThreadLogs } from "../../../product/state/threadLogs";
import type { ThreadLog } from "../../../product/timeline/types";
import { Empty } from "../../../product/ui/states";
import { toolFailed } from "../../../product/timeline/toolTrace";
import { FailedCall } from "./FailedCall";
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

/** The thread's activity. Remount it per thread so the filter starts at All. */
export function ActivityPanel({ threadId }: { threadId: string }) {
  const timeline = useThreadLogs((state) => state.logs[threadId]?.timeline ?? NO_TIMELINE);
  const items = useThreadLogs((state) => state.logs[threadId]?.items ?? NO_ITEMS);
  const [filter, setFilter] = useState<ActivityFilter>("all");
  const timestampFormat = useUi((state) => state.timestampFormat);
  if (timeline.length === 0) return <Empty title="No activity yet" />;
  const shown = filterActivity(timeline, filter);
  const summary = summarizeActivity(timeline);
  const failedCalls = new Map(items.flatMap((item) => (item.kind === "tool" && toolFailed(item) ? [[item.key, item] as const] : [])));
  return (
    <>
      <ThisRun threadId={threadId} />
      <div className="activity-head">
        <div className="segment" role="radiogroup" aria-label="Activity filter">
          {FILTERS.map(({ id, label }) => (
            <button key={id} type="button" role="radio" aria-checked={filter === id} onClick={() => setFilter(id)}>
              {label}
            </button>
          ))}
        </div>
        {summary ? <span className="activity-summary">{summary}</span> : null}
      </div>
      {shown.length === 0 ? (
        <Empty title="Nothing matches this filter" />
      ) : (
        <ol className="timeline">
          {[...shown].reverse().map((entry) => {
            const failed = entry.call ? failedCalls.get(entry.call) : undefined;
            return (
              <li key={`${entry.seq}-${entry.label}`} data-tone={failed ? "error" : entry.tone}>
                <time dateTime={entry.ts} title={fullTime(entry.ts)}>
                  {clockTime(entry.ts, timestampFormat)}
                </time>
                <div>
                  <span className="timeline-label">{entry.label}</span>
                  {entry.detail ? <span className="timeline-detail">{entry.detail}</span> : null}
                  {failed ? <FailedCall tool={failed} threadId={threadId} /> : null}
                </div>
              </li>
            );
          })}
        </ol>
      )}
    </>
  );
}
