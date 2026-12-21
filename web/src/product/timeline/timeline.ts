import type { PlanItem, ReasoningItem, RunSpan, ThreadItem, ToolItem } from "./types";
import { isBackgroundTaskNoticeCode } from "./backgroundTasks";
import { isCompactionNoticeCode } from "./compaction";
import { summarizeWork } from "./toolTrace";
import { workDuration } from "../../lib/format";

export type WorkItem = ReasoningItem | ToolItem;

/** Neighbouring tool calls and reasoning, read as one line until opened. */
export interface WorkGroup {
  kind: "work";
  key: string;
  items: WorkItem[];
}

/** A finished turn's working: everything but the prompt and the answer. */
export interface TurnFold {
  kind: "fold";
  key: string;
  label: string;
  entries: TimelineEntry[];
}

/** The live header while a turn runs. */
export interface WorkingRow {
  kind: "working";
  key: string;
  since: string;
}

/** A provider checklist belongs to a single turn, even when a newer turn is live. */
export type TurnPlan = PlanItem & { turnLive?: boolean; elapsedLabel?: string };
type Shown = Exclude<ThreadItem, WorkItem | PlanItem> | TurnPlan;
export type TimelineEntry = Shown | WorkGroup | TurnFold | WorkingRow;

const isWork = (item: ThreadItem): item is WorkItem => item.kind === "reasoning" || item.kind === "tool";

/** Folds consecutive reasoning and tool calls into one work group. */
export function groupWork(items: readonly ThreadItem[]): (Shown | WorkGroup)[] {
  const entries: (Shown | WorkGroup)[] = [];
  let run: WorkItem[] = [];
  const close = () => {
    const first = run[0];
    if (first) entries.push({ kind: "work", key: `work:${first.key}`, items: run });
    run = [];
  };
  for (const item of items) {
    if (isWork(item)) {
      run.push(item);
    } else {
      close();
      entries.push(item);
    }
  }
  close();
  return entries;
}

/** Older live work remains available without mounting an unbounded tool log. */
function liveWork(items: readonly ThreadItem[], runId: string): TimelineEntry[] {
  const groups = groupWork(items);
  let count = 0;
  const olderKeys = new Set<string>();
  let newest = true;
  for (const group of [...groups].reverse()) {
    if (group.kind !== "work") continue;
    count += group.items.length;
    // The newest group always stays in view, even when it alone passes the bound.
    if (count > LIVE_ROW_LIMIT && !newest) olderKeys.add(group.key);
    newest = false;
  }
  const entries: TimelineEntry[] = [];
  let older: WorkGroup[] = [];
  const flush = () => {
    const first = older[0];
    if (first) entries.push({ kind: "fold", key: `earlier:${runId}:${first.key}`,
      label: `Show ${older.reduce((sum, group) => sum + group.items.length, 0)} earlier activities`, entries: older });
    older = [];
  };
  for (const group of groups) {
    if (group.kind === "work" && olderKeys.has(group.key)) older.push(group);
    else { flush(); entries.push(group); }
  }
  flush();
  return entries;
}

/** Stays in view after a turn: a question still open, a failure, the files it changed. */
const staysVisible = (item: ThreadItem): boolean => {
  switch (item.kind) {
    case "approval":
      return item.approval.state === "pending";
    case "notice":
      return item.tone === "error" || item.code === "run_stopped" || item.code === "engine_warning" || isCompactionNoticeCode(item.code) || isBackgroundTaskNoticeCode(item.code);
    case "activity":
      return item.activityType === "context-compaction";
    case "diff":
      return true;
    // Counterexample cards are findings and questions that stay readable after the turn.
    case "counterexample_finding":
    case "counterexample_comparison":
    case "stopped":
    case "bot_result":
    case "context_handoff":
      return true;
    case "message":
      return item.role === "user";
    default:
      return false;
  }
};

function foldLabel(span: RunSpan | undefined, items: readonly ThreadItem[]): string {
  const start = span?.startedAt ?? items[0]?.ts;
  const end = span?.endedAt ?? items.at(-1)?.ts;
  const ms = start && end ? new Date(end).getTime() - new Date(start).getTime() : Number.NaN;
  const duration = Number.isFinite(ms) ? workDuration(ms) : null;
  if (span?.outcome === "cancelled") return duration ? `You stopped after ${duration}` : "You stopped this response";
  const work = items.filter(isWork);
  if (!items.some((item) => item.kind === "plan" && item.steps.length) && work.some((item) => item.kind === "tool")) {
    const { summary } = summarizeWork(work);
    return duration ? `${summary} · ${duration}` : summary;
  }
  return duration ? `Worked for ${duration}` : "Worked";
}

