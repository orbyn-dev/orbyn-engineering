import type { JsonValue, WireThreadEvent } from "../../../../api/types";
import { callLabel, callRuns, callState, runLabel, runOutcomes, type CallKind } from "../../tools/toolCalls";
import type { ThreadItem, ToolItem } from "../../../../product/timeline/types";
import { callOutcome, toolFailed } from "../../../../product/timeline/toolTrace";
import { shortClock } from "../session/sessionFormat";
import { stripDelegationPreamble } from "../useBotSessionTranscript";
import { asNumber, asRecord, asText } from "./evidenceFormat";
import { trustedChildDuration, trustedChildState, trustedGroupWarning, type ToolCallGroup } from "./toolGroups";

export { contextEvidenceFromSession, contextEvidenceOf, type ContextEvidence, type ContextSourceRow } from "./contextEvidence";
export { EVIDENCE_LEVEL_LABEL, type EvidenceLevel, type EvidenceTone } from "./evidenceFormat";

// ---------------------------------------------------------------- compaction checkpoints

export type CompactionStatus = "running" | "committed" | "cancelled" | "failed";

export interface CompactionEntry {
  key: string;
  status: CompactionStatus;
  beforeTokens: number | null;
  afterTokens: number | null;
  /** Affected history item count, when the event reports one. */
  coveredItems: number | null;
  summaryText: string | null;
  at: string;
  clock: string | null;
}

function tokenCount(body: Record<string, JsonValue | undefined>, keys: readonly string[]): number | null {
  for (const key of keys) {
    const value = body[key];
    if (value !== undefined) {
      const count = asNumber(value);
      if (count !== null) return count;
    }
  }
  return null;
}

/**
 * Compaction checkpoints from the loaded events. Only a committed checkpoint counts as an
 * available summary; covered history is never net savings and a cancelled compaction never
 * appears complete. Unsupported counts stay null rather than being derived.
 */
export function compactionEntriesOf(events: readonly WireThreadEvent[]): CompactionEntry[] {
  const sorted = [...events].sort((a, b) => a.seq - b.seq);
  const entries: CompactionEntry[] = [];
  let open: CompactionEntry | null = null;
  for (const wire of sorted) {
    if (wire.event.type !== "CUSTOM") continue;
    const name = wire.event.name;
    const body = asRecord(wire.event.value) ?? {};
    if (name === "context.compacting") {
      open = { key: "compact:" + wire.seq, status: "running", beforeTokens: null, afterTokens: null, coveredItems: null, summaryText: null, at: wire.ts, clock: shortClock(wire.ts) };
      entries.push(open);
      continue;
    }
    if (name !== "context.compacted" && name !== "context.compaction_failed" && name !== "context.compaction_stopped") continue;
    const cancelled = name === "context.compaction_stopped" || body.cancelled === true;
    const status: CompactionStatus = name === "context.compacted" ? "committed" : cancelled ? "cancelled" : "failed";
    const beforeTokens = tokenCount(body, ["beforeTokens", "before_tokens", "beforeTokenCount"]);
    const afterTokens = tokenCount(body, ["afterTokens", "after_tokens", "afterTokenCount"]);
    const covered = tokenCount(body, ["coveredItems", "covered_items", "coveredItemCount", "covered_count", "itemsCovered"]);
    let summaryText: string | null = null;
    for (const key of ["safeSummary", "checkpointSummary", "summary", "preview"]) {
      const value = asText(body[key]);
      if (value) { summaryText = value; break; }
    }
    if (open && open.status === "running" && name === "context.compacted") {
      open.status = status;
      open.beforeTokens = beforeTokens;
      open.afterTokens = afterTokens;
      open.coveredItems = covered;
      open.summaryText = summaryText;
      open.at = wire.ts;
      open.clock = shortClock(wire.ts);
      open = null;
      continue;
    }
    if (open && open.status === "running") {
      open.status = status;
      open.at = wire.ts;
      open.clock = shortClock(wire.ts);
      open = null;
      continue;
    }
    entries.push({ key: "compact:" + wire.seq, status, beforeTokens, afterTokens, coveredItems: covered, summaryText, at: wire.ts, clock: shortClock(wire.ts) });
  }
  return entries;
}

