// K7-a: bounded cross-attempt context comparison for Explain. Mirrors W5's
// SessionContext.attempts / history_complete / attempts_omitted (and the new
// SessionContextAttempt fields) until the generated TS lands; metadata only, never bodies.
import { useState } from "react";
import { shortClock } from "../../session/sessionFormat";
import { asRecord, safeText } from "../evidenceFormat";

export interface ContextAttemptRow {
  key: string;
  attemptId: string | null;
  at: string;
  engine: string | null;
  contextSent: boolean;
  afterCompaction: boolean;
  instructionsState: string | null;
  instructionsComplete: boolean;
  omittedCount: number;
  requiredRestored: string[];
  sourceCount: number;
  briefDigest: string | null;
  inventoryDigest: string | null;
  addedCount: number;
  changedCount: number;
  removedCount: number;
}

export interface ContextAttemptsModel {
  applicable: boolean;
  attempts: ContextAttemptRow[];
  historyComplete: boolean;
  attemptsOmitted: number;
}

const MAX_ATTEMPTS = 5;
const MAX_LIST = 60;

function digestOf(value: unknown): string | null {
  const text = typeof value === "string" && value.trim() ? value.trim() : null;
  return text ? (text.length <= 14 ? "sha256:" + text : "sha256:" + text.slice(0, 8) + "…" + text.slice(-4)) : null;
}

function listOf(value: unknown): string[] {
  if (!Array.isArray(value)) return [];
  const out: string[] = [];
  for (const raw of value) {
    if (out.length >= MAX_LIST) break;
    const text = typeof raw === "string" ? safeText(raw, 120) : null;
    if (text) out.push(text);
  }
  return out;
}

function countOf(value: unknown): number {
  return typeof value === "number" && Number.isFinite(value) && value > 0 ? Math.floor(value) : 0;
}

function attemptOf(raw: unknown, index: number): ContextAttemptRow | null {
  const body = asRecord(raw as never);
  if (!body) return null;
  if (typeof body.at !== "string" || !body.at.trim()) return null;
  const state = typeof body.instructions_state === "string" && body.instructions_state.trim() ? body.instructions_state.trim() : null;
  return {
    key: "attempt:" + index + ":" + body.at,
    attemptId: typeof body.attempt_id === "string" && body.attempt_id.trim() ? body.attempt_id.trim() : null,
    at: body.at,
    engine: typeof body.engine === "string" && body.engine.trim() ? body.engine.trim() : null,
    contextSent: body.context_sent !== false,
    afterCompaction: body.after_compaction === true,
    instructionsState: state,
    instructionsComplete: body.instructions_complete === true,
    omittedCount: listOf(body.omitted).length,
    requiredRestored: listOf(body.required_restored),
    sourceCount: countOf(body.source_count),
    briefDigest: digestOf(body.brief_digest),
    inventoryDigest: digestOf(body.inventory_digest),
    addedCount: countOf(body.added_count),
    changedCount: countOf(body.changed_count),
    removedCount: countOf(body.removed_count),
  };
}

/**
 * Reads up to the 5 newest context attempts (oldest -> newest; newest last), W5's history flags and
 * the omitted count. Returns applicable=false when the record carries no attempts field at all, so
 * older payloads (and existing pre-route fixtures) do not grow an empty section.
 */
export function contextAttemptsOf(context: unknown): ContextAttemptsModel {
  const body = asRecord(context as never);
  const rawAttempts = body?.attempts;
  const applicable = Array.isArray(rawAttempts) || typeof body?.history_complete === "boolean" || typeof body?.attempts_omitted === "number";
  if (!Array.isArray(rawAttempts)) {
    return { applicable, attempts: [], historyComplete: body?.history_complete !== false, attemptsOmitted: countOf(body?.attempts_omitted) };
  }
  const parsed: ContextAttemptRow[] = [];
  rawAttempts.forEach((raw, index) => {
    const row = attemptOf(raw, index);
    if (row) parsed.push(row);
  });
  const extra = Math.max(0, parsed.length - MAX_ATTEMPTS);
  const attempts = parsed.slice(parsed.length - MAX_ATTEMPTS);
  return {
    applicable: true,
    attempts,
    historyComplete: body?.history_complete !== false,
    attemptsOmitted: countOf(body?.attempts_omitted) + extra,
  };
}

function attemptLabel(row: ContextAttemptRow, index: number, last: number): string {
  return "Attempt " + (index + 1) + " · " + (index === last ? "newest" : (shortClock(row.at) ?? "time unknown"));
}

function instructionsText(row: ContextAttemptRow): string {
  const state = row.instructionsState ?? (row.instructionsComplete ? "complete" : "partial");
  return state + (row.instructionsComplete ? "" : " · incomplete");
}

