import type { JsonValue, Thread, WireThreadEvent } from "../../../../api/types";
import { isCrewChiefNudgePrompt, isCrewWakePrompt } from "../../../../product/timeline/botResult";
import { withoutRewound } from "../../../../product/timeline/projection";
import { callOutcome } from "../../../../product/timeline/toolTrace";
import type {
  BotResultItem, ChiefInternalTextItem, MessageItem, NoticeItem,
  ReasoningItem, RunSpan, ThreadItem, ThreadLog, ToolItem,
} from "../../../../product/timeline/types";

export type WorkLogFilter = "all" | "scratchpad" | "tools" | "comms" | "failures";

/** Whether a thread is a live primary thread eligible for Chief-of-Staff surfaces. */
export function isChiefEligibleThread(thread: Thread | null | undefined): boolean {
  if (!thread) return false;
  const relation = thread.lifecycle?.relation ?? null;
  return (
    thread.imported_at === undefined
    && !thread.scratch
    && !thread.project_removed
    && relation !== "crew"
    && relation !== "subagent"
    && relation !== "side"
    && relation !== "side_chat"
  );
}

export const WORK_LOG_FILTERS: readonly { id: WorkLogFilter; label: string }[] = [
  { id: "all", label: "All" },
  { id: "scratchpad", label: "Scratchpad" },
  { id: "tools", label: "Tools" },
  { id: "comms", label: "Comms" },
  { id: "failures", label: "Failures" },
];

export interface WorkLogModeBadge {
  label: string;
  tone: "neutral" | "warn" | "muted";
  mode: "tool_only" | "downgraded" | "standard";
}

export type WorkLogEntry =
  | { kind: "scratchpad"; key: string; seq: number; ts: string; item: ChiefInternalTextItem }
  | { kind: "reasoning"; key: string; seq: number; ts: string; item: ReasoningItem }
  | { kind: "tool"; key: string; seq: number; ts: string; item: ToolItem; failed: boolean }
  | { kind: "wake"; key: string; seq: number; ts: string; tag: "crew-bot-results" | "crew-chief-nudge"; summary: string; rawText: string }
  | { kind: "bot_result"; key: string; seq: number; ts: string; item: BotResultItem; attention: boolean }
  | { kind: "comms"; key: string; seq: number; ts: string; item: MessageItem; messageId: string; isFallback: boolean }
  | { kind: "notice"; key: string; seq: number; ts: string; item: NoticeItem; isFailure: boolean }
  | { kind: "silent_handoff"; key: string; seq: number; ts: string; delegatedBots: readonly string[] };

export interface WorkLogRunGroup {
  runId: string;
  runNumber: number | null;
  span: RunSpan | undefined;
  live: boolean;
  startedAt: string;
  modeBadge: WorkLogModeBadge;
  silentHandoff: boolean;
  outcomeLabel: string | null;
  outcomeTone: "neutral" | "warn" | "danger" | "muted";
  entries: WorkLogEntry[];
  maxSeq: number;
}

/** True when a thread log contains any Quiet Chief metadata or private scratchpad entries. */
export function hasChiefWorkLogData(log: ThreadLog | undefined): boolean {
  if (!log) return false;
  if (log.internalWork && Object.values(log.internalWork).some((list) => list.length > 0)) return true;
  return Object.values(log.runs).some((span) => span.chiefCommsMode !== undefined || span.chiefSilentHandoff === true);
}

/** Converts a projected message key (`msg:<runId>:<messageId>`) into the id `entryForMessage` expects. */
export const messageIdFromKey = (key: string): string => (key.startsWith("msg:") ? key.slice(4) : key);

export function runModeBadge(span: RunSpan | undefined): WorkLogModeBadge {
  if (span?.chiefCommsMode === "tool_only") return { label: "Tool-only comms", tone: "neutral", mode: "tool_only" };
  if (span?.chiefCommsDowngradeReason === "engine_without_mcp") {
    return { label: "Downgraded: engine lacks MCP", tone: "warn", mode: "downgraded" };
  }
  if (span?.chiefCommsDowngradeReason === "mcp_bridge_unavailable") {
    return { label: "Downgraded: MCP bridge unavailable", tone: "warn", mode: "downgraded" };
  }
  if (span?.chiefCommsDowngradeReason === "not_team_chief_thread") {
    return { label: "Downgraded: not a Team Chief thread", tone: "warn", mode: "downgraded" };
  }
  return { label: "Standard", tone: "muted", mode: "standard" };
}

function outcomeOf(span: RunSpan | undefined, live: boolean): { label: string | null; tone: WorkLogRunGroup["outcomeTone"] } {
  if (live) return { label: "Running", tone: "neutral" };
  if (span?.outcome === "failed") return { label: "Failed", tone: "danger" };
  if (span?.outcome === "cancelled") return { label: "Stopped", tone: "warn" };
  if (span?.outcome === "success") return { label: "Finished", tone: "muted" };
  return { label: null, tone: "muted" };
}

