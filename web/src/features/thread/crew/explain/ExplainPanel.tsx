import { useId, useMemo, useState } from "react";
import type { WireThreadEvent } from "../../../../api/types";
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
  type ContextEvidence,
} from "./evidenceModel";
import { skillEvidenceOf, type SkillEvidenceModel } from "./skillEvidence";
import "./explain.css";

type TabId = "context" | "compaction" | "tools" | "outline" | "timeline" | "search" | "history";

const TABS: readonly { id: TabId; label: string }[] = [
  { id: "context", label: "Context" },
  { id: "compaction", label: "Compaction" },
  { id: "tools", label: "Tool calls" },
  { id: "outline", label: "Outline" },
  { id: "timeline", label: "Timeline" },
  { id: "search", label: "Search" },
  { id: "history", label: "History" },
];

const TONE_CLASS: Record<string, string> = { good: "good", info: "info", wait: "wait", bad: "bad", error: "bad", attention: "wait", neutral: "muted", muted: "muted" };

function EvidencePill({ label, tone }: { label: string; tone: string }) {
  return <span className={"crew-explain-pill " + (TONE_CLASS[tone] ?? "muted")}>{label}</span>;
}

function ContextTab({ context, trusted, skills }: { context: ContextEvidence; trusted: boolean; skills: SkillEvidenceModel }) {
  const [showUnchanged, setShowUnchanged] = useState(false);
  if (!trusted) {
    return (
      <p className="crew-explain-note">
        <b>Context unavailable.</b> Context evidence is hidden for an untrusted, imported or removed-project thread. Orbyn does not claim what was included.
      </p>
    );
  }
  if (!context.hasInjection) {
    return (
      <>
        <p className="crew-explain-note">
          <b>Context unavailable.</b> This worker's loaded transcript has no valid context-injection record yet. Orbyn does not claim what was included, and a missing skill read stays unconfirmed.
        </p>
        <p className="crew-explain-note">A file read alone proves reading; as a provider-owned prompt may report nothing, no claim is made about the instruction budget.</p>
      </>
    );
  }
  const currentRows = context.rows.filter((row) => !row.unchanged);
  const unchangedRows = context.rows.filter((row) => row.unchanged);
  const rows = showUnchanged ? [...currentRows, ...unchangedRows] : currentRows;
  const changes = context.instructionChanges;
  const changedParts: string[] = [];
  if (changes.added.length > 0) changedParts.push(changes.added.length + " added");
  if (changes.changed.length > 0) changedParts.push(changes.changed.length + " changed");
  if (changes.removed.length > 0) changedParts.push(changes.removed.length + " removed");
  if (changes.omitted.length > 0) changedParts.push(changes.omitted.length + " omitted");
  return (
    <>
      <div className="crew-explain-strip">
        {context.attempt ? <span>Attempt <b>{context.attempt}</b></span> : null}
        {context.task ? <span>Task <b>{context.task}</b></span> : null}
        <span>Sources <b>{context.sourceCount}</b></span>
        <span>Provider confirmation <b>{context.providerConfirmed === "unknown" ? "Unknown" : "Confirmed"}</b></span>
        {context.afterCompaction ? <span>Restored after compaction</span> : null}
      </div>
      {!context.contextSent ? (
        <p className="crew-explain-note" role="note"><b>Run context not sent (bare run kind).</b> The context was assembled but not sent with this run; it is not shown as included.</p>
      ) : null}
      {context.afterCompaction ? (
        <div className="crew-explain-card" data-status="info">
          <b>Restored after compaction</b>
          <small>
            {context.restoreRequired.length > 0 ? "Required restored: " + context.restoreRequired.join(", ") + ". " : ""}
            {context.toolCallsReplayed !== null ? context.toolCallsReplayed + " tool calls replayed" : "Replayed tool calls Unknown"}
            {" · "}
            {context.skillBodiesRedelivered !== null ? context.skillBodiesRedelivered + " skill bodies redelivered" : "Redelivered skill bodies Unknown"}
            {context.restoredInstructionPaths.length > 0 ? " · instruction paths: " + context.restoredInstructionPaths.join(", ") : ""}
          </small>
          {context.restoreNote ? <small>{context.restoreNote}</small> : null}
          <small>Provider-held history is unknown after compaction; unchanged material still present is skipped, and no tool call is replayed.</small>
        </div>
      ) : null}
      {changedParts.length > 0 ? (
        <p className="crew-explain-note" role="note">Since the previous checkpoint: {changedParts.join(", ")}.</p>
      ) : null}
      {!context.instructionsComplete ? (
        <p className="crew-explain-note" role="note">Instruction discovery was incomplete. A prior known inventory is kept for comparison only; omitted is never treated as deleted.</p>
      ) : null}
      {unchangedRows.length > 0 ? (
        <button type="button" className="crew-explain-link" aria-expanded={showUnchanged} onClick={() => setShowUnchanged((value) => !value)}>
          {showUnchanged ? "Hide unchanged sources" : "Show " + unchangedRows.length + " unchanged source" + (unchangedRows.length === 1 ? "" : "s")}
        </button>
      ) : null}
      <ul className="crew-explain-rows">
        {rows.map((row) => (
          <li key={row.key} className="crew-explain-row">
            <div className="crew-explain-row-main">
              <div className="crew-explain-row-head">
                <b>{row.name}</b>
                {row.digest ? <code className="crew-explain-digest">{row.digest}</code> : null}
                {row.unchanged ? <span className="crew-explain-unchanged">unchanged</span> : null}
              </div>
              <small>{row.origin}</small>
              <small>{row.detail}</small>
            </div>
            <EvidencePill label={row.evidenceLabel} tone={row.tone} />
          </li>
        ))}
      </ul>
      <div className="crew-explain-skills" aria-label="Skill receipts">
        <b>Skills</b>
        {skills.receipts.length === 0 && skills.unavailable.length === 0 ? (
          <p className="crew-explain-note">No skill load receipts or unavailable-skill events are recorded on this worker yet. A missing read stays unconfirmed.</p>
        ) : null}
        {skills.receipts.length > 0 ? (
          <ul className="crew-explain-rows">
            {skills.receipts.map((receipt) => (
              <li key={receipt.key} className="crew-explain-row" data-skill="loaded">
                <div className="crew-explain-row-main">
                  <div className="crew-explain-row-head">
                    <b>{receipt.skillId}</b>
                    {receipt.file ? <span className="crew-explain-unchanged">{receipt.file}</span> : null}
                    {receipt.count > 1 ? <span className="crew-explain-unchanged">×{receipt.count}</span> : null}
                    {receipt.digest ? <code className="crew-explain-digest">{receipt.digest}</code> : null}
                  </div>
                  <small>
                    {receipt.source}
                    {receipt.revision ? " · revision " + receipt.revision.slice(0, 7) : ""}
                    {receipt.deliveredBytes !== null && receipt.originalBytes !== null && receipt.partial
                      ? " · delivered " + receipt.deliveredBytes + " of " + receipt.originalBytes + " bytes"
                      : receipt.deliveredBytes !== null
                        ? " · " + receipt.deliveredBytes + " bytes"
                        : ""}
                    {receipt.at ? " · " + receipt.at : ""}
                  </small>
                  <small>
                    {receipt.partial
                      ? "Partial read · the delivered body was capped, never a full delivery. The original stays at its source when accessible; open it there."
                      : "Load receipt recorded. Delivery proves the skill body was served, not that the model used or followed it."}
                  </small>
                </div>
                <span className={"crew-explain-pill " + (receipt.partial ? "wait" : "info")}>
                  {receipt.partial ? "Partial read" : "Delivered"}
                </span>
              </li>
            ))}
          </ul>
        ) : null}
        {skills.unavailable.length > 0 ? (
          <ul className="crew-explain-rows">
            {skills.unavailable.map((row) => (
              <li key={row.key} className="crew-explain-row" data-skill="unavailable">
                <div className="crew-explain-row-main">
                  <div className="crew-explain-row-head">
                    <b>{row.skillId}</b>
                    {row.file ? <span className="crew-explain-unchanged">{row.file}</span> : null}
                  </div>
                  <small>
                    {row.source ? row.source + " · " : ""}{row.reasonLabel}{row.at ? " · " + row.at : ""}
                  </small>
                  <small>Not loaded. It is never replaced by a same-named skill; ask the Chief to replan or start a new attempt.</small>
                </div>
                <span className="crew-explain-pill bad">Unavailable</span>
              </li>
            ))}
          </ul>
        ) : null}
        <p className="crew-explain-note">
          Skill receipts are delivery evidence only. A partial read is never shown as a full delivery, and an unavailable pinned skill is never silently swapped.
        </p>
      </div>
      <div className="crew-explain-legend">
        <b>Evidence levels</b>
        <ul>
          <li><b>Available</b>: present in the worker's environment or catalog; not observed as loaded.</li>
          <li><b>Selected</b>: chosen for this attempt; not proof of delivery.</li>
          <li><b>Included by Orbyn</b>: assembled into the request by Orbyn; no provider receipt.</li>
          <li><b>Confirmed by provider</b>: the provider reported delivery; still does not prove the model followed it.</li>
          <li><b>Unknown</b>: the provider reports nothing; shown as Context unavailable, never as a missing skill.</li>
        </ul>
      </div>
    </>
  );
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
              <div className="crew-explain-grid">
                <div><small>Covered items</small><b>{entry.coveredItems !== null ? entry.coveredItems + (entry.coveredItems === 1 ? " history item" : " history items") : "Unavailable"}</b></div>
                <div><small>Before</small><b>{entry.beforeTokens !== null ? entry.beforeTokens.toLocaleString("en-US") + " tokens" : "Unavailable"}</b></div>
                <div><small>After</small><b>{entry.afterTokens !== null ? entry.afterTokens.toLocaleString("en-US") + " tokens" : "Unavailable"}</b></div>
                <div><small>Checkpoint summary</small><b>{entry.summaryText ? "Available" : "Unavailable · the event carries no safe preview"}</b></div>
              </div>
              {entry.summaryText ? <p className="crew-explain-preview">{entry.summaryText}</p> : null}
              <p className="crew-explain-note">
                Covered history describes what the summary replaced. Its token count is not a savings claim; never derive a saving from it.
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

function TimelineTab({ evidenceEvents, items }: { evidenceEvents: readonly WireThreadEvent[]; items: readonly ThreadItem[] }) {
  const rows = useMemo(() => timelineOf(evidenceEvents, items), [evidenceEvents, items]);
  if (rows.length === 0) return <p className="crew-explain-note">No checkpoints, context assembly or evidence events are recorded on this worker yet.</p>;
  return (
    <>
      <ul className="crew-timeline">
        {rows.map((row) => (
          <li key={row.key} data-tone={row.tone}>
            <b>{row.clock ? row.clock + " · " : ""}{row.label}</b>
            <small>{row.detail}</small>
          </li>
        ))}
      </ul>
      <p className="crew-explain-note">
        Progress reports are not reported by the session view yet; this timeline lists recorded checkpoints, context assembly and evidence events in event order. It is not a second board.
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
}) {
  const [open, setOpen] = useState(false);
  const [tab, setTab] = useState<TabId>("context");
  const baseId = useId();
  const context = useMemo(() => contextEvidenceOf(evidenceEvents, workerThreadId), [evidenceEvents, workerThreadId]);
  const compactions = useMemo(() => compactionEntriesOf(evidenceEvents), [evidenceEvents]);
  const skills = useMemo(() => skillEvidenceOf(evidenceEvents, workerThreadId ?? ""), [evidenceEvents, workerThreadId]);
  const summary = [
    trusted && context.hasInjection ? "Context · " + context.sourceCount + " source" + (context.sourceCount === 1 ? "" : "s") : "Context unavailable",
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
            {tab === "context" ? <ContextTab context={context} trusted={trusted} skills={skills} /> : null}
            {tab === "compaction" ? <CompactionTab entries={compactions} /> : null}
            {tab === "tools" ? <ToolsTab items={items} live={live} cancelled={cancelled} /> : null}
            {tab === "outline" ? <OutlineTab items={items} /> : null}
            {tab === "timeline" ? <TimelineTab evidenceEvents={evidenceEvents} items={items} /> : null}
            {tab === "search" ? <SearchTab items={items} botName={botName} entries={entries} /> : null}
            {tab === "history" ? <HistoryTab /> : null}
          </div>
        </div>
      ) : null}
    </section>
  );
}
