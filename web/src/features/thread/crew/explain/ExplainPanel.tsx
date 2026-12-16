import { useId, useMemo, useState } from "react";
import type { WireThreadEvent } from "../../../../api/types";
import type { SessionContext } from "../../../../generated/SessionContext";
import type { SessionQuestion } from "../../../../generated/SessionQuestion";
import type { ThreadItem } from "../../../../product/timeline/types";
import { entryForMessage, type TimelineEntry } from "../../../../product/timeline/timeline";
import {
  compactionEntriesOf,
  contextEvidenceOf,
  groupedToolCalls,
  outlineOf,
  searchTranscript,
  timelineOf,
  type CompactionEntry,
} from "./evidenceModel";
import { ContextEvidenceView } from "./ContextEvidenceView";
import { contextEvidenceFromSession } from "./contextEvidence";
import { ProgressReportCard } from "./ProgressReportCard";
import { progressReportOf, type ProgressReport } from "./progressReport";
import { skillEvidenceOf } from "./skillEvidence";
import { QuestionList } from "../questions/QuestionList";
import { questionOutlineOf } from "../questions/questionOutline";
import "./explain.css";

type TabId = "context" | "questions" | "compaction" | "tools" | "outline" | "timeline" | "search" | "history";

const TABS: readonly { id: TabId; label: string }[] = [
  { id: "context", label: "Context" },
  { id: "questions", label: "Questions" },
  { id: "compaction", label: "Compaction" },
  { id: "tools", label: "Tool calls" },
  { id: "outline", label: "Outline" },
  { id: "timeline", label: "Timeline" },
  { id: "search", label: "Search" },
  { id: "history", label: "History" },
];

function QuestionsTab({ questions }: { questions: readonly SessionQuestion[] | null | undefined }) {
  const outline = useMemo(() => questionOutlineOf(questions), [questions]);
  return <QuestionList outline={outline} scope="worker" />;
}

function CompactionTab({ entries }: { entries: readonly CompactionEntry[] }) {
  if (entries.length === 0) {
    return <p className="crew-explain-note">No compaction checkpoint has been recorded on this worker yet. Only a committed checkpoint counts as an available summary.</p>;
  }
  return (
    <>
      {entries.map((entry) => {
        if (entry.status === "committed") {
          const tokens = entry.beforeTokens !== null && entry.afterTokens !== null
            ? entry.beforeTokens.toLocaleString("en-US") + " → " + entry.afterTokens.toLocaleString("en-US") + " tokens"
            : null;
          return (
            <div key={entry.key} className="crew-explain-card" data-status="committed">
              <b>Conversation compacted{tokens ? " · " + tokens : ""}</b>
              {entry.clock ? <small>Checkpoint {entry.clock}</small> : null}
              {entry.coveredItems === null ? (
                <small>Affected history items: Not reported by this provider.</small>
              ) : null}
              <div className="crew-explain-grid">
                {entry.coveredItems !== null ? (
                  <div><small>Affected history items</small><b>{entry.coveredItems + (entry.coveredItems === 1 ? " history item" : " history items")}</b></div>
                ) : null}
                <div><small>Before</small><b>{entry.beforeTokens !== null ? entry.beforeTokens.toLocaleString("en-US") + " tokens" : "Unavailable"}</b></div>
                <div><small>After</small><b>{entry.afterTokens !== null ? entry.afterTokens.toLocaleString("en-US") + " tokens" : "Unavailable"}</b></div>
                <div><small>Checkpoint summary</small><b>{entry.summaryText ? "Available" : "Unavailable · the event carries no safe preview"}</b></div>
              </div>
              {entry.summaryText ? <p className="crew-explain-preview">{entry.summaryText}</p> : null}
              <p className="crew-explain-note">
                What the summary replaced is not a savings claim: its token count is not a saving and none is derived from it. When no affected-history count is reported, the row says "Not reported by this provider" — providers do not supply it and replay fixture fields are not live telemetry.
              </p>
            </div>
          );
        }
        if (entry.status === "cancelled") {
          return (
            <div key={entry.key} className="crew-explain-card" data-status="cancelled">
              <b>Compaction cancelled</b>
              <small>Stopped before commit. No checkpoint was written; history remains available and readable. A cancelled compaction is never complete.</small>
            </div>
          );
        }
        if (entry.status === "failed") {
          return (
            <div key={entry.key} className="crew-explain-card" data-status="failed">
              <b>Compaction failed</b>
              <small>No committed checkpoint was written. History remains available and readable.</small>
            </div>
          );
        }
        return (
          <div key={entry.key} className="crew-explain-card" data-status="running">
            <b>Compacting context</b>
            <small>In progress; not a committed checkpoint yet.</small>
          </div>
        );
      })}
      <p className="crew-explain-note">A checkpoint is not a second board and does not change the Chief's plan or the worker's to-do list. Reopening the conversation reissues no tool calls.</p>
    </>
  );
}

