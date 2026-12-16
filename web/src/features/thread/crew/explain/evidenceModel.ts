import type { JsonValue, WireThreadEvent } from "../../../../api/types";
import { callLabel, callRuns, callState, runLabel, runOutcomes, type CallKind } from "../../tools/toolCalls";
import type { ThreadItem, ToolItem } from "../../../../product/timeline/types";
import { callOutcome, toolFailed } from "../../../../product/timeline/toolTrace";
import { shortClock } from "../session/sessionFormat";
import { stripDelegationPreamble } from "../useBotSessionTranscript";

export type EvidenceTone = "good" | "info" | "wait" | "muted" | "bad";

export type EvidenceLevel = "available" | "selected" | "included_by_orbyn" | "confirmed_by_provider" | "unknown";

const LEVELS: readonly EvidenceLevel[] = ["available", "selected", "included_by_orbyn", "confirmed_by_provider", "unknown"];

export const EVIDENCE_LEVEL_LABEL: Record<EvidenceLevel, string> = {
  available: "Available",
  selected: "Selected",
  included_by_orbyn: "Included by Orbyn",
  confirmed_by_provider: "Confirmed by provider",
  unknown: "Unknown",
};
const EVIDENCE_LEVEL_TONE: Record<EvidenceLevel, EvidenceTone> = {
  available: "muted",
  selected: "info",
  included_by_orbyn: "info",
  confirmed_by_provider: "good",
  unknown: "muted",
};

function asRecord(value: JsonValue | undefined | null): Record<string, JsonValue | undefined> | null {
  return value && typeof value === "object" && !Array.isArray(value) ? value : null;
}
function asText(value: JsonValue | undefined): string | null {
  return typeof value === "string" && value.trim() ? value.trim() : null;
}
function asNumber(value: JsonValue | undefined): number | null {
  return typeof value === "number" && Number.isFinite(value) ? value : null;
}
function asStringList(value: JsonValue | undefined): string[] {
  return Array.isArray(value) ? value.filter((entry): entry is string => typeof entry === "string") : [];
}
function digestLabel(value: string | null): string | null {
  if (!value) return null;
  if (value.length <= 12) return "sha256:" + value;
  return "sha256:" + value.slice(0, 8) + "…" + value.slice(-4);
}
function levelOf(value: JsonValue | undefined): EvidenceLevel {
  return typeof value === "string" && (LEVELS as readonly string[]).includes(value) ? (value as EvidenceLevel) : "unknown";
}

// ---------------------------------------------------------------- context inclusion

export interface ContextSourceRow {
  key: string;
  name: string;
  origin: string;
  digest: string | null;
  detail: string;
  evidence: EvidenceLevel;
  evidenceLabel: string;
  tone: EvidenceTone;
  unchanged: boolean;
}

export interface ContextEvidence {
  /** True when a service-attested context.injection record exists in the loaded events. */
  hasInjection: boolean;
  attempt: string | null;
  task: string | null;
  checkpoint: string | null;
  rows: ContextSourceRow[];
  /** True when the instruction scan was incomplete; prior inventory is kept for comparison only. */
  instructionsComplete: boolean;
  instructionChanges: { added: string[]; changed: string[]; removed: string[]; omitted: string[] };
  afterCompaction: boolean;
  restoreNote: string | null;
  sourceCount: number;
}

const EMPTY_CONTEXT: ContextEvidence = {
  hasInjection: false,
  attempt: null,
  task: null,
  checkpoint: null,
  rows: [],
  instructionsComplete: true,
  instructionChanges: { added: [], changed: [], removed: [], omitted: [] },
  afterCompaction: false,
  restoreNote: null,
  sourceCount: 0,
};

