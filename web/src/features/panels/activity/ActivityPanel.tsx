import { memo, useEffect, useMemo, useRef, useState } from "react";
import { clockTime, fullTime } from "../../../lib/format";
import { useUi } from "../../../product/state/ui";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { useWorkspace } from "../../../product/state/workspace";
import { emptyLog } from "../../../product/timeline/projection";
import { Empty } from "../../../product/ui/states";
import { Button } from "../../../ui/controls";
import { BackgroundTasks } from "./BackgroundTasks";
import { CallEvidence } from "./FailedCall";
import { hasThreadLedger, RedactionLedgerView, useRedactionLedger } from "./RedactionLedger";
import { ThisRun } from "./ThisRun";
import { activityRows, filterActivity, summarizeActivity, type ActivityFilter, type ActivityRow } from "./activityView";
import { useActivityTarget } from "./activityTarget";
import "./ActivityPanel.css";

const FILTERS = ["all", "commands", "edits", "failures"] as const;
const BATCH = 60;

const Row = memo(function Row({ row, threadId, initialSeq }: { row: ActivityRow; threadId: string; initialSeq?: number }) {
  const { entry, failed, tool, label, steps, skill, receipt } = row;
  const format = useUi((state) => state.timestampFormat);
  const clock = clockTime(entry.ts, format);
  const details = useRef<HTMLDetailsElement>(null);
  const original = useRef<HTMLSpanElement>(null);
  const [open, setOpen] = useState(initialSeq === entry.seq);
  const long = (entry.detail?.length ?? 0) > 160;
  const close = () => {
    setOpen(false);
    details.current?.querySelector("summary")?.focus();
  };
  return (
    <li data-tone={failed ? "error" : entry.tone} data-activity-seq={entry.seq}>
      <div>
        <span className="timeline-label" ref={original} tabIndex={-1}>{label}</span>
        {entry.detail && !long ? <span className="timeline-detail">{entry.detail}</span> : null}
        {tool || long || steps?.length || skill || receipt ? (
          <details ref={details} open={open} onToggle={(event) => setOpen(event.currentTarget.open)}
            onKeyDown={(event) => {
              if (open && event.key === "Escape") { event.stopPropagation(); event.preventDefault(); close(); }
            }}>
            <summary>{receipt ? "Plan receipt" : skill ? "Skill details" : long ? "Original assignment" : "Show details"}</summary>
            {open ? (
              <div className="activity-drawer">
                {receipt && <div className="activity-evidence">
                  {receipt.status === "Incomplete receipt"
                    ? <p>The preparation event is missing from the loaded activity. Inclusion is unconfirmed.</p>
                    : receipt.status === "Included"
                    ? <p>The adapter started with this plan revision. This does not confirm model understanding or verification.</p>
                    : <><p>The service prepared this revision. No adapter start is confirmed for this attempt in the loaded events.</p>
                      <p>{receipt.masking}</p></>}
                </div>}
                {skill && <div className="activity-evidence">
                  <p>Source · {skill.source}</p>
                  {skill.source === "Library" && <p>Library revision · <code>{skill.revision ?? "Unknown"}</code></p>}
                  <p>SHA-256 · <code>{skill.digest}</code></p>
                </div>}
                {long ? <p>{entry.detail}</p> : null}
                {steps?.map((step, index) => <p key={index}>{index + 1}. {step.text}{step.status ? ` · ${step.status}` : ""}</p>)}
                {tool ? <CallEvidence tool={tool} threadId={threadId} label={label} /> : null}
                <Button small tone="quiet" onClick={() => {
                  setOpen(false);
                  original.current?.focus();
                  original.current?.scrollIntoView?.({ block: "nearest" });
                }}>Locate original event</Button>
              </div>
            ) : null}
          </details>
        ) : null}
      </div>
      <time dateTime={clock ? entry.ts : undefined} title={clock ? fullTime(entry.ts) : undefined}>{clock || "Time unknown"}</time>
    </li>
  );
});

function Filters({ filter, change }: { filter: ActivityFilter; change: (filter: ActivityFilter) => void }) {
  return (
    <div className="segment" role="radiogroup" aria-label="Activity filter">
      {FILTERS.map((id, index) => (
        <button key={id} type="button" role="radio" tabIndex={filter === id ? 0 : -1} aria-checked={filter === id}
          onClick={() => change(id)}
          onKeyDown={(event) => {
            const step = ["ArrowRight", "ArrowDown"].includes(event.key) ? 1 : ["ArrowLeft", "ArrowUp"].includes(event.key) ? -1 : 0;
            if (!step) return;
            event.preventDefault();
            const next = (index + step + FILTERS.length) % FILTERS.length;
            change(FILTERS[next]!);
            event.currentTarget.parentElement?.querySelectorAll("button")[next]?.focus();
          }}>
          {id[0]!.toUpperCase() + id.slice(1)}
        </button>
      ))}
    </div>
  );
}

