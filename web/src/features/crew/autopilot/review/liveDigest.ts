import type { AutopilotAreaChanged } from "../../../../generated/AutopilotAreaChanged";
import type { AutopilotDigest } from "../../../../generated/AutopilotDigest";
import type { AutopilotDigestMerge } from "../../../../generated/AutopilotDigestMerge";
import type { AutopilotReviewItem } from "../../../../generated/AutopilotReviewItem";
import type { DigestData, DigestGroup } from "./model";

/**
 * The service's digest (`GET /api/crew/autopilot/digest?hours=`) as the "Digest" sub-view draws it (Crew Designs v19 `digest-daily`
 * and `digest-empty`). What merged and what was reverted come from that read. What waits for review comes from the merge record too,
 * which counts it, but the queue's own read carries the items, so the rows of that group are the queue's (`AutopilotReviewItem`), as
 * the frame draws them. The frame's agent-time line and a revert's own time are not in either read, so neither is drawn.
 */

/** The most rows a group draws: the count beside the group is the read's own total, as the frame's 9-of-3 does. */
const ROWS = 5;

const plural = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;
const count = (value: number) => (Number.isFinite(value) && value > 0 ? Math.floor(value) : 0);

const clock = (unix: number) => new Date(unix * 1000).toLocaleTimeString("en-US", { hour: "2-digit", minute: "2-digit", hour12: false });
/** The day the digest covers, in the frame's own form: "Sat 7 Nov 2026". */
const day = (unix: number) => {
  const at = new Date(unix * 1000);
  const weekday = at.toLocaleDateString("en-US", { weekday: "short" });
  const month = at.toLocaleDateString("en-US", { month: "short" });
  return `${weekday} ${at.getDate()} ${month} ${at.getFullYear()}`;
};

/** The risk words the merged group counts, in the frames' order. */
const TIERS = [
  ["high", "High"],
  ["medium", "Medium"],
  ["low", "Low"],
] as const;

/** "1 High · 5 Medium · 3 Low" from the merges themselves; a tier with none is left out rather than drawn as a zero. */
function riskWords(merges: readonly AutopilotDigestMerge[]): string {
  return TIERS.map(([tier, word]) => {
    const n = merges.filter((merge) => merge.risk === tier).length;
    return n > 0 ? `${n} ${word}` : "";
  })
    .filter(Boolean)
    .join(" · ");
}

function mergedGroup(read: AutopilotDigest): DigestGroup {
  const rows = read.merged.slice(0, ROWS).map((merge) => ({ tier: merge.risk, title: merge.task_id, at: clock(merge.merged_unix) }));
  return { count: count(read.merged_count), heading: "Merged", summary: riskWords(read.merged), rows };
}

/**
 * The queue's items, oldest deadline first as the queue sends them. The queue's read carries the branch, so the row is named as the
 * queue names it, and it says when the review is due; it carries no task name either.
 */
function waitingGroup(read: AutopilotDigest, waiting: readonly AutopilotReviewItem[]): DigestGroup {
  const rows = waiting.slice(0, ROWS).map((item) => ({
    tier: item.risk,
    title: item.candidate || item.task_id,
    at: item.overdue ? "overdue" : item.due_unix ? clock(item.due_unix) : "",
  }));
  const parts: string[] = [];
  if (count(read.overdue) > 0) parts.push(`${read.overdue} overdue`);
  return {
    count: count(read.waiting_review),
    heading: "Waiting for your review",
    ...(parts.length > 0 ? { summary: parts.join(" · ") } : {}),
    rows,
  };
}

function revertedGroup(read: AutopilotDigest): DigestGroup {
  // A reverted merge's own revert time is not in the read, so the row carries no time rather than the merge's.
  const rows = read.reverted.slice(0, ROWS).map((merge) => ({ tier: merge.risk, title: merge.task_id, at: "" }));
  return { count: count(read.reverted_count), heading: "Reverted", rows };
}

/** One area's mode change, in the words of what moved it: the circuit breaker lowers, a person pins or clears. */
export function areaChangeLine(change: AutopilotAreaChanged): string {
  const from = change.from_mode ?? "its mode";
  const to = change.to_mode ?? "its mode";
  if (change.kind === "override_set") return `${change.area}: a person set ${to}`;
  if (change.kind === "override_cleared") return `${change.area}: a person’s override cleared, ${to}`;
  if (change.kind === "restored") return `${change.area}: ${from} → ${to}, restored after its record recovered`;
  return `${change.area}: ${from} → ${to}, lowered by the circuit breaker`;
}

/** What else the window held, one fact per line, and no fact the read does not state. */
function alsoOf(read: AutopilotDigest): DigestData["also"] {
  const rows: string[] = (read.areas_changed ?? []).slice(0, ROWS).map(areaChangeLine);
  if (count(read.denied) > 0) rows.push(`${plural(count(read.denied), "request", "requests")} that needed a person ${read.denied === 1 ? "was" : "were"} denied`);
  if (count(read.tripwires) > 0) rows.push(`${plural(count(read.tripwires), "trip wire", "trip wires")} fired`);
  if (count(read.still_open) > 0) rows.push(`${plural(count(read.still_open), "thing", "things")} ${read.still_open === 1 ? "still waits" : "still wait"} for you`);
  return rows.length > 0 ? { heading: "Also today", rows } : undefined;
}

/** The day with nothing in it still says so: the frame draws it rather than a blank page (`digest-empty`). */
function quietOf(read: AutopilotDigest): NonNullable<DigestData["quiet"]> {
  const waiting = count(read.waiting_review);
  return {
    heading: "Nothing merged today",
    text: waiting > 0 ? `${plural(waiting, "change is", "changes are")} still waiting for your review.` : "Nothing merged in this window, and nothing is waiting for your review.",
    action: "Open the Review queue",
  };
}

/**
 * The digest page. `waiting` is the queue's own read, drawn for the middle group's rows; when it is absent (still loading, or the
 * queue could not be read) the group keeps the count the digest states and draws no rows rather than inventing any.
 */
export function digestOf(read: AutopilotDigest, waiting: readonly AutopilotReviewItem[] = []): DigestData {
  const date = day(read.until_unix);
  if (read.quiet) return { date, groups: [], quiet: quietOf(read) };
  const groups: DigestGroup[] = [];
  if (count(read.merged_count) > 0) groups.push(mergedGroup(read));
  if (count(read.waiting_review) > 0) groups.push(waitingGroup(read, waiting));
  if (count(read.reverted_count) > 0) groups.push(revertedGroup(read));
  const also = alsoOf(read);
  if (groups.length === 0 && also === undefined) return { date, groups, quiet: quietOf(read) };
  return { date, groups, ...(also ? { also } : {}) };
}