function arrangeTurn(items: readonly ThreadItem[], runId: string, span: RunSpan | undefined, live: boolean): TimelineEntry[] {
  const lead = items.findIndex((item) => item.kind !== "message" || item.role !== "user");
  const prompts = lead === -1 ? items : items.slice(0, lead);
  const body = lead === -1 ? [] : items.slice(lead);
  // Replacements can keep their original array positions. Sequence, not row order,
  // says which snapshot is newest. Different keys remain findable in the fold.
  const plans = body.filter((item): item is PlanItem => item.kind === "plan");
  const latest = plans.reduce<PlanItem | undefined>((last, item) => !last || item.seq > last.seq ? item : last, undefined);
  const plan: TurnPlan | undefined = latest?.steps.length ? { ...latest, turnLive: live } : undefined;
  if (live) {
    const since = span?.startedAt ?? body[0]?.ts ?? prompts[0]?.ts;
    const previous = plans.filter((item) => item !== latest && item.steps.length);
    const earlier: TurnFold[] = previous.length
      ? [{ kind: "fold", key: `plans:${runId}`, label: "Earlier plan updates", entries: previous }]
      : [];
    return [
      ...groupWork(prompts),
      ...(since ? [{ kind: "working" as const, key: `working:${runId}`, since }] : []),
      ...(plan ? [plan] : []),
      ...earlier,
      ...liveWork(plans.length ? body.filter((item) => item.kind !== "plan") : body, runId),
    ];
  }
  let answer = -1;
  body.forEach((item, at) => {
    if (item.kind === "message" && item.role !== "user") answer = at;
  });
  const hidden = body.filter((item, at) => item !== latest && at !== answer && !staysVisible(item));
  const shown = body.filter((item, at) => at === answer || staysVisible(item));
  if (!hidden.length && !plan) return groupWork(items.filter((item) => item !== latest));
  const label = foldLabel(span, items);
  const work: TurnFold[] = hidden.length
    ? [{ kind: "fold", key: `fold:${runId}`, label, entries: groupWork(hidden) }]
    : [];
  if (plan && !hidden.length) plan.elapsedLabel = label;
  return [
    ...groupWork(prompts),
    ...work,
    ...(plan ? [plan] : []),
    ...groupWork(shown),
  ];
}

const arrangedCache = new WeakMap<
  readonly ThreadItem[],
  { runs: Readonly<Record<string, RunSpan>>; activeRunId: string | null; entries: TimelineEntry[] }
>();

/** Turns the log into rows: each finished turn folds, the running one stays open. */
export function arrangeTimeline(
  items: readonly ThreadItem[],
  runs: Readonly<Record<string, RunSpan>>,
  activeRunId: string | null,
): TimelineEntry[] {
  const cached = arrangedCache.get(items);
  if (cached && cached.runs === runs && cached.activeRunId === activeRunId) return cached.entries;
  const entries: TimelineEntry[] = [];
  let turn: ThreadItem[] = [];
  let current: string | null = null;
  const close = () => {
    if (turn.length === 0) return;
    if (current === null) {
      entries.push(...groupWork(turn));
    } else {
      const span = runs[current];
      const live = current === activeRunId;
      entries.push(...arrangeTurn(turn, current, span, live));
    }
    turn = [];
  };
  for (const item of items) {
    if (item.runId !== current) {
      close();
      current = item.runId;
    }
    turn.push(item);
  }
  close();
  arrangedCache.set(items, { runs, activeRunId, entries });
  return entries;
}

/** The row that shows a message, or the fold that holds it. */
export function entryForMessage(entries: readonly TimelineEntry[], messageId: string): string | null {
  const holds = (entry: TimelineEntry): boolean =>
    entry.kind === "fold"
      ? entry.entries.some(holds)
      : entry.kind === "message" && (entry.key === `msg:${messageId}` || entry.key.endsWith(`:${messageId}`));
  return entries.find(holds)?.key ?? null;
}

export const runningTools = (items: readonly ThreadItem[]): ToolItem[] =>
  items.filter((item): item is ToolItem => item.kind === "tool" && item.result === null && !item.done);

/** Offers older rows on demand so a long run stays light. */
export const LIVE_ROW_LIMIT = 30;

/** The row that shows an item, inside a fold or on its own. */
export function entryIndexOf(entries: readonly TimelineEntry[], key: string): number {
  const holds = (entry: TimelineEntry): boolean =>
    entry.kind === "fold" ? entry.entries.some(holds) : entry.key === key;
  return entries.findIndex(holds);
}

const maxAssistantTsCache = new WeakMap<readonly ThreadItem[], string>();

function maxAssistantTsOf(items: readonly ThreadItem[]): string {
  const cached = maxAssistantTsCache.get(items);
  if (cached !== undefined) return cached;
  let max = "";
  for (const item of items) {
    if (item.kind === "message" && item.role === "assistant" && item.ts > max) max = item.ts;
  }
  maxAssistantTsCache.set(items, max);
  return max;
}

/**
 * The first reply between your last visit and this one, unless the whole conversation
 * is new. Anything after `arrivedAt` you watched arrive, so it never moves the line.
 */
export function firstUnread(items: readonly ThreadItem[], readUpTo: string | null, arrivedAt: string): string | null {
  if (!readUpTo) return null;
  if (maxAssistantTsOf(items) <= readUpTo) return null;
  let sawFirstReply = false;
  for (const item of items) {
    if (item.kind !== "message" || item.role !== "assistant") continue;
    const isFirst = !sawFirstReply;
    sawFirstReply = true;
    if (item.ts > readUpTo && item.ts < arrivedAt) return isFirst ? null : item.key;
  }
  return null;
}