/** Keep older rows stable until the reader explicitly returns to incoming events. */
function useLiveEdge(latest: number) {
  const root = useRef<HTMLDivElement>(null);
  const [edge, setEdge] = useState<number | null>(null);
  const newest = useRef(latest);
  useEffect(() => { newest.current = latest; }, [latest]);
  useEffect(() => {
    const panel = root.current?.closest(".tabpanel");
    if (!panel) return;
    const scroll = () => {
      if (panel.scrollTop > 0) setEdge((before) => before ?? newest.current);
      else setEdge(null);
    };
    panel.addEventListener("scroll", scroll);
    return () => panel.removeEventListener("scroll", scroll);
  }, []);
  return { root, edge, resume: () => { setEdge(null); root.current?.scrollIntoView?.({ block: "start" }); } };
}

/** A fresh target also needs to reveal its row when Activity is already mounted. */
export function ActivityDestination({ threadId }: { threadId: string }) {
  const pending = useActivityTarget((state) => state.pending?.threadId === threadId ? state.pending : null);
  const [target, setTarget] = useState(pending);
  useEffect(() => {
    if (pending && useActivityTarget.getState().pending === pending) {
      setTarget(pending);
      useActivityTarget.setState({ pending: null });
    }
  }, [pending]);
  return <ActivityPanel key={target?.request ?? 0} threadId={threadId} initialRunId={target?.runId} initialSeq={target?.seq} />;
}

