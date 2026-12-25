import type { JsonValue, WireThreadEvent } from "../../../api/types";
import type { BackgroundTaskState, ChiefInternalTextItem, ChiefMessageMeta, RunSpan, SentAttachment, SubagentActivity, ThreadItem, ThreadLog, TimelineEntry, ToolHeartbeat } from "../types";

const MAX_SEEN_DEPTH = 64;

export function jsonRecord(value: JsonValue | undefined): { [key in string]?: JsonValue } | null {
  return typeof value === "object" && value !== null && !Array.isArray(value) ? value : null;
}

export function readText(body: { [key in string]?: JsonValue }, key: string): string | null {
  const value = body[key];
  if (typeof value !== "string") return null;
  const trimmed = value.trim();
  return trimmed.length > 0 ? trimmed : null;
}

export const emptyLog: ThreadLog = {
  events: [],
  seen: new Set(),
  lastSeq: 0,
  items: [],
  timeline: [],
  runs: {},
  subagents: [],
  backgroundTasks: {},
  toolHeartbeat: null,
  usage: null,
  sent: {},
  internalWork: {},
};

/**
 * Immutable persistent wrapper over `(parent, added)` so extending `seen` on
 * monotonic streaming batches is O(1) without mutating any prior `ThreadLog.seen`.
 * Flattens into a plain `Set<number>` when nesting depth exceeds `MAX_SEEN_DEPTH`.
 */
export class LayeredSeqSet implements ReadonlySet<number> {
  readonly size: number;
  readonly depth: number;
  private readonly parent: ReadonlySet<number>;
  private readonly added: readonly number[] | ReadonlySet<number>;

  constructor(parent: ReadonlySet<number>, added: readonly number[]) {
    this.parent = parent;
    this.added = added.length > 8 ? new Set(added) : added;
    this.size = parent.size + added.length;
    this.depth = parent instanceof LayeredSeqSet ? parent.depth + 1 : 1;
  }

  private static layerHas(layer: readonly number[] | ReadonlySet<number>, value: number): boolean {
    if (Array.isArray(layer)) {
      for (let i = 0; i < layer.length; i += 1) {
        if (layer[i] === value) return true;
      }
      return false;
    }
    return (layer as ReadonlySet<number>).has(value);
  }

  has(value: number): boolean {
    if (LayeredSeqSet.layerHas(this.added, value)) return true;
    let cur: ReadonlySet<number> = this.parent;
    while (cur instanceof LayeredSeqSet) {
      if (LayeredSeqSet.layerHas(cur.added, value)) return true;
      cur = cur.parent;
    }
    return cur.has(value);
  }

  *values(): SetIterator<number> {
    const layers: (readonly number[] | ReadonlySet<number>)[] = [this.added];
    let cur: ReadonlySet<number> = this.parent;
    while (cur instanceof LayeredSeqSet) {
      layers.push(cur.added);
      cur = cur.parent;
    }
    for (const v of cur) yield v;
    for (let i = layers.length - 1; i >= 0; i -= 1) {
      for (const v of layers[i]!) yield v;
    }
  }

  keys(): SetIterator<number> { return this.values(); }
  *entries(): SetIterator<[number, number]> { for (const v of this.values()) yield [v, v]; }
  [Symbol.iterator](): SetIterator<number> { return this.values(); }
  forEach(callbackfn: (value: number, value2: number, set: ReadonlySet<number>) => void, thisArg?: unknown): void {
    for (const v of this.values()) callbackfn.call(thisArg, v, v, this);
  }
}