// ---------------------------------------------------------------- grouped tool calls

export interface ToolChildRow {
  key: string;
  label: string;
  state: "done" | "failed" | "running" | "stopped" | "denied";
  stateLabel: string;
  /** A recorded duration for a trusted Code Mode child call; absent for engine tool rows. */
  meta?: string | null;
}

export interface ToolGroupRow {
  key: string;
  heading: string;
  count: number;
  kindLabel: string;
  /** Failures, stopped calls and denied approvals stay visible while the group is collapsed. */
  warning: string | null;
  children: ToolChildRow[];
}

const KIND_NOUN: Record<CallKind, [string, string]> = {
  command: ["command", "commands"],
  read: ["read", "reads"],
  edit: ["edit", "edits"],
  create: ["create", "creates"],
  search: ["search", "searches"],
  list: ["listing", "listings"],
  fetch: ["fetch", "fetches"],
  mcp: ["MCP call", "MCP calls"],
  subagent: ["subagent call", "subagent calls"],
  image: ["image view", "image views"],
  web: ["web search", "web searches"],
  browser: ["browser action", "browser actions"],
  other: ["other call", "other calls"],
};

function toolName(item: ToolItem): string {
  const label = callLabel(item, null);
  const parts = [label.verb, label.object, label.note].filter((part): part is string => Boolean(part && part.trim()));
  return parts.length > 0 ? parts.join(" ") : item.name;
}

function deniedByText(item: ToolItem): boolean {
  const result = (item.result ?? "").trim().toLowerCase();
  return result.startsWith("denied") || result.startsWith("permission denied") || result.startsWith("approval required");
}

function childRowOf(item: ToolItem, live: boolean, cancelled: boolean): ToolChildRow {
  const state = callState(item, live, cancelled);
  // A denied approval is a finished call with a denial result, whether or not the engine marked it failed.
  if (state !== "running" && deniedByText(item)) return { key: item.key, label: toolName(item), state: "denied", stateLabel: "Denied" };
  if (state === "failed") {
    return { key: item.key, label: toolName(item), state: "failed", stateLabel: "Failed" };
  }
  if (state === "running") return { key: item.key, label: toolName(item), state: "running", stateLabel: "Running" };
  if (state === "stopped") return { key: item.key, label: toolName(item), state: "stopped", stateLabel: "Stopped" };
  const outcome = callOutcome(item, cancelled);
  const stateLabel = outcome === "success" ? "Succeeded" : outcome === "no-result" ? "No result reported" : outcome === "unknown" ? "Outcome unknown" : "Succeeded";
  return { key: item.key, label: toolName(item), state: "done", stateLabel };
}

/**
 * Groups tool calls with the current operation-label grouping: no provider parent call ID is
 * recorded in the transcript yet, so calls are never combined by proximity across workers,
 * approvals, turns or retries. The program/source row is not counted as a call.
 */
export function groupedToolCalls(items: readonly ThreadItem[], live: boolean, cancelled: boolean): ToolGroupRow[] {
  const tools = items.filter((item): item is ToolItem => item.kind === "tool");
  const runs = callRuns(tools);
  const rows: ToolGroupRow[] = [];
  for (const run of runs) {
    const running = run.items.some((item) => callState(item, live, cancelled) === "running");
    const label = runLabel(run, running);
    const heading = [label.verb, label.note].filter((part): part is string => Boolean(part && part.trim())).join(" ");
    const [one, many] = KIND_NOUN[run.kind];
    const outcomes = runOutcomes(run, live, cancelled);
    const children = run.items.map((item) => childRowOf(item, live, cancelled));
    const denied = children.filter((child) => child.state === "denied").length;
    const stopped = children.filter((child) => child.state === "stopped").length;
    const warnings: string[] = [];
    if (outcomes) warnings.push(outcomes.text);
    if (denied > 0) warnings.push(denied + " denied");
    if (stopped > 0) warnings.push(stopped + " stopped");
    rows.push({
      key: run.key,
      heading: heading || (run.items.length === 1 ? toolName(run.items[0]!) : run.items.length + " " + many),
      count: run.items.length,
      kindLabel: run.items.length === 1 ? one : many,
      warning: warnings.length > 0 ? warnings.join(" · ") : null,
      children,
    });
  }
  return rows;
}