function metadataRows(left: ContextAttemptRow, right: ContextAttemptRow | null): Array<{ key: string; label: string; left: string; right: string }> {
  const side = (row: ContextAttemptRow) => ({
    attempt: row.attemptId ?? "Unrecorded",
    at: shortClock(row.at) ?? "Unknown",
    engine: row.engine ?? "Unknown",
    contextSent: row.contextSent ? "Sent" : "Not sent",
    afterCompaction: row.afterCompaction ? "Yes" : "No",
    instructions: instructionsText(row),
    sources: String(row.sourceCount),
    brief: row.briefDigest ?? "Not recorded",
    inventory: row.inventoryDigest ?? "Not recorded",
    added: "Added " + row.addedCount + " · Changed " + row.changedCount + " · Removed " + row.removedCount,
    restored: row.requiredRestored.length > 0 ? row.requiredRestored.join(", ") : "None",
    omitted: row.omittedCount > 0 ? row.omittedCount + " instruction path" + (row.omittedCount === 1 ? "" : "s") : "None",
  });
  const a = side(left);
  const b = right ? side(right) : null;
  return [
    { key: "attempt", label: "Attempt", left: a.attempt, right: b?.attempt ?? "—" },
    { key: "at", label: "At", left: a.at, right: b?.at ?? "—" },
    { key: "engine", label: "Engine", left: a.engine, right: b?.engine ?? "—" },
    { key: "context-sent", label: "Context sent", left: a.contextSent, right: b?.contextSent ?? "—" },
    { key: "after-compaction", label: "After compaction", left: a.afterCompaction, right: b?.afterCompaction ?? "—" },
    { key: "instructions", label: "Instructions", left: a.instructions, right: b?.instructions ?? "—" },
    { key: "sources", label: "Sources", left: a.sources, right: b?.sources ?? "—" },
    { key: "brief", label: "Brief digest", left: a.brief, right: b?.brief ?? "—" },
    { key: "inventory", label: "Inventory digest", left: a.inventory, right: b?.inventory ?? "—" },
    { key: "added", label: "Added/Changed", left: a.added, right: b?.added ?? "—" },
    { key: "restored", label: "Restored", left: a.restored, right: b?.restored ?? "—" },
    { key: "omitted", label: "Omitted", left: a.omitted, right: b?.omitted ?? "—" },
  ];
}

/**
 * K7-a comparison: attempt selector (<=5, oldest -> newest, newest default) and a metadata-only
 * comparison table. No diffs, no bodies, no prompt text.
 */
export function ContextAttemptsCompare({ model }: { model: ContextAttemptsModel }) {
  const last = model.attempts.length - 1;
  const [leftIndex, setLeftIndex] = useState(last);
  const [rightIndex, setRightIndex] = useState(last >= 1 ? last - 1 : -1);
  if (!model.applicable) return null;
  if (model.attempts.length === 0) {
    return (
      <div className="crew-explain-attempts" data-context-attempts="empty" aria-label="Context attempts">
        <b>Attempts</b>
        <p className="crew-explain-note">No recorded context injection for this thread.</p>
      </div>
    );
  }
  const safeLeft = leftIndex < 0 ? last : Math.min(leftIndex, last);
  const safeRight = last < 1 ? -1 : rightIndex >= 0 ? Math.min(rightIndex, last) : Math.max(0, last - 1);
  const left = model.attempts[safeLeft]!;
  const right = safeRight >= 0 ? model.attempts[safeRight]! : null;
  const rows = metadataRows(left, right);
  const noteLines: string[] = [];
  if (!model.historyComplete) {
    noteLines.push("Showing the 5 newest recorded contexts.", "Older events are outside the 5,000-event history window.");
  } else if (model.attemptsOmitted > 0) {
    noteLines.push("Showing the 5 newest recorded contexts; " + model.attemptsOmitted + " older recorded context" + (model.attemptsOmitted === 1 ? " is" : "s are") + " not listed.");
  }
  return (
    <div className="crew-explain-attempts" data-context-attempts="true" aria-label="Context attempts">
      <div className="crew-explain-attempts-head">
        <b>Attempts</b>
        <small>Metadata only · no brief, skill or prompt text is shown.</small>
      </div>
      <div className="crew-explain-attempts-pickers">
        <label>
          <span>Attempt</span>
          <select
            aria-label="Attempt"
            data-attempt-select="left"
            value={String(safeLeft)}
            onChange={(event) => setLeftIndex(Number(event.target.value))}
          >
            {model.attempts.map((row, index) => (
              <option key={row.key} value={String(index)}>{attemptLabel(row, index, last)}</option>
            ))}
          </select>
        </label>
        <label>
          <span>Compare with</span>
          <select
            aria-label="Compare with"
            data-attempt-select="right"
            value={safeRight >= 0 ? String(safeRight) : ""}
            disabled={last < 1}
            onChange={(event) => setRightIndex(event.target.value === "" ? -1 : Number(event.target.value))}
          >
            {last < 1 ? <option value="">No earlier attempt</option> : null}
            {model.attempts.map((row, index) => (
              <option key={row.key} value={String(index)}>{attemptLabel(row, index, last)}</option>
            ))}
          </select>
        </label>
      </div>
      <table className="crew-explain-attempt-table" data-attempt-compare="true" aria-label="Attempt comparison">
        <thead>
          <tr>
            <th scope="col">Metadata</th>
            <th scope="col">{attemptLabel(left, safeLeft, last)}</th>
            <th scope="col">{right ? attemptLabel(right, safeRight, last) : "No earlier attempt"}</th>
          </tr>
        </thead>
        <tbody>
          {rows.map((row) => (
            <tr key={row.key} data-attempt-meta={row.key}>
              <th scope="row">{row.label}</th>
              <td>{row.left}</td>
              <td>{row.right}</td>
            </tr>
          ))}
        </tbody>
      </table>
      {noteLines.map((line) => <small key={line} className="crew-explain-attempts-note" data-attempt-history-note="true">{line}</small>)}
      <small className="crew-explain-attempts-note">Counts and digests are recorded metadata. The comparison never shows briefs, skill bodies or prompt text.</small>
    </div>
  );
}