function summarizeWakeText(raw: string): string {
  const inner = raw
    .replace(/^\s*<(?:crew-bot-results|crew-chief-nudge)\b[^>]*>/i, "")
    .replace(/<\/(?:crew-bot-results|crew-chief-nudge)>\s*$/i, "")
    .replace(/\s+/g, " ")
    .trim();
  if (!inner) return "Internal wake prompt";
  return inner.length > 220 ? `${inner.slice(0, 219).trimEnd()}…` : inner;
}

const itemRunId = (item: ThreadItem): string =>
  item.runId ?? item.implicitRunId ?? (item.kind === "bot_result" ? item.callerRunId ?? "" : "");

const recordOf = (value: JsonValue | undefined): { [key in string]?: JsonValue } | null =>
  typeof value === "object" && value !== null && !Array.isArray(value) ? value : null;

function readSilentHandoffEvents(events: readonly WireThreadEvent[]): Map<string, WorkLogEntry[]> {
  const byRun = new Map<string, WorkLogEntry[]>();
  const terminalRuns = new Set<string>();
  let openRunId: string | null = null;
  for (const wire of withoutRewound(events)) {
    const ev = wire.event;
    const eventRunId = (ev.type === "RUN_STARTED" || ev.type === "RUN_FINISHED") && ev.runId ? ev.runId : null;
    const effectiveRunId = wire.run_id ?? eventRunId ?? openRunId;
    if (effectiveRunId && terminalRuns.has(effectiveRunId)) continue;
    if (ev.type === "RUN_STARTED") {
      openRunId = wire.run_id === null && ev.runId ? ev.runId : null;
    } else if (ev.type === "RUN_FINISHED" || ev.type === "RUN_ERROR") {
      if (effectiveRunId) terminalRuns.add(effectiveRunId);
      openRunId = null;
    }
    if (ev.type !== "CUSTOM" || ev.name !== "crew.chief_silent_handoff") continue;
    const body = recordOf(ev.value);
    const bodyRunId = typeof body?.runId === "string" && body.runId.trim() ? body.runId.trim() : null;
    const runKey = wire.run_id ?? bodyRunId ?? effectiveRunId ?? "";
    if (runKey && terminalRuns.has(runKey)) continue;
    const delegatedBots = Array.isArray(body?.delegatedBots)
      ? body.delegatedBots.filter((v): v is string => typeof v === "string" && v.trim().length > 0)
      : [];
    const list = byRun.get(runKey) ?? [];
    list.push({ kind: "silent_handoff", key: `silent-handoff:${runKey}:${wire.seq}`, seq: wire.seq, ts: wire.ts, delegatedBots });
    byRun.set(runKey, list);
  }
  return byRun;
}