// ---------------------------------------------------------------- question and answer outline

export interface OutlineEntry {
  key: string;
  kind: "question" | "approval" | "failure";
  marker: "Answered" | "Open" | "Approval" | "Failed";
  title: string;
  preview: string | null;
  at: string;
}

const MAX_OUTLINE_PREVIEW = 160;

function clip(text: string, max: number): string {
  const clean = text.replace(/\s+/g, " ").trim();
  return clean.length > max ? clean.slice(0, max - 1) + "…" : clean;
}

/**
 * The question and answer outline of a worker transcript. Only human messages count as
 * questions: injected instructions, retries and tool output never become user questions.
 * Approvals and failed calls/errors keep their own markers.
 */
export function outlineOf(items: readonly ThreadItem[]): OutlineEntry[] {
  const entries: OutlineEntry[] = [];
  let current: OutlineEntry | null = null;
  for (const item of items) {
    if (item.kind === "message" && item.role === "user") {
      const text = clip(stripDelegationPreamble(item.text), 220);
      if (!text) continue;
      current = { key: item.key, kind: "question", marker: "Open", title: text, preview: null, at: item.ts };
      entries.push(current);
      continue;
    }
    if (item.kind === "message" && item.role !== "user") {
      const answer = clip(item.text, MAX_OUTLINE_PREVIEW);
      if (current && current.preview === null && item.done && answer) {
        current.preview = "A: " + answer;
        current.marker = "Answered";
      }
      continue;
    }
    if (item.kind === "approval") {
      const summary = item.approval.summary?.trim() || item.approval.kind || "request";
      entries.push({ key: item.key, kind: "approval", marker: "Approval", title: "Approval · " + clip(summary, 180), preview: null, at: item.ts });
      continue;
    }
    if (item.kind === "tool" && toolFailed(item)) {
      entries.push({ key: item.key, kind: "failure", marker: "Failed", title: "Failed call · " + clip(toolName(item), 160), preview: null, at: item.ts });
      continue;
    }
    if (item.kind === "notice" && item.tone === "error") {
      entries.push({ key: item.key, kind: "failure", marker: "Failed", title: clip(item.text, 180) || "Run failed", preview: null, at: item.ts });
    }
  }
  return entries;
}

// ---------------------------------------------------------------- session search (loaded records only)

export interface SearchResultRow {
  key: string;
  kind: "Message" | "Reasoning" | "Tool" | "Plan" | "Notice";
  where: string;
  snippet: string;
  /** Set for message rows so the pane can jump to the loaded entry. */
  messageId: string | null;
}

const SEARCH_LIMIT = 20;

function snippetAround(text: string, needle: string, radius = 60): string {
  const clean = text.replace(/\s+/g, " ").trim();
  const at = clean.toLowerCase().indexOf(needle);
  if (at < 0) return clip(clean, radius * 2);
  const start = Math.max(0, at - radius);
  const end = Math.min(clean.length, at + needle.length + radius);
  return (start > 0 ? "…" : "") + clean.slice(start, end) + (end < clean.length ? "…" : "");
}

/**
 * Searches the loaded worker transcript only. There is no session search endpoint yet, so
 * unloaded history and Activity records are not searched and the UI says so.
 */
