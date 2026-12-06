import { KIND_FILTER, NEEDS_KINDS, NO_CHIP, type NeedsItem, type NeedsKind, type NeedsView } from "./model";
import type { Risk } from "../autopilot/approvals/model";

const RISK_RANK: Record<Risk, number> = { high: 0, medium: 1, low: 2 };

/** The kinds that ask nothing of the person (needsyou-demoted: a demotion blocks nothing), ranked below every waiting item. */
const BLOCKS_NOTHING: ReadonlySet<NeedsKind> = new Set(["autonomy"]);

/**
 * The inbox's order: risk first, for the items whose source states one; then, within one risk tier, the kinds that block
 * nothing (a demotion) below the kinds that wait on the person (needsyou-demoted); then the oldest first (docs/crew.md), an
 * unknown time last, then the id so a tie never moves. Reversibility and the cost of waiting are ranked by no source today.
 */
export function rank(items: NeedsItem[]): NeedsItem[] {
  return [...items].sort((a, b) => {
    const risk = (a.risk ? RISK_RANK[a.risk] : 3) - (b.risk ? RISK_RANK[b.risk] : 3);
    if (risk) return risk;
    const waiting = Number(BLOCKS_NOTHING.has(a.kind)) - Number(BLOCKS_NOTHING.has(b.kind));
    if (waiting) return waiting;
    if (a.since !== b.since) return (a.since ?? Number.POSITIVE_INFINITY) - (b.since ?? Number.POSITIVE_INFINITY);
    return a.id.localeCompare(b.id);
  });
}

/** The filter chips: one for each kind that has an item, in the designs' order. */
export function viewOf(items: NeedsItem[]): NeedsView {
  const filters = NEEDS_KINDS.filter((kind) => !NO_CHIP.has(kind)).flatMap((kind) => {
    const count = items.filter((item) => item.kind === kind).length;
    return count ? [{ kind, label: KIND_FILTER[kind], count }] : [];
  });
  return { items, filters };
}

export const only = (items: NeedsItem[], kind: NeedsKind | "all") => (kind === "all" ? items : items.filter((item) => item.kind === kind));
