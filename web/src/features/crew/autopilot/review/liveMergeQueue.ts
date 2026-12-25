import type { AutopilotMergeQueue } from "../../../../generated/AutopilotMergeQueue";
import type { AutopilotQueueEntry } from "../../../../generated/AutopilotQueueEntry";
import { plural } from "../../../../lib/format";
import type { MergeQueueData, MergeQueueRow, RowState } from "./model";

/**
 * The service's merge queue (`GET /api/crew/autopilot/merge-queue`) as the "Merge queue" sub-view draws it (Crew Designs v19
 * `mergequeue-main`, `mergequeue-removed`, `mergequeue-empty`). The read is what the page draws: it carries no branch, no conflict
 * risk and no per-candidate check line, so the row states the task, the position the service put it in, its state, its size and its
 * risk tier, and nothing is guessed where the read is silent.
 */

/** The row's own state, for the drawn dot and tone of the status. */
const ROW_STATE: Record<string, RowState> = { merged: "merged", merging: "running", queued: "waiting", blocked: "waiting", waiting: "waiting", rejected: "removed" };

/** What the state reads as: the frames' words for the states they draw, and the service's own word for the rest. */
const STATUS: Record<string, string> = {
  queued: "Waiting",
  blocked: "Blocked",
  waiting: "Waits for you",
  merging: "Re-checking combined",
  merged: "Merged",
  rejected: "Left the queue",
};

const count = (value: number) => (Number.isFinite(value) && value > 0 ? Math.floor(value) : 0);

/**
 * What the row says under the task. `ahead` is the service's own count of the entries before it, its `note` is the reason it is held
 * or refused, and the size and engine are the read's. The frame draws the branch, the conflict risk and the candidate's own checks
 * as well; this read carries none of the three, so none is drawn.
 */
export function detailOf(entry: AutopilotQueueEntry): string {
  const parts: string[] = [];
  if ((entry.state === "queued" || entry.state === "blocked") && count(entry.ahead) > 0) parts.push(`Waiting for ${entry.ahead}`);
  parts.push(`${plural(count(entry.files), "file", "files")}, ${plural(count(entry.lines), "line", "lines")}`);
  if (entry.engine.trim()) parts.push(entry.engine.trim());
  if (entry.note?.trim()) parts.push(entry.note.trim());
  return parts.join(" · ");
}

function formatTaskTitle(taskId: string, titles?: ReadonlyMap<string, string>): string {
  const known = titles?.get(taskId)?.trim();
  if (known) return known;
  const trimmed = taskId.trim();
  if (/^task[-_]/i.test(trimmed)) {
    const words = trimmed.replace(/^task[-_]+/i, "").replace(/[-_]+/g, " ").trim();
    if (words) return words.charAt(0).toUpperCase() + words.slice(1);
  }
  return trimmed;
}

/** One entry as the queue draws it, at the position the service sent it. */
export function rowOf(entry: AutopilotQueueEntry, n: number, titles?: ReadonlyMap<string, string>): MergeQueueRow {
  return {
    n,
    title: formatTaskTitle(entry.task_id, titles),
    detail: detailOf(entry),
    state: ROW_STATE[entry.state] ?? "waiting",
    status: STATUS[entry.state] ?? entry.state,
    tier: entry.risk,
  };
}

/** What the queue says it is, above the rows: how many candidates the service holds and how many already merged. */
function summaryOf(total: number, merged: number): string {
  const candidates = plural(count(total), "candidate", "candidates");
  return merged > 0 ? `${candidates} · ${merged} merged` : candidates;
}

export function mergeQueueOf(read: AutopilotMergeQueue, titles?: ReadonlyMap<string, string>): MergeQueueData {
  const entries = read.entries;
  const rows = entries.map((entry, index) => rowOf(entry, index + 1, titles));
  const merged = entries.filter((entry) => entry.state === "merged").length;
  return { heading: "Merge queue", summary: summaryOf(read.total, merged), rows, notes: [] };
}
