import { arrangeTimeline, type TimelineEntry } from "../../../product/timeline/timeline";
import type { MessageItem, RunSpan, ThreadItem } from "../../../product/timeline/types";
import { rowIndexes } from "../view/threadSearch";

interface Rows {
  items: readonly ThreadItem[];
  runs: Readonly<Record<string, RunSpan>>;
  active: string | null;
  hideWorking: boolean;
  entries: TimelineEntry[];
  indexes: ReturnType<typeof rowIndexes>;
}

// Only a visible assistant tail can change without affecting groups, folds,
// working timestamps, pending approvals or the search/selection key space.
function assistantTail(previous: Rows, items: readonly ThreadItem[]): MessageItem | null {
  const tail = items.at(-1);
  const old = previous.items.at(-1);
  if (items.length !== previous.items.length || old?.kind !== "message" || old.role !== "assistant" ||
    old !== previous.entries.at(-1) || tail?.kind !== "message" || tail.role !== old.role ||
    tail.key !== old.key || tail.ts !== old.ts || tail.runId !== old.runId || tail.implicitRunId !== old.implicitRunId) return null;
  for (let i = 0; i < items.length - 1; i++) if (items[i] !== previous.items[i]) return null;
  return tail;
}

// The log store keeps recent immutable item arrays across navigation. Share the
// latest projection of each array without retaining evicted logs or older deltas.
const snapshots = new WeakMap<Rows["items"], Rows>();

/** Each mounted view can also advance its own last snapshot for a streaming tail. */
export function createTranscriptRows() {
  let last: Rows | undefined;
  return (items: Rows["items"], runs: Rows["runs"], active: string | null, hideWorking: boolean): Rows => {
    const cached = snapshots.get(items);
    if (cached && cached.runs === runs && cached.active === active && cached.hideWorking === hideWorking) {
      last = cached;
      return cached;
    }
    const tail = last && last.runs === runs && last.active === active && last.hideWorking === hideWorking
      ? assistantTail(last, items)
      : null;
    if (last && tail) {
      const entries = last.entries.slice();
      entries[entries.length - 1] = tail;
      last = { ...last, items, entries };
    } else {
      const rows = arrangeTimeline(items, runs, active);
      const entries = hideWorking ? rows.filter((row) => row.kind !== "working") : rows;
      last = { items, runs, active, hideWorking, entries, indexes: rowIndexes(entries) };
    }
    snapshots.set(items, last);
    return last;
  };
}
