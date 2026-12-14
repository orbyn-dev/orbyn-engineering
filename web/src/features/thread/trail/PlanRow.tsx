import { Check, ChevronRight, ListChecks, Loader2 } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { useRoute } from "../../../product/state/route";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { planSteps } from "../../../product/timeline/snapshots";
import type { PlanItem } from "../../../product/timeline/types";
import { Collapsible } from "../../../ui/Collapsible";
import { useOpenState } from "../../../ui/openState";
import { openActivityAt } from "../../panels";
import { useThreadOfTimeline, useTimelineRuns } from "../timeline/timelineThread";
import { pluralize } from "../tools/toolCalls";
import { BlockHead, FooterText } from "./blocks/BlockParts";

const WINDOW = 7;

function statusOf(status: string | null) {
  switch (status?.toLowerCase()) {
    case "done": case "completed": return "Completed";
    case "running": case "in_progress": return "In progress";
    case "failed": case "error": return "Failed";
    case "skipped": return "Skipped";
    case "canceled": case "cancelled": return "Cancelled";
    case "pending": case "not_started": return "Pending";
    default: return "Unconfirmed";
  }
}

/** Use an actual scrolling window so Find can still reveal every step in the DOM. */
function Checklist({ item, live, open }: { item: PlanItem; live: boolean; open: boolean }) {
  const list = useRef<HTMLOListElement>(null);
  const [edges, setEdges] = useState({ first: true, last: false });
  const long = item.steps.length > WINDOW;
  const current = item.steps.findIndex((step) => statusOf(step.status) === "In progress");
  const unfinished = item.steps.findIndex((step) => ["Pending", "Failed", "Unconfirmed"].includes(statusOf(step.status)));
  const focus = current >= 0 ? current : unfinished >= 0 ? unfinished : item.steps.length - 1;
  useEffect(() => {
    const element = list.current;
    if (!open || !long || !element) return;
    const frame = requestAnimationFrame(() => {
      const row = element.children[focus] as HTMLElement | undefined;
      if (row) element.scrollTop = row.offsetTop - (element.clientHeight - row.offsetHeight) / 2;
      setEdges({ first: element.scrollTop <= 1, last: element.scrollTop + element.clientHeight >= element.scrollHeight - 1 });
    });
    return () => cancelAnimationFrame(frame);
  }, [open, long, focus, item.steps.length]);
  const page = (direction: number) => {
    const element = list.current;
    if (element) element.scrollTop += direction * element.clientHeight;
  };
  return (
    <>
      {long ? (
        <div className="cf plan-pages">
          <button type="button" className="bt" disabled={edges.first} onClick={() => page(-1)}>Earlier steps</button>
          <button type="button" className="bt" disabled={edges.last} onClick={() => page(1)}>Later steps</button>
        </div>
      ) : null}
      <ol
        className={long ? "td plan-window" : "td"}
        ref={list}
        aria-label="Turn steps"
        tabIndex={long ? 0 : undefined}
        onScroll={long ? ({ currentTarget: el }) => setEdges({ first: el.scrollTop <= 1, last: el.scrollTop + el.clientHeight >= el.scrollHeight - 1 }) : undefined}
      >
        {item.steps.map((step, at) => {
          const status = statusOf(step.status);
          const done = status === "Completed";
          const active = status === "In progress" && live;
          return (
            <li key={at} className={`t1r ${done ? "tdone" : active ? "tnow" : ""}`} aria-current={active ? "step" : undefined}>
              <span className="bx">
                {done ? <Check size={12} aria-hidden /> : active ? <Loader2 size={12} className="spin" aria-hidden /> : null}
              </span>
              <span className="plan-text">{step.text}</span>
              <span data-find-skip className={done || status === "Pending" ? "sr-only" : "plan-state"} data-status={status}>
                {status === "In progress" && !live ? "Last in progress" : status}
              </span>
            </li>
          );
        })}
      </ol>
    </>
  );
}

/** Provider-reported execution steps. A saved session plan has a separate owner. */
export function PlanRow({ item, live }: { item: PlanItem; live: boolean }) {
  const [open, setOpen] = useOpenState(`plan:${item.key}`, false);
  const threadId = useThreadOfTimeline();
  const contextRuns = useTimelineRuns();
  const route = useRoute();
  const runId = item.runId;
  const previous = useThreadLogs((state) => {
    if (!open || !threadId || !runId || contextRuns) return undefined;
    return state.logs[threadId]?.events.findLast((e) => e.seq < item.seq && e.run_id === runId
      && e.event.type === "ACTIVITY_SNAPSHOT" && e.event.activityType === "plan" && e.event.replace !== false);
  });
  if (item.steps.length === 0) return null;
  const priorCount = previous?.event.type === "ACTIVITY_SNAPSHOT" ? planSteps(previous.event.content).length : 0;
  const statuses = item.steps.map((step) => statusOf(step.status));
  const count = (status: string) => statuses.filter((s) => s === status).length;
  const finished = count("Completed");
  const current = live ? item.steps[statuses.indexOf("In progress")] : null;
  const remaining = item.steps.length - finished - count("Skipped") - count("Cancelled") - count("Failed");
  const details = [
    ...["Failed", "Skipped", "Cancelled"].map((label) => count(label) ? `${count(label)} ${label.toLowerCase()}` : null),
    current?.text || (remaining ? `${remaining} remaining` : null),
  ].filter(Boolean).join(" · ");
  return (
    <section className="steps tc turn-plan" aria-label="Plan">
      <div className="tg">
        <Collapsible
          className="tcw"
          open={open}
          onOpenChange={setOpen}
          summaryClassName="tcr"
          summary={
            <>
              <span className="tic"><ListChecks size={14} aria-hidden /></span>
              <span className="lb">
                <span className="tla">Updated plan</span>
                <span className="tln">· {finished} of {item.steps.length} done</span>
                {details ? <span className="plan-detail">· {details}</span> : null}
              </span>
              <span className="du" />
              <span className="tcv"><ChevronRight size={14} aria-hidden /></span>
            </>
          }
        >
          <div className="cb">
            <BlockHead lead={<ListChecks size={14} />}>Plan</BlockHead>
            {priorCount && priorCount !== item.steps.length ? (
              <p className="plan-revision" data-find-skip>The plan changed from {priorCount} to {item.steps.length} steps.</p>
            ) : null}
            <Checklist item={item} live={live} open={open} />
            <div className="cf">
              <FooterText>{pluralize(item.steps.length, "step", "steps")}</FooterText>
              {threadId && runId && !contextRuns && route.name === "thread" && route.id === threadId ? (
                <button type="button" className="bt" onClick={() => openActivityAt(threadId, runId, item.seq)}>See in Activity</button>
              ) : null}
            </div>
          </div>
        </Collapsible>
      </div>
    </section>
  );
}
