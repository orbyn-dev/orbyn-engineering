import type { AutopilotMergeQueue } from "../../../../generated/AutopilotMergeQueue";
import type { AutopilotQueueEntry } from "../../../../generated/AutopilotQueueEntry";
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

const plural = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;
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

/** One entry as the queue draws it, at the position the service sent it. */
export function rowOf(entry: AutopilotQueueEntry, n: number): MergeQueueRow {
  return { n, title: entry.task_id, detail: detailOf(entry), state: ROW_STATE[entry.state] ?? "waiting", status: STATUS[entry.state] ?? entry.state, tier: entry.risk };
}

/** What the queue says it is, above the rows: how many candidates the service holds and how many already merged. */
function summaryOf(total: number, merged: number): string {
  const candidates = plural(count(total), "candidate", "candidates");
  return merged > 0 ? `${candidates} · ${merged} merged` : candidates;
}

/**
 * The two notes beside the list: the queue's order, and that the merge is decided by the checks and not by a model. Both are the
 * `mergequeue-main` frame's own words, drawn as the frame draws them.
 */
const NOTES: MergeQueueData["notes"] = [
  {
    heading: "How the queue works",
    items: [
      "Verified work joins the queue in order.",
      "Each candidate is merged onto the branch tip in a scratch checkout, one at a time, and its required checks run again on that combined state before main moves.",
      "If the combined checks fail, the candidate leaves the queue with its reason and goes back to Build.",
    ],
  },
  { heading: "Merging is code", text: "The queue does not merge on a model’s say-so. It merges when the required checks pass on the combined state, and not otherwise." },
];

export function mergeQueueOf(read: AutopilotMergeQueue): MergeQueueData {
  const entries = read.entries;
  const rows = entries.map((entry, index) => rowOf(entry, index + 1));
  const merged = entries.filter((entry) => entry.state === "merged").length;
  return { heading: "Merge queue", summary: summaryOf(read.total, merged), rows, notes: NOTES };
}
