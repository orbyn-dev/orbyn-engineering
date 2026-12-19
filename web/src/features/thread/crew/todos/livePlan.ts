import type { PlanStep, ThreadItem } from "../../../../product/timeline/types";

const COMPLETED_STATUSES = new Set(["completed", "complete", "done"]);

function completed(status: string | null): boolean {
  return status !== null && COMPLETED_STATUSES.has(status.trim().toLowerCase());
}

/**
 * The latest provider plan snapshot in a loaded thread log, in source order.
 * A completed snapshot belongs to the turn that produced it: once the next turn's
 * user message arrives, the old list clears instead of lingering above the composer.
 */
export function latestLivePlan(items: readonly ThreadItem[] | undefined): PlanStep[] {
  if (!items || items.length === 0) return [];
  let at = -1;
  for (let index = items.length - 1; index >= 0; index -= 1) {
    if (items[index]?.kind === "plan") {
      at = index;
      break;
    }
  }
  if (at < 0) return [];
  const item = items[at];
  if (!item || item.kind !== "plan" || item.steps.length === 0) return [];
  if (item.steps.every((step) => completed(step.status))) {
    const nextTurn = items.slice(at + 1).some(
      (entry) => entry.kind === "message" && entry.role === "user",
    );
    if (nextTurn) return [];
  }
  return item.steps;
}
