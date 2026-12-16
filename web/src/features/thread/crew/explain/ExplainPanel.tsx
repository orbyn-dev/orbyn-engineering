import { useId, useMemo, useState } from "react";
import type { WireThreadEvent } from "../../../../api/types";
import type { SessionContext } from "../../../../generated/SessionContext";
import type { SessionQuestion } from "../../../../generated/SessionQuestion";
import type { ThreadItem } from "../../../../product/timeline/types";
import type { TimelineEntry } from "../../../../product/timeline/timeline";
import {
  compactionEntriesOf,
  contextEvidenceOf,
  groupedToolCalls,
  outlineOf,
  timelineOf,
  type CompactionEntry,
  type ToolChildRow,
} from "./evidenceModel";
import { ContextEvidenceView } from "./ContextEvidenceView";
import { ExplainSearch } from "./ExplainSearch";
import { contextEvidenceFromSession } from "./contextEvidence";
import { ProgressReportCard } from "./ProgressReportCard";
import { progressReportOf, type ProgressReport } from "./progressReport";
import { skillEvidenceOf } from "./skillEvidence";
import { skillInventoryOfEvents, type SkillInventoryChange } from "./planE/skillInventory";
import { ContextAttemptsCompare, contextAttemptsOf } from "./planE/contextAttempts";
import { fallbackSkillEvidence, receiptBasisOfEvents } from "./planE/selectionBasis";
import {
  trustedChildDuration,
  trustedChildState,
  trustedGroupWarning,
  useTrustedToolGroups,
  type ToolCallGroup,
  type TrustedToolGroupsState,
} from "./toolGroups";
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

function ToolChildren({ children }: { children: readonly ToolChildRow[] }) {
  return (
    <ul className="crew-tool-children">
      {children.map((child) => (
        <li key={child.key}>
          <span className="crew-tool-child-name">{child.label}</span>
          <span className="crew-tool-child-meta">
            {child.meta ? <small>{child.meta}</small> : null}
            <span className={"crew-tool-state " + (child.state === "failed" || child.state === "denied" ? "bad" : child.state === "running" ? "info" : child.state === "stopped" ? "muted" : "good")}>{child.stateLabel}</span>
          </span>
        </li>
      ))}
    </ul>
  );
}

function trustedChildrenOf(group: ToolCallGroup): ToolChildRow[] {
  return group.children.map((child) => {
    const state = trustedChildState(child.status);
    return {
      key: child.tool_call_id,
      label: child.tool,
      state: state.state,
      stateLabel: state.label,
      meta: trustedChildDuration(child.duration_ms),
    };
  });
}