/** Groups a thread log's private execution trace into runs (newest first, entries chronological inside each run). */
export function buildWorkLogRuns(log: ThreadLog, activeRunId: string | null): WorkLogRunGroup[] {
  const buckets = new Map<string, WorkLogEntry[]>();
  const ensure = (runId: string): WorkLogEntry[] => {
    let list = buckets.get(runId);
    if (!list) { list = []; buckets.set(runId, list); }
    return list;
  };
  for (const runId of Object.keys(log.runs)) ensure(runId);
  if (log.internalWork) {
    for (const [key, items] of Object.entries(log.internalWork)) {
      for (const item of items) ensure(item.runId ?? key).push({ kind: "scratchpad", key: item.key, seq: item.seq, ts: item.ts, item });
    }
  }
  for (const item of log.items) {
    const rid = itemRunId(item);
    const cancelled = rid ? log.runs[rid]?.outcome === "cancelled" : false;
    if (item.kind === "reasoning") {
      ensure(rid).push({ kind: "reasoning", key: item.key, seq: item.seq, ts: item.ts, item });
    } else if (item.kind === "tool") {
      const failed = callOutcome(item, cancelled) === "failed" || item.outcome === "failure" || (item.exitCode !== null && item.exitCode !== 0);
      ensure(rid).push({ kind: "tool", key: item.key, seq: item.seq, ts: item.ts, item, failed });
    } else if (item.kind === "message" && item.role === "user" && isCrewWakePrompt(item.text)) {
      ensure(rid).push({
        kind: "wake", key: `wake:${item.key}`, seq: item.seq, ts: item.ts,
        tag: isCrewChiefNudgePrompt(item.text) ? "crew-chief-nudge" : "crew-bot-results",
        summary: summarizeWakeText(item.text), rawText: item.text,
      });
    } else if (item.kind === "message" && item.role !== "user") {
      ensure(rid).push({
        kind: "comms", key: `comms:${item.key}`, seq: item.seq, ts: item.ts, item,
        messageId: messageIdFromKey(item.key), isFallback: item.chiefMessage?.kind === "fallback",
      });
    } else if (item.kind === "bot_result") {
      const attention = item.status === "Failed" || item.needsPerson === true || item.reviewRequired === true || Boolean(item.reviewWarning);
      ensure(rid).push({ kind: "bot_result", key: item.key, seq: item.seq, ts: item.ts, item, attention });
    } else if (item.kind === "notice") {
      const isFailure = item.tone === "error" || item.tone === "warn" || item.code === "permission.denied" || item.code === "crew.chief_empty_notice";
      ensure(rid).push({ kind: "notice", key: item.key, seq: item.seq, ts: item.ts, item, isFailure });
    }
  }
  for (const [rid, handoffs] of readSilentHandoffEvents(log.events)) ensure(rid).push(...handoffs);

  const rawGroups: Omit<WorkLogRunGroup, "runNumber">[] = [];
  for (const [runId, entries] of buckets.entries()) {
    const span = runId ? log.runs[runId] : undefined;
    const live = Boolean(activeRunId && runId === activeRunId && span?.endedAt == null);
    if (entries.length === 0 && !live && span?.chiefCommsMode === undefined && span?.chiefSilentHandoff !== true) continue;
    entries.sort((a, b) => a.seq - b.seq);
    const maxSeq = entries.reduce((max, entry) => Math.max(max, entry.seq), 0);
    const startedAt = span?.startedAt ?? entries[0]?.ts ?? "";
    const outcome = outcomeOf(span, live);
    rawGroups.push({
      runId, span, live, startedAt, modeBadge: runModeBadge(span),
      silentHandoff: span?.chiefSilentHandoff === true || entries.some((entry) => entry.kind === "silent_handoff"),
      outcomeLabel: outcome.label, outcomeTone: outcome.tone, entries, maxSeq,
    });
  }

  const chrono = [...rawGroups].sort((a, b) => (a.startedAt || "").localeCompare(b.startedAt || "") || a.maxSeq - b.maxSeq);
  const numbers = new Map<string, number>();
  let nextNum = 1;
  for (const group of chrono) if (group.runId) numbers.set(group.runId, nextNum++);

  return rawGroups
    .map((group) => ({ ...group, runNumber: group.runId ? (numbers.get(group.runId) ?? null) : null }))
    .sort((a, b) => (a.live !== b.live ? (a.live ? -1 : 1) : b.maxSeq - a.maxSeq || (b.startedAt || "").localeCompare(a.startedAt || "")));
}

function matchesFilter(entry: WorkLogEntry, filter: WorkLogFilter): boolean {
  if (filter === "all") return true;
  if (filter === "scratchpad") return entry.kind === "scratchpad" || entry.kind === "reasoning";
  if (filter === "tools") return entry.kind === "tool" || entry.kind === "wake" || entry.kind === "bot_result" || entry.kind === "silent_handoff";
  if (filter === "comms") return entry.kind === "comms";
  if (entry.kind === "tool") return entry.failed;
  if (entry.kind === "bot_result") return entry.attention;
  if (entry.kind === "notice") return entry.isFailure;
  if (entry.kind === "comms") return entry.isFallback;
  return false;
}

function entrySearchHaystack(entry: WorkLogEntry): string {
  switch (entry.kind) {
    case "scratchpad": return `private scratchpad chief.internal_text ${entry.item.text}`;
    case "reasoning": return `reasoning thought ${entry.item.text}`;
    case "tool": return `${entry.item.name} ${entry.item.args} ${entry.item.output} ${entry.item.result ?? ""}`;
    case "wake": return `wake ${entry.tag} ${entry.rawText}`;
    case "bot_result": return `${entry.item.botName} ${entry.item.botId} ${entry.item.status} ${entry.item.summary ?? ""} ${entry.item.error ?? ""}`;
    case "comms": return `${entry.isFallback ? "promoted fallback" : entry.item.chiefMessage ? "crew_tell_user" : "assistant"} ${entry.item.chiefMessage?.kind ?? "reply"} ${entry.item.chiefMessage?.headline ?? ""} ${entry.item.text}`;
    case "notice": return `${entry.item.code ?? ""} ${entry.item.text}`;
    case "silent_handoff": return `silent handoff ${entry.delegatedBots.join(" ")}`;
  }
}

export function filterWorkLogRuns(
  runs: readonly WorkLogRunGroup[],
  filter: WorkLogFilter,
  query: string,
): { runs: WorkLogRunGroup[]; totalEntries: number; matchedEntries: number } {
  const needle = query.trim().toLowerCase();
  const isFiltered = filter !== "all" || needle.length > 0;
  let totalEntries = 0;
  let matchedEntries = 0;
  const out: WorkLogRunGroup[] = [];
  for (const run of runs) {
    totalEntries += run.entries.length;
    const entries = isFiltered
      ? run.entries.filter((entry) => matchesFilter(entry, filter) && (!needle || entrySearchHaystack(entry).toLowerCase().includes(needle)))
      : run.entries;
    matchedEntries += entries.length;
    if (!isFiltered || entries.length > 0) out.push({ ...run, entries });
  }
  return { runs: out, totalEntries, matchedEntries };
}
