import type { AutopilotReviewItem } from "../../../../generated/AutopilotReviewItem";
import type { QueueData, QueueEntry } from "./model";

const asObject = (value: unknown): Record<string, unknown> => (value !== null && typeof value === "object" && !Array.isArray(value) ? (value as Record<string, unknown>) : {});
const asList = (value: unknown): unknown[] => (Array.isArray(value) ? value : []);
const count = (value: unknown): number => (typeof value === "number" && Number.isFinite(value) && value > 0 ? Math.floor(value) : 0);
const plural = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;

export const formatWhen = (unix: number) =>
  new Date(unix * 1000).toLocaleString("en-US", { weekday: "short", day: "numeric", month: "short", hour: "2-digit", minute: "2-digit", hour12: false });

/** The proof phrases the merge's own record can state: checks, lanes and vendors, findings, what was not verified. Nothing is guessed. */
export function proofPhrases(item: Pick<AutopilotReviewItem, "proof" | "not_verified">): string[] {
  const proof = asObject(item.proof);
  const phrases: string[] = [];
  const checks = asList(proof.task_checks);
  if (checks.length > 0) {
    const passed = checks.filter((one) => asObject(one).outcome === "passed").length;
    phrases.push(`Checks ${passed} of ${checks.length}`);
  }
  const reviewers = asList(proof.reviewers).map(asObject);
  if (reviewers.length > 0) {
    const lanes = new Set(reviewers.map((one) => String(one.lane ?? "")));
    const vendors = new Set(reviewers.flatMap((one) => (typeof one.engine === "string" ? [one.engine] : [])));
    phrases.push(`Reviewed by ${plural(lanes.size, "lane", "lanes")}${vendors.size > 0 ? ` · ${plural(vendors.size, "engine", "engines")}` : ""}`);
  }
  const findings = asObject(proof.findings);
  if (Object.keys(findings).length > 0) {
    const open = count(findings.confirmed) + count(findings.unconfirmed);
    const fixed = count(findings.fixed);
    phrases.push(open + fixed === 0 ? "0 findings" : `${plural(open, "finding", "findings")} · ${fixed} fixed`);
  }
  phrases.push(`Not verified: ${item.not_verified.length}`);
  return phrases;
}

const asText = (value: string | null | undefined): string | undefined => (typeof value === "string" && value.trim() !== "" ? value.trim() : undefined);

/**
 * A merge the read says was reverted (`review-reverted`): who reverted it, why when the store holds a reason, the commit or the
 * corrective task of the revert, and the engine and model that built it. The read carries no time of the revert and no word on a
 * queued fix brief, so the card says neither.
 */
function revertedEntryOf(item: AutopilotReviewItem): QueueEntry {
  const by = item.reverted_by === "crew" || item.reverted_by === "person" ? item.reverted_by : undefined;
  const reason = asText(item.reverted_reason);
  const commit = asText(item.revert_commit);
  const who = by === "crew" ? "Crew" : by === "person" ? "you" : undefined;
  const built = [asText(item.engine), asText(item.model)].filter((part): part is string => part !== undefined);
  const footer = [
    by === "crew" ? "Reverted automatically" : by === "person" ? "Reverted by you" : "Reverted",
    ...(commit ? [`in ${commit.slice(0, 7)}`] : []),
  ].join(" ");
  return {
    id: item.task_id,
    mergeCommit: item.merge_commit,
    mergedUnix: item.merged_unix,
    tier: item.risk,
    title: item.candidate || item.task_id,
    meta: [`Merged ${formatWhen(item.merged_unix)}`, who ? `reverted by ${who}` : "reverted", ...built, item.merge_commit.slice(0, 7)].join(" · "),
    proof: item.certain_run ? ["Cause was certain"] : [],
    state: "reverted",
    footer: reason ? `${footer} · ${reason}` : footer,
    revert: { by, reason, commit, taskId: asText(item.revert_task_id) },
  };
}

/** One merge of the service's Review queue as the card draws it. The service ranks the list; the first entry is the top one. */
export function entryOf(item: AutopilotReviewItem): QueueEntry {
  if (item.review_state === "reverted") return revertedEntryOf(item);
  const overdue = item.overdue;
  const footer = item.needs_person?.trim()
    ? item.needs_person
    : overdue
      ? "The review window has passed"
      : item.due_unix
        ? `Review by ${formatWhen(item.due_unix)}`
        : "No review deadline";
  const marker =
    !item.area_modes?.length && item.promoted_areas?.length
      ? item.promoted_areas.length === 1
        ? `Promoted: ${item.promoted_areas[0]} is on Full`
        : `Promoted: ${item.promoted_areas.join(", ")} are on Full`
      : undefined;
  return {
    id: item.task_id,
    mergeCommit: item.merge_commit,
    mergedUnix: item.merged_unix,
    tier: item.risk,
    title: item.candidate || item.task_id,
    meta: `Merged ${formatWhen(item.merged_unix)} · ${plural(item.files, "file", "files")}, ${plural(item.lines, "line", "lines")} · ${item.merge_commit.slice(0, 7)}`,
    ...(marker ? { marker } : {}),
    proof: proofPhrases(item),
    state: overdue ? "overdue" : "waiting",
    footer,
    ...(overdue ? { overdueTag: "Overdue" } : {}),
  };
}

export function queueOf(items: readonly AutopilotReviewItem[]): QueueData {
  const entries = items.map(entryOf);
  const first = entries[0];
  if (first && first.state !== "reverted") first.top = true;
  // A reverted merge keeps the watch state it had; the revert is the fix, so it no longer says main is broken.
  return { entries, health: items.some((item) => item.watch === "broken" && item.review_state !== "reverted") ? "Main broke after a merge" : "" };
}