/** Returns an immutable `ReadonlySet<number>` with `prev` plus unique disjoint seqs from `fresh`. */
export function extendSeen(prev: ReadonlySet<number>, fresh: readonly WireThreadEvent[]): ReadonlySet<number> {
  if (fresh.length === 0) return prev;
  if (prev.size === 0) {
    const set = new Set<number>();
    for (let i = 0; i < fresh.length; i += 1) set.add(fresh[i]!.seq);
    return set;
  }
  const prevDepth = prev instanceof LayeredSeqSet ? prev.depth : 0;
  if (prevDepth >= MAX_SEEN_DEPTH) {
    const flat = new Set<number>(prev);
    for (let i = 0; i < fresh.length; i += 1) flat.add(fresh[i]!.seq);
    return flat;
  }
  const seqs = new Array<number>(fresh.length);
  for (let i = 0; i < fresh.length; i += 1) seqs[i] = fresh[i]!.seq;
  return new LayeredSeqSet(prev, seqs);
}

/** Mutable working copy used while folding one batch. */
export interface Fold {
  threadId: string;
  items: ThreadItem[];
  itemsCloned: boolean;
  index: Map<string, number>;
  timeline: TimelineEntry[];
  timelineCloned: boolean;
  runs: Record<string, RunSpan>;
  runsCloned: boolean;
  subagents: SubagentActivity[];
  backgroundTasks: Record<string, BackgroundTaskState>;
  backgroundTasksCloned: boolean;
  toolHeartbeat: ToolHeartbeat | null;
  usage: JsonValue | null;
  /** What each run's message carried, by run id. */
  sent: Record<string, readonly SentAttachment[]>;
  sentCloned: boolean;
  /** Private Chief scratchpad entries by run id; never placed into `items`. */
  internalWork: Record<string, readonly ChiefInternalTextItem[]>;
  internalWorkCloned: boolean;
  /** Implicit run id tracked from `RUN_STARTED` when `wire.run_id === null` (e.g. forked threads). */
  openRunId: string | null;
  /** `crew.chief_message` metadata buffered until its paired `TEXT_MESSAGE_START` arrives. */
  pendingChiefMessages: Map<string, ChiefMessageMeta>;
  suppressedMessages: Set<string>;
  botResultTaskIds: Set<string>;
}

/**
 * Internal per-log bookkeeping kept out of `ThreadLog` so incremental streaming deltas
 * avoid O(E) rebuilding of `itemIndex` while keeping every `ThreadLog` snapshot
 * strictly immutable (including when a caller branches or shallow-spreads an older log).
 */
export interface LogMeta {
  /** True until a successor log takes ownership of the internal lookup maps. */
  owned: boolean;
  itemIndex: Map<string, number>;
  suppressedMessages: Set<string>;
  botResultTaskIds: Set<string>;
  openRunId: string | null;
  pendingChiefMessages: Map<string, ChiefMessageMeta>;
}

export const logMeta = new WeakMap<ThreadLog, LogMeta>();

export function createFold(threadId: string, log: ThreadLog, incremental: boolean, reusedMeta: LogMeta | null): Fold {
  const baseLog = incremental ? log : emptyLog;
  let index: Map<string, number>;
  let suppressedMessages: Set<string>;
  let botResultTaskIds: Set<string>;
  let openRunId: string | null;
  let pendingChiefMessages: Map<string, ChiefMessageMeta>;

  if (incremental && reusedMeta) {
    index = reusedMeta.itemIndex;
    suppressedMessages = reusedMeta.suppressedMessages;
    botResultTaskIds = reusedMeta.botResultTaskIds;
    openRunId = reusedMeta.openRunId;
    pendingChiefMessages = reusedMeta.pendingChiefMessages;
  } else {
    index = new Map<string, number>();
    suppressedMessages = new Set<string>();
    botResultTaskIds = new Set<string>();
    openRunId = null;
    pendingChiefMessages = new Map<string, ChiefMessageMeta>();
    if (incremental) {
      for (let i = 0; i < log.items.length; i += 1) {
        const item = log.items[i]!;
        index.set(item.key, i);
        if (item.kind === "bot_result") {
          botResultTaskIds.add(item.taskId);
          if (item.fallbackMessageId) suppressedMessages.add(item.fallbackMessageId);
        }
      }
    }
  }

  return {
    threadId,
    items: incremental ? (baseLog.items as ThreadItem[]) : [],
    itemsCloned: !incremental,
    index,
    timeline: incremental ? (baseLog.timeline as TimelineEntry[]) : [],
    timelineCloned: !incremental,
    runs: incremental ? (baseLog.runs as Record<string, RunSpan>) : {},
    runsCloned: !incremental,
    subagents: incremental ? (baseLog.subagents as SubagentActivity[]) : [],
    backgroundTasks: incremental ? (baseLog.backgroundTasks as Record<string, BackgroundTaskState>) : {},
    backgroundTasksCloned: !incremental,
    toolHeartbeat: baseLog.toolHeartbeat,
    usage: baseLog.usage,
    sent: incremental ? (baseLog.sent as Record<string, readonly SentAttachment[]>) : {},
    sentCloned: !incremental,
    internalWork: incremental ? ((baseLog.internalWork ?? {}) as Record<string, readonly ChiefInternalTextItem[]>) : {},
    internalWorkCloned: !incremental,
    openRunId,
    pendingChiefMessages,
    suppressedMessages,
    botResultTaskIds,
  };
}

