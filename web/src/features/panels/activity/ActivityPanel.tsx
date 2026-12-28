import { type ReactNode, memo, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { clockTime, fullTime } from "../../../lib/format";
import { useUi } from "../../../product/state/ui";
import { useConnection } from "../../../product/state/connection";
import { navigate, type Route } from "../../../product/state/route";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { useWorkspace } from "../../../product/state/workspace";
import { emptyLog } from "../../../product/timeline/projection";
import { Empty } from "../../../product/ui/states";
import { Button } from "../../../ui/controls";
import { NativeSelect } from "../../../ui/native";
import { BackgroundTasks } from "./BackgroundTasks";
import { CallEvidence } from "./FailedCall";
import { hasThreadLedger, RedactionLedgerView, useRedactionLedger } from "./RedactionLedger";
import { groupOverview, overviewOutcome } from "./activityOverview";
import { hasLiveRunWork, ThisRun } from "./ThisRun";
import { activityRows, filterActivity, summarizeActivity, type ActivityFilter, type ActivityRow } from "./activityView";
import { trustedReceiptThread } from "./skillEvidence";
import { useActivityTarget } from "./activityTarget";
import "./ActivityPanel.css";

const FILTERS = ["all", "commands", "edits", "failures"] as const;
const BATCH = 60;
const liveStatus = new Map([
  ["admitted", "Admitted"], ["starting", "Starting"], ["running", "Running"], ["awaiting_approval", "Awaiting approval"],
]);
const UNSAFE_SKILL_ID = /[\\/:\p{Cc}\p{Cf}]|\[(?:redacted|masked|hidden)\]|•{4}/iu;

function skillLinkRoute(skill: ActivityRow["skill"]): Route | null {
  if (!skill) return null;
  const id = skill.id.trim();
  if (!id || id === "." || id === ".." || UNSAFE_SKILL_ID.test(id)) return null;
  // SkillsPage matches route.skill against the Library catalog; Device-local skills open Skills directly.
  return skill.source === "Library" ? { name: "skills", skill: id } : { name: "skills" };
}

function isToolsSettingsRelevant(row: Pick<ActivityRow, "failed" | "tool" | "action">): boolean {
  if (!row.tool) return false;
  if (row.failed) return true;
  const name = row.tool.name.trim();
  return /^(?:mcp|connector)[._:-]|__/i.test(name) || row.action === "other";
}

const Row = memo(function Row({ row, threadId, initialSeq }: { row: ActivityRow; threadId: string; initialSeq?: number }) {
  const { entry, failed, tool, action, label, steps, skill, receipt } = row;
  const skillRoute = skillLinkRoute(skill);
  const showToolsSettings = isToolsSettingsRelevant({ failed, tool, action });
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
                    ? <p>Incomplete record.</p>
                    : receipt.status === "Included"
                    ? <p>Sent to engine.</p>
                    : <><p>Prepared (start not recorded).</p>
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
                <div className="activity-drawer-acts">
                  {skillRoute ? (
                    <Button small tone="quiet" onClick={() => navigate(skillRoute)}>Open in Skills</Button>
                  ) : null}
                  {showToolsSettings ? (
                    <Button small tone="quiet" onClick={() => navigate({ name: "plugins", plugin: "mcp" })}>Tools &amp; connectors</Button>
                  ) : null}
                  <Button small tone="quiet" onClick={() => {
                    setOpen(false);
                    original.current?.focus();
                    original.current?.scrollIntoView?.({ block: "nearest" });
                  }}>Locate original event</Button>
                </div>
              </div>
            ) : null}
          </details>
        ) : null}
      </div>
      <time dateTime={clock ? entry.ts : undefined} title={clock ? fullTime(entry.ts) : undefined}>{clock || "Time unknown"}</time>
    </li>
  );
});