function ToolsTab({
  items,
  live,
  cancelled,
  groups,
}: {
  items: readonly ThreadItem[];
  live: boolean;
  cancelled: boolean;
  groups: TrustedToolGroupsState;
}) {
  const trusted = groups.groups;
  const trustedIds = useMemo(() => new Set(trusted.map((group) => group.parent_tool_call_id)), [trusted]);
  // Trusted parents are never regrouped by the operation-label heuristic; only other calls use it.
  const heuristicItems = useMemo(
    () => (trusted.length === 0 ? items : items.filter((item) => item.kind !== "tool" || !trustedIds.has(item.callId))),
    [items, trusted.length, trustedIds],
  );
  const heuristic = useMemo(() => groupedToolCalls(heuristicItems, live, cancelled), [heuristicItems, live, cancelled]);
  if (trusted.length === 0 && heuristic.length === 0) return <p className="crew-explain-note">No tool calls are recorded on this worker yet.</p>;
  const fallbackNote = groups.status === "error"
    ? "Grouped by operation label: the trusted Code Mode grouping couldn't be read" + (groups.error ? " (" + groups.error + ")" : "") + ", so calls are never combined by proximity across workers, approvals, turns or retries. The program/source row is not counted as a call."
    : groups.status === "loading"
      ? "Grouped by operation label: reading trusted Code Mode grouping; calls are never combined by proximity across workers, approvals, turns or retries. The program/source row is not counted as a call."
      : "Grouped by operation label: no trusted Code Mode parent mapping is recorded for this worker, so calls are never combined by proximity across workers, approvals, turns or retries. The program/source row is not counted as a call.";
  return (
    <>
      {trusted.length > 0 ? (
        <>
          <p className="crew-explain-note"><b>Grouped by Code Mode run</b> · recorded parent mapping only; child rows are the run record&apos;s calls and are never matched by proximity.</p>
          {trusted.map((group, index) => {
            const children = trustedChildrenOf(group);
            const warning = trustedGroupWarning(group.children);
            const count = group.child_count;
            return (
              <details key={"trusted:" + group.parent_tool_call_id} className="crew-tool-group" data-trusted="true" open={index === 0}>
                <summary>
                  <b>{group.parent_description || "Code Mode run"}</b>
                  <span className="crew-tool-pill">{count} {count === 1 ? "call" : "calls"}</span>
                  {warning ? <span className="crew-tool-fail">{warning}</span> : null}
                  {group.parent_tool_name ? <small className="crew-tool-parent-name">{group.parent_tool_name}</small> : null}
                </summary>
                <ToolChildren children={children} />
              </details>
            );
          })}
        </>
      ) : null}
      {heuristic.length > 0 ? (
        <>
          {trusted.length > 0 ? (
            <p className="crew-explain-note"><b>Grouped by operation label</b> · other tool calls; no trusted Code Mode parent is recorded for them.</p>
          ) : null}
          {heuristic.map((group, index) => (
            <details key={group.key} className="crew-tool-group" open={trusted.length === 0 && index === 0}>
              <summary>
                <b>{group.heading}</b>
                <span className="crew-tool-pill">{group.count} {group.count === 1 ? "call" : "calls"} · {group.kindLabel}</span>
                {group.warning ? <span className="crew-tool-fail">{group.warning}</span> : null}
              </summary>
              <ToolChildren children={group.children} />
            </details>
          ))}
        </>
      ) : null}
      {trusted.length === 0 ? <p className="crew-explain-note">{fallbackNote}</p> : null}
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
  groups,
}: {
  report: ProgressReport;
  evidenceEvents: readonly WireThreadEvent[];
  items: readonly ThreadItem[];
  groups: TrustedToolGroupsState;
}) {
  const rows = useMemo(() => timelineOf(evidenceEvents, items, groups.groups), [evidenceEvents, items, groups.groups]);
  const firstTrusted = rows.find((row) => row.trusted)?.key;
  return (
    <>
      {/* Progress report / checkpoint summary, derived only from the loaded records below. */}
      <ProgressReportCard report={report} />
      {rows.length === 0 ? (
        <p className="crew-explain-note">No checkpoints, context assembly or evidence events are recorded on this worker yet.</p>
      ) : (
        <ul className="crew-timeline">
          {rows.map((row) => (
            row.children ? (
              <li key={row.key} data-tone={row.tone} data-trusted="true">
                <details className="crew-timeline-group" open={row.key === firstTrusted}>
                  <summary>
                    <b>{row.clock ? row.clock + " · " : ""}{row.label}</b>
                    <small>{row.detail}</small>
                  </summary>
                  <ToolChildren children={row.children} />
                </details>
              </li>
            ) : (
              <li key={row.key} data-tone={row.tone}>
                <b>{row.clock ? row.clock + " · " : ""}{row.label}</b>
                <small>{row.detail}</small>
              </li>
            )
          ))}
        </ul>
      )}
      <p className="crew-explain-note">
        This timeline lists recorded checkpoints, context assembly and evidence events in event order. The report above derives from the same loaded records only; it never interrupts the run and is not a second board.
        {groups.groups.length > 0 ? " Code Mode runs are grouped by their recorded parent mapping; child calls are nested under the parent." : ""}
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
  threadSkillInventory = null,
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
  /** K5-a: the selected thread's latest skill inventory change (never merged from a worker). */
  threadSkillInventory?: SkillInventoryChange | null;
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
  const skills = useMemo(() => {
    const parsed = skillEvidenceOf(evidenceEvents, workerThreadId ?? "");
    if (parsed.receipts.length > 0 || parsed.unavailable.length > 0) return parsed;
    // W4's shared parser may still reject selection_basis/purpose keys; the fallback keeps the
    // receipt rows (and their basis/purpose) visible until it lands. Parsed rows win once present.
    return (fallbackSkillEvidence(evidenceEvents, workerThreadId) ?? parsed) as typeof parsed;
  }, [evidenceEvents, workerThreadId]);
  const skillInventory = useMemo(
    () => threadSkillInventory ?? skillInventoryOfEvents(evidenceEvents, workerThreadId),
    [threadSkillInventory, evidenceEvents, workerThreadId],
  );
  const attemptsModel = useMemo(() => contextAttemptsOf(sessionContext), [sessionContext]);
  const receiptBasis = useMemo(() => receiptBasisOfEvents(evidenceEvents, workerThreadId), [evidenceEvents, workerThreadId]);
  const report = useMemo(
    () => progressReportOf({ items, evidenceEvents, questions, live, cancelled }),
    [items, evidenceEvents, questions, live, cancelled],
  );
  // W2's trusted Code Mode mapping is read only while Tools or Timeline is showing; no map means
  // today's operation-label grouping stays, and the copy says which grouping is in effect.
  const toolGroups = useTrustedToolGroups(workerThreadId, open && (tab === "tools" || tab === "timeline"), items.length);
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
            {tab === "context" ? (
              <>
                <ContextAttemptsCompare model={attemptsModel} />
                <ContextEvidenceView context={context} trusted={trusted} skills={skills} showSkills inventory={skillInventory} receiptBasis={receiptBasis} />
              </>
            ) : null}
            {tab === "questions" ? <QuestionsTab questions={questions} /> : null}
            {tab === "compaction" ? <CompactionTab entries={compactions} /> : null}
            {tab === "tools" ? <ToolsTab items={items} live={live} cancelled={cancelled} groups={toolGroups} /> : null}
            {tab === "outline" ? <OutlineTab items={items} /> : null}
            {tab === "timeline" ? <TimelineTab report={report} evidenceEvents={evidenceEvents} items={items} groups={toolGroups} /> : null}
            {tab === "search" ? <ExplainSearch items={items} botName={botName} entries={entries} /> : null}
            {tab === "history" ? <HistoryTab /> : null}
          </div>
        </div>
      ) : null}
    </section>
  );
}