function ToolsTab({ items, live, cancelled }: { items: readonly ThreadItem[]; live: boolean; cancelled: boolean }) {
  const groups = useMemo(() => groupedToolCalls(items, live, cancelled), [items, live, cancelled]);
  if (groups.length === 0) return <p className="crew-explain-note">No tool calls are recorded on this worker yet.</p>;
  return (
    <>
      {groups.map((group) => (
        <details key={group.key} className="crew-tool-group" open={groups[0]?.key === group.key}>
          <summary>
            <b>{group.heading}</b>
            <span className="crew-tool-pill">{group.count} {group.count === 1 ? "call" : "calls"} · {group.kindLabel}</span>
            {group.warning ? <span className="crew-tool-fail">{group.warning}</span> : null}
          </summary>
          <ul className="crew-tool-children">
            {group.children.map((child) => (
              <li key={child.key}>
                <span className="crew-tool-child-name">{child.label}</span>
                <span className={"crew-tool-state " + (child.state === "failed" || child.state === "denied" ? "bad" : child.state === "running" ? "info" : child.state === "stopped" ? "muted" : "good")}>{child.stateLabel}</span>
              </li>
            ))}
          </ul>
        </details>
      ))}
      <p className="crew-explain-note">
        Grouped by operation label: the transcript records no trusted provider parent call ID yet, so calls are never combined by proximity across workers, approvals, turns or retries. The program/source row is not counted as a call.
      </p>
    </>
  );
}

function OutlineTab({ items }: { items: readonly ThreadItem[] }) {
  const entries = useMemo(() => outlineOf(items), [items]);
  if (entries.length === 0) {
    return <p className="crew-explain-note">No human question appears in this worker's loaded transcript yet. Injected instructions, retries and tool output are never treated as questions.</p>;
  }
  return (
    <>
      <ul className="crew-outline-list">
        {entries.map((entry, index) => (
          <li key={entry.key} data-kind={entry.kind}>
            <span className={"crew-outline-marker " + (entry.marker === "Answered" ? "good" : entry.marker === "Failed" ? "bad" : "wait")}>{entry.marker}</span>
            <div className="crew-outline-body">
              <b>{index === 0 ? "First question · " : ""}{entry.title}</b>
              {entry.preview ? <small>{entry.preview}</small> : null}
            </div>
          </li>
        ))}
      </ul>
      <p className="crew-explain-note">Approvals and failures keep their own markers and are never user questions. Jumping to an older turn keeps drafts and never reissues tool calls.</p>
    </>
  );
}

function TimelineTab({
  report,
  evidenceEvents,
  items,
}: {
  report: ProgressReport;
  evidenceEvents: readonly WireThreadEvent[];
  items: readonly ThreadItem[];
}) {
  const rows = useMemo(() => timelineOf(evidenceEvents, items), [evidenceEvents, items]);
  return (
    <>
      {/* Progress report / checkpoint summary, derived only from the loaded records below. */}
      <ProgressReportCard report={report} />
      {rows.length === 0 ? (
        <p className="crew-explain-note">No checkpoints, context assembly or evidence events are recorded on this worker yet.</p>
      ) : (
        <ul className="crew-timeline">
          {rows.map((row) => (
            <li key={row.key} data-tone={row.tone}>
              <b>{row.clock ? row.clock + " · " : ""}{row.label}</b>
              <small>{row.detail}</small>
            </li>
          ))}
        </ul>
      )}
      <p className="crew-explain-note">
        This timeline lists recorded checkpoints, context assembly and evidence events in event order. The report above derives from the same loaded records only; it never interrupts the run and is not a second board.
      </p>
    </>
  );
}