export function searchTranscript(items: readonly ThreadItem[], query: string, where: string): SearchResultRow[] {
  const needle = query.trim().toLowerCase();
  if (!needle) return [];
  const results: SearchResultRow[] = [];
  for (let index = items.length - 1; index >= 0 && results.length < SEARCH_LIMIT; index -= 1) {
    const item = items[index]!;
    if (item.kind === "message") {
      if (!item.text.toLowerCase().includes(needle)) continue;
      const messageId = item.key.split(":").slice(2).join(":") || null;
      results.push({ key: item.key, kind: "Message", where, snippet: snippetAround(item.text, needle), messageId });
      continue;
    }
    if (item.kind === "reasoning") {
      if (!item.text.toLowerCase().includes(needle)) continue;
      results.push({ key: item.key, kind: "Reasoning", where, snippet: snippetAround(item.text, needle), messageId: null });
      continue;
    }
    if (item.kind === "tool") {
      const haystack = item.name + " " + item.args + " " + (item.result ?? "");
      if (!haystack.toLowerCase().includes(needle)) continue;
      results.push({ key: item.key, kind: "Tool", where, snippet: snippetAround(haystack, needle), messageId: null });
      continue;
    }
    if (item.kind === "plan") {
      const haystack = item.steps.map((step) => step.text).join(" · ");
      if (!haystack.toLowerCase().includes(needle)) continue;
      results.push({ key: item.key, kind: "Plan", where, snippet: snippetAround(haystack, needle), messageId: null });
      continue;
    }
    if (item.kind === "notice") {
      if (!item.text.toLowerCase().includes(needle)) continue;
      results.push({ key: item.key, kind: "Notice", where, snippet: snippetAround(item.text, needle), messageId: null });
    }
  }
  return results;
}

// ---------------------------------------------------------------- timeline of checkpoints, context and evidence

export interface TimelineRow {
  key: string;
  seq: number;
  clock: string | null;
  label: string;
  detail: string;
  tone: "neutral" | "attention" | "error";
  /** Trusted Code Mode child calls nested under this run row; absent for ordinary timeline rows. */
  children?: ToolChildRow[];
  trusted?: boolean;
}

const TIMELINE_LIMIT = 40;

/**
 * Recorded checkpoints, context assembly and evidence events, in event order. When W2's trusted
 * Code Mode groups are loaded, each matched run is added as one expandable row at its recorded
 * parent call's position with its child calls nested; no proximity grouping is ever invented.
 */