function sourceRow(source: JsonValue, index: number): ContextSourceRow | null {
  const body = asRecord(source);
  if (!body) return null;
  const kind = asText(body.kind) ?? "";
  const declared = asText(body.name) ?? "";
  const origin = asText(body.origin) ?? "";
  const evidence = levelOf(body.evidence);
  const digest = digestLabel(asText(body.version));
  const unchanged = body.unchanged === true;
  const base = { evidence, evidenceLabel: EVIDENCE_LEVEL_LABEL[evidence], tone: EVIDENCE_LEVEL_TONE[evidence], digest, unchanged };
  const path = asText(body.path);
  if (kind === "instructions" || (kind === "" && path !== null)) {
    const scope = asText(body.scope);
    const state = asText(body.state);
    const reason = asText(body.reason);
    const name = path ?? declared ?? "Instructions";
    const omitted = state === "omitted";
    return {
      ...base,
      key: "instructions:" + name + ":" + index,
      name,
      origin: scope ? "Workspace instructions · " + scope : "Workspace instructions",
      detail: omitted
        ? "Omitted from this attempt" + (reason ? " · " + reason : "") + ". A failed read never counts as delivered."
        : "Resolved from the trusted checkout. Available does not mean the worker read it; a file read does not prove inclusion.",
    };
  }
  if (kind === "context") {
    const included = body.included !== false;
    return {
      ...base,
      key: "context:" + index,
      name: "Orbyn context",
      origin: "Orbyn run context",
      detail: included
        ? "Assembled into the request by Orbyn; no provider receipt. Delivery does not prove the instruction was followed."
        : (asText(body.note) ?? "Assembled but not sent for this run kind."),
    };
  }
  if (kind === "brief") {
    return {
      ...base,
      key: "brief:" + index,
      name: "Attempt brief",
      origin: origin === "crew" ? "Crew brief" : origin === "person" ? "Person prompt" : "Brief",
      detail: "Included by Orbyn at dispatch. A changed brief creates a new attempt.",
    };
  }
  if (kind === "skills") {
    const count = asNumber(body.count);
    const required = asStringList(body.required);
    const inventoryComplete = body.inventory_complete !== false;
    return {
      ...base,
      key: "skills:" + index,
      name: "Selected skills" + (count !== null ? " · " + count : ""),
      origin: "Skill inventory",
      detail: "Selected by Orbyn" + (required.length > 0 ? " · required: " + required.slice(0, 5).join(", ") + (required.length > 5 ? " +" + (required.length - 5) : "") : "") + (inventoryComplete ? "" : " · inventory incomplete") + ". A catalog entry shows availability; loading is a separate operation and use is never claimed.",
    };
  }
  if (kind === "provider") {
    return {
      ...base,
      key: "provider:" + index,
      name: "Provider context",
      origin: origin || "provider",
      evidence: "unknown",
      evidenceLabel: EVIDENCE_LEVEL_LABEL.unknown,
      tone: "muted",
      detail: "Context unavailable · the provider owns its prompt and reports no delivery receipt; Orbyn makes no claim about what it included.",
    };
  }
  return {
    ...base,
    key: "source:" + (kind || "unknown") + ":" + index,
    name: declared || kind || "Context source",
    origin: origin || "unknown origin",
    detail: "Evidence level " + EVIDENCE_LEVEL_LABEL[evidence] + "; no claim is made beyond the recorded evidence.",
  };
}

/** Builds the per-worker context inclusion reading from the latest recorded injection event. */
export function contextEvidenceOf(events: readonly WireThreadEvent[]): ContextEvidence {
  let latest: WireThreadEvent | null = null;
  for (const wire of events) {
    if (wire.event.type === "CUSTOM" && wire.event.name === "context.injection") latest = wire;
  }
  if (!latest || latest.event.type !== "CUSTOM") return EMPTY_CONTEXT;
  const body = asRecord(latest.event.value);
  if (!body) return EMPTY_CONTEXT;
  const rawSources = Array.isArray(body.sources) ? body.sources : [];
  const rows = rawSources.map((source, index) => sourceRow(source, index)).filter((row): row is ContextSourceRow => row !== null);
  const instructions = asRecord(body.instructions);
  const reportedComplete = instructions?.complete;
  const changes = {
    added: instructions ? asStringList(instructions.added) : [],
    changed: instructions ? asStringList(instructions.changed) : [],
    removed: instructions ? asStringList(instructions.removed) : [],
    omitted: instructions ? asStringList(instructions.omitted) : [],
  };
  const restore = asRecord(body.restore);
  const checkpointValue = body.checkpoint;
  return {
    hasInjection: true,
    attempt: asText(body.attempt),
    task: asText(body.task),
    checkpoint: typeof checkpointValue === "string" ? checkpointValue : null,
    rows,
    instructionsComplete: reportedComplete !== false,
    instructionChanges: changes,
    afterCompaction: body.after_compaction === true,
    restoreNote: restore ? asText(restore.note) : null,
    sourceCount: rows.length,
  };
}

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
}

const TIMELINE_LIMIT = 40;

/** Recorded checkpoints, context assembly and evidence events, in event order. */
export function timelineOf(evidenceEvents: readonly WireThreadEvent[], items: readonly ThreadItem[]): TimelineRow[] {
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
  rows.sort((a, b) => a.seq - b.seq);
  return rows.slice(-TIMELINE_LIMIT);
}