function SearchTab({
  items,
  botName,
  entries,
}: {
  items: readonly ThreadItem[];
  botName: string;
  entries: readonly TimelineEntry[];
}) {
  const [query, setQuery] = useState("");
  const [searched, setSearched] = useState("");
  const results = useMemo(() => searchTranscript(items, searched, botName), [items, searched, botName]);
  const jumpTo = (messageId: string) => {
    const entryKey = entryForMessage(entries, messageId);
    if (!entryKey) return;
    const target = document.querySelector<HTMLElement>('[data-entry="' + CSS.escape(entryKey) + '"]');
    target?.scrollIntoView({ block: "center", behavior: "smooth" });
    target?.setAttribute("tabindex", "-1");
    target?.focus({ preventScroll: true });
  };
  return (
    <>
      <form className="crew-explain-search" role="search" onSubmit={(event) => { event.preventDefault(); setSearched(query.trim()); }}>
        <input
          className="crew-explain-input"
          type="search"
          aria-label={"Search " + botName + "'s loaded transcript"}
          placeholder="Search this worker's loaded transcript"
          value={query}
          onChange={(event) => setQuery(event.target.value)}
        />
        <button type="submit" className="btn btn-secondary btn-small">Search</button>
      </form>
      <p className="crew-explain-note" role="status" aria-live="polite">
        {searched ? (results.length === 0 ? "No matches in the loaded transcript." : results.length + (results.length === 1 ? " result" : " results") + " in the loaded transcript.") : "Scope: this worker. Searches the loaded transcript only."}
      </p>
      {searched ? (
        <ul className="crew-search-results">
          {results.map((result) => (
            <li key={result.key} className="crew-search-row">
              <div className="crew-search-body">
                <b>{result.where}</b>
                <small>{result.kind}</small>
                <small>{result.snippet}</small>
              </div>
              {result.messageId && entryForMessage(entries, result.messageId) ? (
                <button type="button" className="crew-explain-link" onClick={() => jumpTo(result.messageId ?? "")}>Jump</button>
              ) : null}
            </li>
          ))}
        </ul>
      ) : null}
      <p className="crew-explain-note">
        There is no service session-search endpoint yet, so older history and Activity records are not searched. Jumping never launches a run, keeps the draft and selection, and tool output, injected instructions and retries never become human questions.
      </p>
    </>
  );
}

function HistoryTab() {
  return (
    <>
      <div className="crew-explain-card" data-status="info">
        <b>Worker history boundary</b>
        <p className="crew-explain-note">
          The default is <b>brief only</b>: the brief, owned scope, acceptance checks, required skills and policy resolved fresh. When supported, selected finished turns are captured at dispatch and stay frozen for that attempt.
        </p>
        <ul className="crew-explain-list">
          <li><b>Never included</b>: unfinished turns, later messages, another workspace or inherited authority.</li>
          <li><b>Resolved fresh</b> at dispatch; a continuation never inherits the Chief's unfinished context or permissions.</li>
          <li><b>Not reported yet</b>: the session view does not carry the capture selection. This is informational until the service reports it.</li>
        </ul>
      </div>
    </>
  );
}

/**
 * Collapsible explanation of one worker's execution: context inclusion, compaction checkpoints,
 * grouped tool calls, question and answer outline, event timeline, loaded-record search and the
 * worker history boundary. Everything is read from loaded records; nothing starts a run.
 */