export function timelineOf(
  evidenceEvents: readonly WireThreadEvent[],
  items: readonly ThreadItem[],
  toolGroups: readonly ToolCallGroup[] = [],
): TimelineRow[] {
  const rows: TimelineRow[] = [];
  for (const wire of evidenceEvents) {
    if (wire.event.type !== "CUSTOM") continue;
    const name = wire.event.name;
    const body = asRecord(wire.event.value) ?? {};
    if (name === "context.injection") {
      const sources = Array.isArray(body.sources) ? body.sources.length : 0;
      const extras: string[] = [];
      if (body.after_compaction === true) extras.push("restored after compaction");
      if (asRecord(body.instructions)?.complete === false) extras.push("instruction discovery incomplete");
      rows.push({ key: "ev:" + wire.seq, seq: wire.seq, clock: shortClock(wire.ts), label: "Context assembled", detail: sources + " source" + (sources === 1 ? "" : "s") + (extras.length > 0 ? " · " + extras.join(" · ") : ""), tone: "neutral" });
    } else if (name === "context.compacting") {
      rows.push({ key: "ev:" + wire.seq, seq: wire.seq, clock: shortClock(wire.ts), label: "Compacting context", detail: "In progress; not a committed checkpoint yet.", tone: "attention" });
    } else if (name === "context.compacted") {
      const before = tokenCount(body, ["beforeTokens", "before_tokens", "beforeTokenCount"]);
      const after = tokenCount(body, ["afterTokens", "after_tokens", "afterTokenCount"]);
      const detail = before !== null && after !== null ? before.toLocaleString("en-US") + " → " + after.toLocaleString("en-US") + " tokens" : "Tokens unavailable";
      rows.push({ key: "ev:" + wire.seq, seq: wire.seq, clock: shortClock(wire.ts), label: "Conversation compacted", detail, tone: "neutral" });
    } else if (name === "context.compaction_failed" || name === "context.compaction_stopped") {
      const cancelled = name === "context.compaction_stopped" || body.cancelled === true;
      rows.push({ key: "ev:" + wire.seq, seq: wire.seq, clock: shortClock(wire.ts), label: cancelled ? "Compaction cancelled" : "Compaction failed", detail: cancelled ? "Stopped before commit; history remains readable." : (asText(body.message) ?? "No reason reported."), tone: cancelled ? "attention" : "error" });
    } else if (name === "crew.monitoring" && body.schema === 1) {
      // W5's Chief monitoring notice delivery/clear record: what was handed to the Chief's run
      // context as data and what resolved. Nothing here claims the model acted on it or that any
      // work was cancelled, stopped or retried.
      const at = asText(body.at) ?? wire.ts;
      const clock = shortClock(at) ?? shortClock(wire.ts);
      const delivered = Array.isArray(body.delivered) ? body.delivered : [];
      const cleared = Array.isArray(body.cleared) ? body.cleared : [];
      const noSideEffects = body.no_side_effects === true;
      for (let index = 0; index < delivered.length; index++) {
        const entry = asRecord(delivered[index]);
        if (!entry) continue;
        const title = asText(entry.title) ?? "Monitoring notice";
        const reason = asText(entry.reason) ?? "No reason reported.";
        rows.push({
          key: "ev:" + wire.seq + ":delivered:" + index,
          seq: wire.seq,
          clock,
          label: "Monitoring notice delivered to Chief · " + clip(title, 120),
          detail: reason + " Delivered to the Chief's run context at " + (clock ?? "Unknown") + " as data. Nothing was cancelled, stopped or retried" + (noSideEffects ? "; no auto-cancel." : "."),
          tone: entry.tone === "warning" ? "attention" : "neutral",
        });
      }
      for (let index = 0; index < cleared.length; index++) {
        const entry = asRecord(cleared[index]);
        if (!entry) continue;
        const title = asText(entry.title) ?? "Monitoring notice";
        rows.push({
          key: "ev:" + wire.seq + ":cleared:" + index,
          seq: wire.seq,
          clock,
          label: "Monitoring notice cleared · " + clip(title, 120),
          detail: "No longer active; Orbyn did not cancel, stop or retry anything. It resolved on its own or through the worker's progress.",
          tone: "neutral",
        });
      }
    }
  }
  for (const item of items) {
    if (item.kind === "plan") {
      rows.push({ key: item.key, seq: item.seq, clock: shortClock(item.ts), label: "Plan updated", detail: item.steps.length + " item" + (item.steps.length === 1 ? "" : "s"), tone: "neutral" });
    } else if (item.kind === "approval") {
      const summary = item.approval.summary?.trim() || item.approval.kind || "request";
      rows.push({ key: item.key, seq: item.seq, clock: shortClock(item.ts), label: "Approval " + (item.approval.state ?? "requested"), detail: clip(summary, 120), tone: "attention" });
    } else if (item.kind === "tool" && toolFailed(item)) {
      rows.push({ key: item.key, seq: item.seq, clock: shortClock(item.ts), label: "Failed call", detail: clip(toolName(item), 120), tone: "error" });
    } else if (item.kind === "notice" && item.tone === "error") {
      rows.push({ key: item.key, seq: item.seq, clock: shortClock(item.ts), label: "Error", detail: clip(item.text, 120), tone: "error" });
    }
  }
  if (toolGroups.length > 0) {
    const toolByCall = new Map<string, ToolItem>();
    let latest = 0;
    for (const item of items) {
      if (item.seq > latest) latest = item.seq;
      if (item.kind === "tool") toolByCall.set(item.callId, item);
    }
    let after = latest + 1;
    for (const group of toolGroups) {
      const parent = toolByCall.get(group.parent_tool_call_id);
      const children: ToolChildRow[] = group.children.map((child) => {
        const state = trustedChildState(child.status);
        return { key: child.tool_call_id, label: child.tool, state: state.state, stateLabel: state.label, meta: trustedChildDuration(child.duration_ms) };
      });
      const warning = trustedGroupWarning(group.children);
      rows.push({
        key: "cg:" + group.parent_tool_call_id,
        seq: parent?.seq ?? after++,
        clock: parent ? shortClock(parent.ts) : null,
        label: group.parent_description || "Code Mode run",
        detail: group.child_count + (group.child_count === 1 ? " call" : " calls") + (group.parent_tool_name ? " · " + group.parent_tool_name : "") + (warning ? " · " + warning : ""),
        tone: "neutral",
        trusted: true,
        children,
      });
    }
  }
  rows.sort((a, b) => a.seq - b.seq);
  return rows.slice(-TIMELINE_LIMIT);
}