/** The panel host keys this component by thread. A direct opening covers the entire thread. */
export function ActivityPanel({ threadId, initialRunId, initialSeq }: { threadId: string; initialRunId?: string; initialSeq?: number }) {
  const log = useThreadLogs((state) => state.logs[threadId] ?? emptyLog);
  const stream = useThreadLogs((state) => state.streams[threadId]?.status);
  const activeRun = useWorkspace((state) => state.threads[threadId]?.active_run?.id);
  const ledger = useRedactionLedger(threadId);
  const showLedger = hasThreadLedger(ledger);
  const [filter, setFilter] = useState<ActivityFilter>("all");
  const [query, setQuery] = useState("");
  const [run, setRun] = useState(initialRunId);
  const [overview, setOverview] = useState(initialSeq === undefined);
  const [limit, setLimit] = useState(BATCH);
  const end = useRef<HTMLLIElement>(null);
  // Imported transcripts are not a source of service receipts. A run-bearing thread cannot move projects.
  const receiptThread = useWorkspace((state) => {
    const thread = state.threads[threadId];
    if (!thread || thread.id !== threadId || thread.scratch || thread.project_removed || thread.source || thread.imported_at ||
        state.projects.error || thread.lifecycle?.parent_thread_id) return undefined;
    return state.projects.data?.some((project) => project.id === thread.project_id && project.trusted && !project.scratch && !project.library)
      ? threadId : undefined;
  });
  const rows = useMemo(() => activityRows(log, receiptThread).reverse(), [log, receiptThread]);
  const { root, edge, resume } = useLiveEdge(rows[0]?.entry.seq ?? 0);
  const latestRun = run ?? initialRunId ?? activeRun ?? rows.find((row) => row.runId)?.runId;
  const scoped = useMemo(() => run ? rows.filter((row) => row.runId === run) : rows, [rows, run]);
  const matching = useMemo(() => filterActivity(scoped, filter, query), [scoped, filter, query]);
  const summary = useMemo(() => summarizeActivity(scoped), [scoped]);
  const format = useUi((state) => state.timestampFormat);
  const first = scoped.findLast((row) => row.action)?.entry.ts;
  const last = scoped.find((row) => row.action)?.entry.ts;
  const total = useMemo(() => summarizeActivity(rows).count, [rows]);
  const filtered = filter !== "all" || !!query.trim();
  const visible = edge === null ? matching : matching.filter((row) => row.entry.seq <= edge);
  const newer = matching.length - visible.length;
  const selected = overview && !filtered
    ? visible.filter((row, index) => index < 6 || row.failed || row.entry.tone === "attention")
    : visible;
  const target = initialSeq === undefined ? -1 : selected.findIndex((row) => row.entry.seq === initialSeq);
  // A deep link to an old event must not mount the whole thread to reach it.
  const [includeNewer, setIncludeNewer] = useState(false);
  const start = includeNewer || filtered || overview || target < BATCH ? 0 : target - Math.floor(BATCH / 2);
  const shown = start + limit;
  const more = selected.length > shown;
  const partial = (stream && stream !== "live") || (log.events[0]?.seq ?? 1) > 1;
  useEffect(() => {
    const mark = end.current;
    if (!mark || typeof IntersectionObserver === "undefined") return;
    const watch = new IntersectionObserver((seen) => seen.some((e) => e.isIntersecting) && setLimit((n) => n + BATCH), { rootMargin: "600px" });
    watch.observe(mark);
    return () => watch.disconnect();
  }, [more, shown]);
  const anchored = useRef(false);
  useEffect(() => {
    if (target < 0 || anchored.current) return;
    const anchor = root.current?.querySelector<HTMLElement>(`[data-activity-seq="${initialSeq}"] .timeline-label`);
    if (anchor) { anchor.focus(); anchored.current = true; }
  }, [initialSeq, target, root]);
  const changeFilter = (next: ActivityFilter) => { setFilter(next); setLimit(BATCH); };
  const count = matching.reduce((sum, row) => sum + Number(!!row.action), 0);
  const matches = matching.length === count
    ? `${count} matching ${count === 1 ? "call" : "calls"} · ${total} ${partial ? "loaded" : "in thread"}`
    : `${matching.length} matching ${matching.length === 1 ? "event" : "events"} · ${rows.length} ${partial ? "loaded" : "in thread"}`;
  const liveWork = log.toolHeartbeat || Object.keys(log.backgroundTasks).length > 0 ||
    (activeRun && log.items.some((item) => item.kind === "tool" && !item.done));
  return (
    <div className="activity-view" ref={root}>
      <ThisRun threadId={threadId} />
      <BackgroundTasks threadId={threadId} />
      {!rows.length && !liveWork && !showLedger ? <Empty title={partial ? "Activity unavailable" : "No activity yet"} /> : null}
      {rows.length > 0 ? (
        <>
          <div className="activity-controls">
            <div className="activity-scope">
              <select aria-label="Activity scope" value={run ? "run" : "thread"} onChange={(event) => {
                setRun(event.target.value === "run" ? latestRun ?? undefined : undefined);
                setLimit(BATCH);
              }}>
                <option value="thread">Entire thread</option>
                {latestRun ? <option value="run">This run</option> : null}
              </select>
              {summary.span && first && last ? <span>{clockTime(first, format)}–{clockTime(last, format)}</span> : null}
            </div>
            <div className="segment" aria-label="Activity view" role="group">
              <button type="button" aria-pressed={overview} onClick={() => { setOverview(true); setLimit(BATCH); }}>Overview</button>
              <button type="button" aria-pressed={!overview} onClick={() => { setOverview(false); setLimit(BATCH); }}>All events</button>
            </div>
            <input type="search" aria-label="Search activity" placeholder="Search activity" value={query}
              onChange={(event) => { setQuery(event.target.value); setLimit(BATCH); }} />
            <div className="activity-summary">
              <span><b>{summary.count}</b>{partial ? "Tool calls loaded" : "Tool calls"}</span>
              {summary.span ? <span><b>{summary.span}</b>First to last call, including gaps</span> : null}
            </div>
            <Filters filter={filter} change={changeFilter} />
            {filtered ? <div className="activity-matches">
              <span role="status">{matches}</span>
              <Button small tone="quiet" onClick={() => { changeFilter("all"); setQuery(""); }}>Clear filter</Button>
            </div> : <span className="timeline-detail">{overview ? "Selected events" : "All events"} · Newest first</span>}
          </div>
          {newer || start > 0 ? (
            <button type="button" className="bt activity-live" onClick={() => {
              setIncludeNewer(true);
              setLimit(BATCH);
              resume();
            }}>
              {newer ? `${newer} newer ${newer === 1 ? "event" : "events"} · ` : ""}Jump to live
            </button>
          ) : null}
          {selected.length === 0 ? <Empty title={run && !filtered ? "No events loaded for this run" : "Nothing matches this filter"} /> : (
            <ol className="timeline">
              {selected.slice(start, shown).map((row) => (
                <Row key={row.entry.seq} row={row} threadId={threadId} initialSeq={initialSeq} />
              ))}
              {more ? <li ref={end}><Button small tone="quiet" onClick={() => setLimit(limit + BATCH)}>Show older events</Button></li> : null}
            </ol>
          )}
        </>
      ) : null}
      {showLedger ? <RedactionLedgerView state={ledger} onRetry={() => void ledger.reloadNow()} threadId={threadId} title="Crew ledger" hideWhenEmpty /> : null}
    </div>
  );
}
