import { markdownText } from "../../../lib/markdown";
import { formatHandoffSummary } from "../../../product/timeline/handoff";
import type { ThreadItem } from "../../../product/timeline/types";
import { callFindText } from "../tools/toolCalls";
import type { TimelineEntry } from "../../../product/timeline/timeline";

/**
 * Text a person can find in one item, taken from the log rather than from what is mounted, and
 * shaped like what the row shows: Markdown is read as rendered, and a tool card contributes its
 * command and output. Button labels (file paths in a diff summary among them), timestamps and
 * "Exit code" lines are not counted, and find skips them in the page too, so a count and a
 * highlight always speak of the same text.
 */
function itemText(item: ThreadItem): string {
  switch (item.kind) {
    case "message":
      return item.role === "user" ? item.text : markdownText(item.text);
    case "reasoning":
    case "notice":
      return item.text;
    case "tool":
      // Exactly the card's body, kind by kind: the strings its block renders as text. The row's
      // label sits inside a button, which find skips, and so do a block's header and footer.
      return callFindText(item).join("\n");
    case "approval":
      return item.approval.summary;
    case "plan":
      return item.steps.map((step) => step.text).join("\n");
    case "diff":
      // The file paths are button labels behind a toggle, and find skips button text, so they
      // are not counted either.
      return "";
    case "bot_result":
      return [item.botName, item.taskId, item.error ?? "", item.summary ? markdownText(item.summary) : ""]
        .filter(Boolean)
        .join("\n");
    case "context_handoff":
      return formatHandoffSummary(item);
    default:
      return "";
  }
}

const cache = new WeakMap<TimelineEntry, string>();

/** Everything an entry shows or holds behind a fold, lower-cased for matching. */
export function entryText(entry: TimelineEntry): string {
  const known = cache.get(entry);
  if (known !== undefined) return known;
  let text: string;
  switch (entry.kind) {
    case "work":
      text = entry.items.map(itemText).join("\n");
      break;
    case "fold":
      text = entry.entries.map(entryText).join("\n");
      break;
    case "working":
      text = "";
      break;
    default:
      text = itemText(entry);
  }
  const lower = text.toLowerCase();
  cache.set(entry, lower);
  return lower;
}

export interface FindMatch {
  /** Row that holds the match. */
  index: number;
  /** Which occurrence inside that row, counted from zero. */
  nth: number;
}

/** Every occurrence of `needle` in order, over all rows, mounted or not. */
export function findMatches(entries: readonly TimelineEntry[], needle: string): FindMatch[] {
  if (!needle) return [];
  const lower = needle.toLowerCase();
  const found: FindMatch[] = [];
  entries.forEach((entry, index) => {
    const text = entryText(entry);
    let nth = 0;
    for (let at = text.indexOf(lower); at >= 0; at = text.indexOf(lower, at + lower.length)) {
      found.push({ index, nth });
      nth += 1;
    }
  });
  return found;
}

interface RowIndexes {
  indexByKey: Map<string, number>;
  entryKeys: string[];
  rowOfItem: Map<string, number>;
}

const indexes = new WeakMap<readonly TimelineEntry[], RowIndexes>();

/** Top-level keys anchor scrolling. Search and the minimap also need nested keys. */
export function rowIndexes(entries: readonly TimelineEntry[]): RowIndexes {
  const cached = indexes.get(entries);
  if (cached) return cached;
  const indexByKey = new Map<string, number>();
  const entryKeys: string[] = [];
  let nested: Map<string, number> | undefined;
  const visit = (rows: Map<string, number>, entry: TimelineEntry, index: number) => {
    rows.set(entry.key, index);
    if (entry.kind === "fold") for (const inner of entry.entries) visit(rows, inner, index);
    else if (entry.kind === "work") for (const item of entry.items) rows.set(item.key, index);
  };
  entries.forEach((entry, index) => {
    indexByKey.set(entry.key, index);
    entryKeys.push(entry.key);
    if (!nested && (entry.kind === "fold" || entry.kind === "work")) nested = new Map(indexByKey);
    if (nested) visit(nested, entry, index);
  });
  const result = { indexByKey, entryKeys, rowOfItem: nested ?? indexByKey };
  indexes.set(entries, result);
  return result;
}

export function rowOfItems(entries: readonly TimelineEntry[]): Map<string, number> {
  return rowIndexes(entries).rowOfItem;
}

/** The first row that holds an item the test accepts, or -1. */
export function rowWhere(entries: readonly TimelineEntry[], accept: (item: ThreadItem) => boolean): number {
  const holds = (entry: TimelineEntry): boolean => {
    if (entry.kind === "fold") return entry.entries.some(holds);
    if (entry.kind === "work") return entry.items.some(accept);
    if (entry.kind === "working") return false;
    return accept(entry);
  };
  return entries.findIndex(holds);
}