export function mutableItems(fold: Fold): ThreadItem[] {
  if (!fold.itemsCloned) { fold.items = [...fold.items]; fold.itemsCloned = true; }
  return fold.items;
}

export function mutableTimeline(fold: Fold): TimelineEntry[] {
  if (!fold.timelineCloned) { fold.timeline = [...fold.timeline]; fold.timelineCloned = true; }
  return fold.timeline;
}

export function mutableRuns(fold: Fold): Record<string, RunSpan> {
  if (!fold.runsCloned) { fold.runs = { ...fold.runs }; fold.runsCloned = true; }
  return fold.runs;
}

export function mutableBackgroundTasks(fold: Fold): Record<string, BackgroundTaskState> {
  if (!fold.backgroundTasksCloned) { fold.backgroundTasks = { ...fold.backgroundTasks }; fold.backgroundTasksCloned = true; }
  return fold.backgroundTasks;
}

export function mutableSent(fold: Fold): Record<string, readonly SentAttachment[]> {
  if (!fold.sentCloned) { fold.sent = { ...fold.sent }; fold.sentCloned = true; }
  return fold.sent;
}

export function mutableInternalWork(fold: Fold): Record<string, readonly ChiefInternalTextItem[]> {
  if (!fold.internalWorkCloned) { fold.internalWork = { ...fold.internalWork }; fold.internalWorkCloned = true; }
  return fold.internalWork;
}

export function removeItemByKey(fold: Fold, key: string): void {
  const at = fold.index.get(key);
  if (at === undefined) return;
  const items = mutableItems(fold);
  items.splice(at, 1);
  fold.index.delete(key);
  for (let i = at; i < items.length; i += 1) fold.index.set(items[i]!.key, i);
}

export function put(fold: Fold, item: ThreadItem): void {
  const items = mutableItems(fold);
  const at = fold.index.get(item.key);
  if (at === undefined) { fold.index.set(item.key, items.length); items.push(item); }
  else items[at] = item;
}

export function patch<K extends ThreadItem["kind"]>(
  fold: Fold,
  key: string,
  kind: K,
  update: (item: Extract<ThreadItem, { kind: K }>) => Extract<ThreadItem, { kind: K }>,
): void {
  const at = fold.index.get(key);
  if (at === undefined) return;
  const item = fold.items[at];
  if (item?.kind === kind) mutableItems(fold)[at] = update(item as Extract<ThreadItem, { kind: K }>);
}

/** High-frequency streaming deltas that never affect activity/overview event-list memos. */
export function isStreamingDelta(wire: WireThreadEvent): boolean {
  const type = wire.event.type;
  return (
    type === "TEXT_MESSAGE_CONTENT"
    || type === "REASONING_MESSAGE_CONTENT"
    || type === "TOOL_CALL_ARGS"
    || (type === "CUSTOM" && wire.event.name === "tool.output")
  );
}