function ReadGroup({ group, threadId, expanded, toggle }: {
  group: ActivityRow[]; threadId: string; expanded: boolean; toggle(): void;
}) {
  const [limit, setLimit] = useState(BATCH);
  return <li className="activity-group"><div>
    <button type="button" className="activity-disclosure" aria-expanded={expanded} onClick={toggle}>
      {group[0]!.label.replace(/^Read /, "Read · ")} × {group.length}
    </button>
    {expanded && <ol className="timeline">
      {group.slice(0, limit).map((row) => <Row key={row.entry.seq} row={row} threadId={threadId} />)}
      {limit < group.length && <li><Button small onClick={() => setLimit(limit + BATCH)}>Show older reads</Button></li>}
    </ol>}
  </div></li>;
}

function Filters({ filter, change }: { filter: ActivityFilter; change: (filter: ActivityFilter) => void }) {
  return (
    <div className="activity-filters" role="radiogroup" aria-label="Activity filter">
      {FILTERS.map((id, index) => (
        <button key={id} type="button" className="activity-chip" role="radio" tabIndex={filter === id ? 0 : -1} aria-checked={filter === id}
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
function useLiveEdge(latest: number, reviewing: boolean) {
  const root = useRef<HTMLDivElement>(null);
  const [edge, setEdge] = useState<number | null>(null);
  const newest = useRef(latest);
  useEffect(() => { newest.current = latest; }, [latest]);
  useEffect(() => {
    const panel = root.current?.closest(".tabpanel");
    if (!panel || reviewing) return;
    const scroll = () => {
      if (panel.scrollTop > 0) setEdge((before) => before ?? newest.current);
      else setEdge(null);
    };
    panel.addEventListener("scroll", scroll);
    return () => panel.removeEventListener("scroll", scroll);
  }, [reviewing]);
  return { root, edge, freeze: () => setEdge((before) => before ?? latest), resume: () => { setEdge(null); root.current?.scrollIntoView?.({ block: "start" }); } };
}

export interface ActivitySections { workLog?: ReactNode; details: ReactNode; linked: ReactNode }

type ActivitySection = "worklog" | "events" | "details" | "linked";

/** A fresh target also needs to reveal its row when Activity is already mounted. */
export function ActivityDestination({ threadId, sections }: { threadId: string; sections?: ActivitySections }) {
  const pending = useActivityTarget((state) => state.pending?.threadId === threadId ? state.pending : null);
  const [target, setTarget] = useState(pending);
  const [section, setSection] = useState<ActivitySection>(pending?.section ?? "events");
  useEffect(() => {
    if (pending && useActivityTarget.getState().pending === pending) {
      setTarget(pending);
      setSection(pending.section ?? "events");
      useActivityTarget.setState({ pending: null });
    }
  }, [pending]);
  const hasWorkLog = Boolean(sections?.workLog);
  const activeSection: ActivitySection = section === "worklog" && !hasWorkLog ? "events" : section;
  return (
    <>
      {sections && (
        <div className="segment activity-sections" role="group" aria-label="Activity section">
          {hasWorkLog ? (
            <button type="button" data-activity-section="worklog" aria-pressed={activeSection === "worklog"} onClick={() => setSection("worklog")}>Work log</button>
          ) : null}
          <button type="button" data-activity-section="events" aria-pressed={activeSection === "events"} onClick={() => setSection("events")}>Events</button>
          <button type="button" data-activity-section="details" aria-pressed={activeSection === "details"} onClick={() => setSection("details")}>Details</button>
          <button type="button" data-activity-section="linked" aria-pressed={activeSection === "linked"} onClick={() => setSection("linked")}>Linked threads</button>
        </div>
      )}
      {sections && activeSection === "worklog" && sections.workLog ? sections.workLog
        : sections && (activeSection === "details" || activeSection === "linked") ? sections[activeSection]
        : <ActivityPanel key={target?.request ?? 0} threadId={threadId} initialRunId={target?.section === "events" ? target.runId : undefined} initialSeq={target?.section === "events" ? target.seq : undefined} />}
    </>
  );
}

/** The panel host keys this component by thread. A direct opening covers the entire thread. */
export function ActivityPanel({ threadId, initialRunId, initialSeq }: { threadId: string; initialRunId?: string; initialSeq?: number }) {
  const log = useThreadLogs((state) => state.logs[threadId] ?? emptyLog);
  const stream = useThreadLogs((state) => state.streams[threadId]?.status);
  const activeRun = useWorkspace((state) => {
    const thread = state.threads[threadId];
    return thread?.id === threadId && thread.active_run?.thread_id === threadId ? thread.active_run : undefined;
  });
  const ledger = useRedactionLedger(threadId);
  const showLedger = hasThreadLedger(ledger);
  const [filter, setFilter] = useState<ActivityFilter>("all");
  const [query, setQuery] = useState("");
  const [run, setRun] = useState(initialRunId);
  const [overview, setOverview] = useState(initialSeq === undefined);
  const [limit, setLimit] = useState(BATCH);
  const end = useRef<HTMLLIElement>(null);
  const local = useConnection((state) => !state.remote);
  const trusted = useWorkspace((state) => trustedReceiptThread(state, threadId));
  const receiptThread = local && trusted && stream !== "failed" ? threadId : undefined;
  const rows = useMemo(() => activityRows(log, receiptThread).reverse(), [log, receiptThread]);
  const [reviewSnapshot, setReviewSnapshot] = useState<Set<number> | null>(null);
  const reviewing = reviewSnapshot !== null;
  const [reviewLimit, setReviewLimit] = useState(BATCH);
  const [expanded, setExpanded] = useState<Set<number>>(() => new Set());
  const { root, edge, freeze, resume } = useLiveEdge(rows[0]?.entry.seq ?? 0, reviewing);
  const returnTop = useRef<number | null>(null);
  const reviewButton = useRef<HTMLButtonElement>(null);
  const backButton = useRef<HTMLButtonElement>(null);
  const searchInput = useRef<HTMLInputElement>(null);
  const timelineRef = useRef<HTMLOListElement>(null);
  const pendingFocus = useRef<"search" | "timeline" | null>(null);
  useLayoutEffect(() => {
    const panel = root.current?.closest(".tabpanel");
    if (reviewing) {
      backButton.current?.focus({ preventScroll: true });
      backButton.current?.scrollIntoView?.({ block: "nearest" });
    } else if (returnTop.current !== null) {
      (reviewButton.current ?? root.current?.querySelector("select"))?.focus({ preventScroll: true });
      if (panel) panel.scrollTop = returnTop.current;
      returnTop.current = null;
    }
  }, [reviewing, root]);
  const scoped = useMemo(() => run ? rows.filter((row) => row.runId === run) : rows, [rows, run]);
  const matching = useMemo(() => filterActivity(scoped, filter, query), [scoped, filter, query]);
  const summary = useMemo(() => summarizeActivity(scoped), [scoped]);
  const format = useUi((state) => state.timestampFormat);
  const range = useMemo(() => {
    if (!summary.span) return "";
    let first = Infinity;
    let last = -Infinity;
    for (const row of scoped) if (row.action) {
      const at = Date.parse(row.entry.ts);
      first = Math.min(first, at);
      last = Math.max(last, at);
    }
    const minute = (at: number) => clockTime(new Date(at).toISOString(), format).replace(/:(\d\d):(\d\d)/, ":$1");
    const from = new Date(first);
    const to = new Date(last);
    if (from.toDateString() === to.toDateString()) return `${minute(first)}–${minute(last)}`;
    const date = new Intl.DateTimeFormat(undefined, {
      month: "short", day: "numeric", year: from.getFullYear() === to.getFullYear() ? undefined : "numeric",
    });
    return `${date.format(from)} ${minute(first)} – ${date.format(to)} ${minute(last)}`;
  }, [scoped, summary.span, format]);
  const total = useMemo(() => summarizeActivity(rows).count, [rows]);
  const filtered = filter !== "all" || !!query.trim();
  const visible = edge === null ? matching : matching.filter((row) => row.entry.seq <= edge);
  const newer = matching.length - visible.length;
  const outcome = useMemo(() => overviewOutcome(scoped, log.events, run), [scoped, log.events, run]);
  const latestRun = run ?? initialRunId ?? activeRun?.id ?? outcome.latestRunId ?? rows.find((row) => row.runId)?.runId;
  const groups = useMemo(() => {
    if (!overview || filtered) return null;
    return groupOverview(edge === null ? scoped : scoped.filter((row) => row.entry.seq <= edge), log.events)
      .filter(([row], index) => index < 6 || row!.failed || row!.entry.tone === "attention");
  }, [overview, filtered, scoped, edge, log.events]);
  const selected = reviewSnapshot ? outcome.failures.filter((row) => reviewSnapshot.has(row.entry.seq)) : groups ? groups.map((group) => group[0]!) : visible;
  const target = initialSeq === undefined ? -1 : selected.findIndex((row) => row.entry.seq === initialSeq);
  // A deep link to an old event must not mount the whole thread to reach it.
  const [includeNewer, setIncludeNewer] = useState(false);
  const start = includeNewer || filtered || overview || target < BATCH ? 0 : target - Math.floor(BATCH / 2);
  const shown = start + (reviewing ? reviewLimit : limit);
  const more = selected.length > shown;
  const partial = (stream && stream !== "live") || (log.events[0]?.seq ?? 1) > 1;
  useEffect(() => {
    const mark = end.current;
    if (!mark || typeof IntersectionObserver === "undefined") return;
    const watch = new IntersectionObserver((seen) => seen.some((e) => e.isIntersecting) && (reviewing ? setReviewLimit : setLimit)((n) => n + BATCH), { rootMargin: "600px" });
    watch.observe(mark);
    return () => watch.disconnect();
  }, [more, shown, reviewing]);
  const anchored = useRef(false);
  useEffect(() => {
    const target = pendingFocus.current;
    if (!target) return;
    if (target === "search" && filtered) return;
    if (target === "timeline" && (newer > 0 || start > 0)) return;
    pendingFocus.current = null;
    const active = document.activeElement;
    if (active === null || active === document.body || active === document.documentElement) {
      if (target === "search") searchInput.current?.focus({ preventScroll: true });
      else timelineRef.current?.focus({ preventScroll: true });
    }
  }, [filtered, newer, start]);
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
  const liveWork = Object.keys(log.backgroundTasks).length > 0 || hasLiveRunWork(log, activeRun);
  const currentStatus = activeRun && !activeRun.ended_at && !log.runs[activeRun.id]?.endedAt && (!run || activeRun.id === run)
    ? liveStatus.get(activeRun.state) : undefined;
  const status = currentStatus ?? { finished: "Finished", started: "Started", error: "Error", interrupted: "Interrupted",
    cancelled: "Cancelled", unknown: "Status unknown" }[outcome.status];
  const failures = reviewing ? selected.length : outcome.failures.length;
  const incoming = outcome.failures.length - failures;
  const snapshotFailures = () => {
    setReviewLimit(BATCH);
    setReviewSnapshot(new Set(outcome.failures.map((row) => row.entry.seq)));
  };
  const failureText = `${failures} recorded ${failures === 1 ? "failure" : "failures"}${partial ? " in loaded events" : ""} · Recovery unknown`;
  return (
    <div className="activity-view" ref={root}>
      <ThisRun threadId={threadId} />
      <BackgroundTasks threadId={threadId} />
      {!rows.length && !liveWork && !showLedger ? <Empty title={partial ? "Activity unavailable" : "No activity yet"} /> : null}
      {rows.length > 0 ? (
        <>
          {reviewing ? <div className="activity-controls">
            <button className="btn btn-secondary btn-small" type="button" ref={backButton}
              onClick={() => setReviewSnapshot(null)}>Back to overview</button>
            <strong>{run ? "This run" : "Entire thread"} · Failures</strong>
            <span role="status">{failures ? failureText : "No recorded failures in loaded events"}</span>
            <span>Newest first</span>
          </div> : <div className="activity-controls">
            <div className="activity-scope">
              <NativeSelect
                ariaLabel="Activity scope"
                value={run ? "run" : "thread"}
                options={[
                  { value: "thread", label: "Entire thread" },
                  ...(latestRun ? [{ value: "run", label: "This run" }] : []),
                ]}
                onChange={(value) => {
                  setRun(value === "run" ? latestRun ?? undefined : undefined);
                  setLimit(BATCH);
                }}
              />
              <div className="segment" aria-label="Activity view" role="group">
              <button type="button" aria-pressed={overview} onClick={() => { setOverview(true); setLimit(BATCH); }}>Overview</button>
              <button type="button" aria-pressed={!overview} onClick={() => { setOverview(false); setLimit(BATCH); }}>All events</button>
            </div>
            </div>
            <div className="activity-status-line">
              {overview ? <strong>{run ? "This run" : "Latest run"} · {status}</strong> : null}
              <span className="activity-summary-inline">
                <b>{summary.count}</b> {summary.count === 1 ? "tool call" : "tool calls"}{partial ? " loaded" : ""}
                {summary.span ? <> · <b>{summary.span}</b></> : null}
                {range ? <> · <span>{range}</span></> : null}
              </span>
              {overview && failures > 0 ? <>
                <span className="activity-failure-text">{failureText}</span>
                <button type="button" className="btn btn-secondary btn-small" ref={reviewButton} onClick={() => {
                  returnTop.current = root.current?.closest(".tabpanel")?.scrollTop ?? 0;
                  freeze();
                  snapshotFailures();
                }}>Review failures</button>
              </> : null}
            </div>
            <div className="activity-filter-bar">
              <input ref={searchInput} type="search" aria-label="Search activity" placeholder="Search activity" value={query}
                onChange={(event) => { setQuery(event.target.value); setLimit(BATCH); }} />
              <Filters filter={filter} change={changeFilter} />
            </div>
            {filtered ? <div className="activity-matches">
              <span role="status">{matches}</span>
              <Button small tone="quiet" onClick={() => { pendingFocus.current = "search"; changeFilter("all"); setQuery(""); }}>Clear filter</Button>
            </div> : null}
          </div>}
          {incoming > 0 && <button type="button" className="bt activity-live" onClick={() => {
            snapshotFailures();
            backButton.current?.focus();
            backButton.current?.scrollIntoView?.({ block: "nearest" });
          }}>{incoming} newer {incoming === 1 ? "failure" : "failures"} · Jump to live</button>}
          {!reviewing && (newer || start > 0) ? (
            <button type="button" className="bt activity-live" onClick={() => {
              pendingFocus.current = "timeline";
              setIncludeNewer(true);
              setLimit(BATCH);
              resume();
            }}>
              {newer ? `${newer} newer ${newer === 1 ? "event" : "events"} · ` : ""}Jump to live
            </button>
          ) : null}
          {selected.length === 0 ? <Empty title={run && !filtered ? "No events loaded for this run" : "Nothing matches this filter"} /> : (
            <ol className="timeline" ref={timelineRef} tabIndex={-1}>
              {selected.slice(start, shown).map((row, index) => {
                const group = !reviewing && groups?.[start + index];
                const seq = row.entry.seq;
                return group && group.length > 1
                  ? <ReadGroup key={seq} group={group} threadId={threadId} expanded={expanded.has(seq)}
                      toggle={() => setExpanded((before) => {
                        const next = new Set(before);
                        if (next.has(seq)) next.delete(seq); else next.add(seq);
                        return next;
                      })} />
                  : <Row key={seq} row={row} threadId={threadId} initialSeq={initialSeq} />;
              })}
              {more ? <li ref={end}><Button small tone="quiet" onClick={() => reviewing ? setReviewLimit(reviewLimit + BATCH) : setLimit(limit + BATCH)}>Show older events</Button></li> : null}
            </ol>
          )}
        </>
      ) : null}
      {showLedger ? <RedactionLedgerView state={ledger} onRetry={() => void ledger.reloadNow()} threadId={threadId} title="Crew ledger" hideWhenEmpty /> : null}
    </div>
  );
}
