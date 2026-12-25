// The Needs you inbox's row. Every source (held commands, stops, the Review queue, background runs) maps to one
// `NeedsItem`; the screens draw nothing else. A field a source does not state is null, never a guess.
import type { StepWatch } from "../../../generated/StepWatch";
import type { Risk } from "../autopilot/approvals/model";
import type { NeedsYouKind } from "../../../generated/NeedsYouKind";

/** The kinds the designs name, in the order their filters are drawn. The kinds with a route behind them are in LIVE_KINDS. */
export const NEEDS_KINDS = ["autonomy", "approval", "denied", "questions", "merge", "review", "main", "conflict", "stopped", "could_not_start", "could_not_stop", "background", "repair", "manual_check", "terminal_attention"] as const;
export type NeedsKind = (typeof NEEDS_KINDS)[number];

/** The kinds `assemble.ts` builds from a route today. The rest are drawn by the frames only. */
export const LIVE_KINDS = ["autonomy", "approval", "denied", "stopped", "could_not_start", "could_not_stop", "merge", "main", "background", "repair"] as const satisfies readonly NeedsKind[];

/** A filter chip's word, from the designs: Approvals, Denied, Questions, Main, Conflicts, Reviews, Autonomy. */
export const KIND_FILTER: Record<NeedsKind, string> = {
  autonomy: "Autonomy",
  approval: "Approvals",
  denied: "Denied",
  questions: "Questions",
  merge: "Merges",
  review: "Reviews",
  main: "Main",
  conflict: "Conflicts",
  stopped: "Stops",
  could_not_start: "Could not start",
  could_not_stop: "Could not stop",
  background: "Background",
  repair: "Repairs",
  // Never drawn: a manual check has no chip of its own (`NO_CHIP`).
  manual_check: "Manual check",
  // Never drawn either: a waiting terminal has no chip of its own (`NO_CHIP`).
  terminal_attention: "Terminal",
};

/** The word before a narrow card's risk: "Approval · High · hard to undo". */
export const KIND_ONE: Record<NeedsKind, string> = {
  autonomy: "Autonomy",
  approval: "Approval",
  denied: "Denied",
  questions: "Questions",
  merge: "Merge",
  review: "Review",
  main: "Main",
  conflict: "Conflict",
  stopped: "Stopped",
  could_not_start: "Could not start",
  could_not_stop: "Could not stop",
  background: "Background",
  repair: "Repair",
  manual_check: "Manual check",
  terminal_attention: "Terminal",
};

/** Kinds that count under Needs you only and have no filter chip of their own. */
export const NO_CHIP: ReadonlySet<NeedsKind> = new Set(["manual_check", "terminal_attention"]);

/** An answer an item offers. `key` names what the screen's owner does; none is a merge, a revert or an approval of its own. */
export interface NeedsAction {
  key: "approve" | "deny" | "dismiss" | "sign-in" | "open" | "decide" | "open-both" | "answer" | "rerun" | "review" | "override" | "later" | "open-review" | "open-merge" | "open-check" | "open-thread" | "open-terminal" | "retry" | "stop-again";
  label: string;
  primary?: boolean;
}

export interface NeedsItem {
  stepWatch?: StepWatch;
  /** Stable across reads: `<source>:<id>`. */
  id: string;
  kind: NeedsKind;
  title: string;
  /** The risk when the source states it. Only a review item draws its chips (v37); the break on main keeps its risk for the ranking alone. */
  risk: Risk | null;
  /** Reversibility is stated by no route: only the frames carry it. */
  undo: "easy" | "hard" | null;
  /** Who asked and what it is, after the tags: "claude · approval". */
  from: string;
  /** What waiting costs, in the designs' sentence for the kind; null when no source says. */
  cost: string | null;
  /** Milliseconds since the epoch when it began waiting; null when the source does not say. */
  since: number | null;
  /** Past its review time. With High risk, the only reason a risk chip is amber. */
  overdue?: boolean;
  /** A short line under the cost: what an action does, when the screen must say so ("Dismiss hides this stop on this device."). */
  hint?: string;
  actions: NeedsAction[];
  /** The crew's name, for the narrow card's second line. */
  engine?: string;
  /** The source's own id the screen's handlers act on (a held command's id, a task id, a crew id). */
  ref: string;
  /** The service's own kind for an item built from the shared needs-you read; the dismissal route addresses it by this. */
  serviceKind?: NeedsYouKind;
  /** The service's own id for an item built from the shared needs-you read. */
  serviceId?: string;
  /** The service's raw RFC 3339 `since` timestamp for optimistic-concurrency checks on dismiss. */
  serviceSince?: string;
  /** The service's deterministic version token for optimistic-concurrency checks on dismiss. */
  serviceVersion?: string;
  /** Whether the shared read marks the item dismissible: only such a row sends `POST /api/crew/needs-you/dismiss`. */
  dismissible?: boolean;
  /** The lead thread a question was asked in, when the source names one: Open thread goes there. */
  thread?: string;
  /** The project the item belongs to, when the source names one (a watch row opens its page on that project). */
  project?: string;
  projectName?: string;
  /** The `crew_messages.id` of an open `crew_ask` question: when set on a `questions` row, the Inbox renders an inline reply form. */
  questionId?: string;
  /** The asking worker's scrubbed role or member label, when the source names one. */
  workerRole?: string;
  /** True when the refusal is low disk (`disk_low`), styling the row/card amber. */
  lowDisk?: boolean;
  /** Settings › Maintenance link (`#/settings/maintenance`) offered on a low-disk row. */
  cleanupHref?: string;
}

/** The inbox as a filter and a list. */
export interface NeedsView {
  items: NeedsItem[];
  /** Filter chips in the designs' order, with the count of each present kind. */
  filters: { kind: NeedsKind; label: string; count: number }[];
}