export function ExplainPanel({
  botName,
  items,
  evidenceEvents,
  entries,
  live,
  cancelled,
  trusted = true,
  workerThreadId,
  sessionContext = null,
  questions = null,
}: {
  botName: string;
  items: readonly ThreadItem[];
  evidenceEvents: readonly WireThreadEvent[];
  entries: readonly TimelineEntry[];
  live: boolean;
  cancelled: boolean;
  /** Context evidence is hidden for untrusted, imported or removed-project threads. */
  trusted?: boolean;
  /** The selected worker's thread id; a context record for another worker is ignored. */
  workerThreadId?: string | null;
  /** The session view's service-attested context record for this worker, when the service reports one. */
  sessionContext?: SessionContext | null;
  /** Recorded question rows attributed to this worker; null means the session view did not report any, [] means none. */
  questions?: readonly SessionQuestion[] | null;
}) {
  const [open, setOpen] = useState(false);
  const [tab, setTab] = useState<TabId>("context");
  const baseId = useId();
  const rawContext = useMemo(() => contextEvidenceOf(evidenceEvents, workerThreadId), [evidenceEvents, workerThreadId]);
  // The session view's record wins; raw events for the same attempt may enrich it. Never merged across attempts.
  const context = useMemo(
    () => (sessionContext ? contextEvidenceFromSession(sessionContext, rawContext) : rawContext),
    [sessionContext, rawContext],
  );
  const compactions = useMemo(() => compactionEntriesOf(evidenceEvents), [evidenceEvents]);
  const skills = useMemo(() => skillEvidenceOf(evidenceEvents, workerThreadId ?? ""), [evidenceEvents, workerThreadId]);
  const report = useMemo(
    () => progressReportOf({ items, evidenceEvents, questions, live, cancelled }),
    [items, evidenceEvents, questions, live, cancelled],
  );
  const summary = [
    trusted && context.hasInjection ? "Context · " + context.sourceCount + " source" + (context.sourceCount === 1 ? "" : "s") : "Context unavailable",
    questions && questions.length > 0 ? questions.length + " question" + (questions.length === 1 ? "" : "s") : null,
    compactions.length > 0 ? compactions.length + " checkpoint" + (compactions.length === 1 ? "" : "s") : null,
  ].filter(Boolean).join(" · ");
  return (
    <section className="crew-explain" aria-label="Explain execution">
      <button type="button" className="crew-explain-toggle" aria-expanded={open} onClick={() => setOpen((value) => !value)}>
        <b>Explain execution</b>
        <span className="crew-explain-summary">{summary}</span>
        <span className="chev" aria-hidden="true">{open ? "⌄" : "›"}</span>
      </button>
      {open ? (
        <div className="crew-explain-body">
          <div className="crew-explain-tabs" role="tablist" aria-label="Execution details">
            {TABS.map((entry) => (
              <button
                key={entry.id}
                type="button"
                role="tab"
                id={baseId + "-tab-" + entry.id}
                aria-selected={tab === entry.id}
                aria-controls={baseId + "-panel"}
                className={"crew-explain-tab" + (tab === entry.id ? " active" : "")}
                onClick={() => setTab(entry.id)}
              >
                {entry.label}
              </button>
            ))}
          </div>
          <div role="tabpanel" id={baseId + "-panel"} aria-label={TABS.find((entry) => entry.id === tab)?.label ?? "Execution details"} className="crew-explain-panel">
            {tab === "context" ? <ContextEvidenceView context={context} trusted={trusted} skills={skills} showSkills /> : null}
            {tab === "questions" ? <QuestionsTab questions={questions} /> : null}
            {tab === "compaction" ? <CompactionTab entries={compactions} /> : null}
            {tab === "tools" ? <ToolsTab items={items} live={live} cancelled={cancelled} /> : null}
            {tab === "outline" ? <OutlineTab items={items} /> : null}
            {tab === "timeline" ? <TimelineTab report={report} evidenceEvents={evidenceEvents} items={items} /> : null}
            {tab === "search" ? <SearchTab items={items} botName={botName} entries={entries} /> : null}
            {tab === "history" ? <HistoryTab /> : null}
          </div>
        </div>
      ) : null}
    </section>
  );
}
