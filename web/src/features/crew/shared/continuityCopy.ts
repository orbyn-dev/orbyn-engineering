// Order 5 S2 (Pass 642): shared, pure mapping/copy for run status, stop reasons and fail-safe states.
//
// No React, no store imports. Components read these helpers so the reviewed D5 copy lives once.
// Policy, turns and stop codes come from the read model; a missing or unclassified value stays
// Unknown/generic and is never inferred from free text or usage totals.
import type { CrewGoal } from "../../../generated/CrewGoal";
import type { CrewGoalStatusRead } from "../../../generated/CrewGoalStatusRead";
import type { CrewPolicyRead } from "../../../generated/CrewPolicyRead";
import type { CrewStopCode } from "../../../generated/CrewStopCode";
import { routeHref } from "../../../product/state/route";

export const STOP_RELOAD_CAVEAT =
  "after reload, a generic Stopped label is shown unless a specific stop cause was saved";
export const STOP_RELOAD_LIVE_CAVEAT =
  "shown during the live session; after reload, a generic Stopped label is shown unless a specific stop cause was saved";
export const G4_STOP_COPY =
  "Stop ended the active run; recorded changes, checks and receipts are kept.";
export const NO_SILENT_RERUN = "No silent re-run.";
export const GOAL_STAYS_ACTIVE = "The goal stays Active.";
export const CONTINUE_RESUME_COPY =
  "Resume goal only clears the pause summary and wakes the lead; it does not reset a task’s turn window.";
export const STOP_TASK_CONFIRM_TITLE = "Stop this task?";
export const STOP_TASK_CONFIRM_BODY =
  "Stop ends the active run; recorded changes, checks and receipts are kept. Queued messages, if any, stay editable.";
export const STOP_TASK_KEEP_COPY = "Keep working";
export const STOP_TASK_STOP_COPY = "Stop task";
export const STOP_TASK_SUB_COPY =
  "Keep working is the focused/default action. Stop is always available; Escape or Cancel returns without stopping, and nothing is cancelled before you confirm.";

const clean = (value: string | null | undefined, max = 240): string =>
  Array.from(value ?? "")
    .map((char) => { const code = char.charCodeAt(0); return code < 32 || code === 127 ? " " : char; })
    .join("")
    .replace(/\s+/g, " " )
    .trim()
    .slice(0, max);

const finite = (value: unknown): value is number => typeof value === "number" && Number.isFinite(value);

export type PolicyTone = "finite" | "continuous" | "fallback" | "unknown";

export interface PolicyView {
  known: boolean;
  effective: "finite" | "continuous" | "unknown";
  effectiveLabel: "Finite" | "Continuous" | "Unknown";
  fallback: boolean;
  savedVersion: number | null;
  savedMode: string | null;
  turnBudget: number | null;
  ceiling: number | null;
  tone: PolicyTone;
  /** Short chip: `Finite · 20 turns`, `Finite fallback · 20 turns`, `Continuous · no turn limit`, `Policy: Unknown`. */
  chip: string;
  /** Policy line: `Policy: Finite · 20 turns`, `Policy: Continuous · no turn limit`, `Policy: Unknown`. */
  policyLine: string;
  /** Continuous: `saved turn limit N kept for a switch back to Finite`; Finite: `Saved turn limit N`. */
  savedLimitChip: string | null;
  fallbackAlert: { title: string; body: string; kept: string; updatesLabel: string; updatesHref: string } | null;
}

const POLICY_UNKNOWN_CHIP = "Policy: Unknown";
const UPDATES_HREF = routeHref({ name: "settings", section: "maintenance" });

/** Project policy read -> plain policy copy. Never infer from a current profile. */
export function policyView(policy: CrewPolicyRead | null | undefined): PolicyView {
  if (!policy || typeof policy !== "object" || !policy.effective_policy) {
    return {
      known: false,
      effective: "unknown",
      effectiveLabel: "Unknown",
      fallback: false,
      savedVersion: null,
      savedMode: null,
      turnBudget: null,
      ceiling: null,
      tone: "unknown",
      chip: POLICY_UNKNOWN_CHIP,
      policyLine: POLICY_UNKNOWN_CHIP,
      savedLimitChip: null,
      fallbackAlert: null,
    };
  }
  const fallback = policy.fallback === true;
  const mode = policy.effective_policy.mode === "continuous" && !fallback ? "continuous" : "finite";
  const turnBudget = finite(policy.turn_budget) && policy.turn_budget >= 1 ? Math.round(policy.turn_budget) : null;
  const ceiling = finite(policy.chief_wake_ceiling) && policy.chief_wake_ceiling >= 1 ? Math.round(policy.chief_wake_ceiling) : null;
  const saved = policy.saved_policy ?? null;
  const savedVersion = saved && finite(saved.version) ? saved.version : null;
  const savedMode = saved && typeof saved.mode === "string" ? saved.mode : null;
  const turns = turnBudget === null ? null : `${turnBudget} turns`;
  const effectiveLabel: PolicyView["effectiveLabel"] = mode === "continuous" ? "Continuous" : "Finite";
  const chip = fallback
    ? `Finite fallback · ${turns ?? "Unknown turns"}`
    : mode === "continuous"
      ? "Continuous · no turn limit"
      : `Finite · ${turns ?? "Unknown turns"}`;
  const policyLine = fallback
    ? `Policy: Finite fallback · ${turns ?? "Unknown turns"}`
    : mode === "continuous"
      ? "Policy: Continuous · no turn limit"
      : `Policy: Finite · ${turns ?? "Unknown turns"}`;
  const savedLimitChip = turnBudget === null
    ? null
    : mode === "continuous"
      ? `saved turn limit ${turnBudget} kept for a switch back to Finite`
      : `Saved turn limit ${turnBudget}`;
  const version = savedVersion === null ? "?" : String(savedVersion);
  const fallbackAlert = fallback
    ? {
        title: "Running as Finite fallback",
        body: `This build doesn’t recognize this project’s saved execution policy (version ${version}). The saved policy is kept. Update Orbyn to use it.`,
        kept: `Saved policy version ${version} is preserved; no control here rewrites it to Finite.`,
        updatesLabel: "Open app updates",
        updatesHref: UPDATES_HREF,
      }
    : null;
  return {
    known: true,
    effective: mode,
    effectiveLabel,
    fallback,
    savedVersion,
    savedMode,
    turnBudget,
    ceiling,
    tone: fallback ? "fallback" : mode,
    chip,
    policyLine,
    savedLimitChip,
    fallbackAlert,
  };
}

export interface TurnWindowView {
  known: boolean;
  /** `Turns N of M` when both readings exist; `Turns Unknown` otherwise. */
  label: string;
  /** Plain-English turn limit note: `pauses at turn M + 1`. */
  note: string | null;
  turnsUsed: number | null;
  turnBudget: number | null;
}

/** P0 turns_used is already the effective count; never add step_count again or use SessionStats.turns. */
export function turnWindowView(input: { turnsUsed?: number | null; turnBudget?: number | null }): TurnWindowView {
  const used = finite(input.turnsUsed) && input.turnsUsed >= 0 ? Math.round(input.turnsUsed) : null;
  const budget = finite(input.turnBudget) && input.turnBudget >= 1 ? Math.round(input.turnBudget) : null;
  if (used === null || budget === null) {
    return { known: false, label: "Turns Unknown", note: null, turnsUsed: used, turnBudget: budget };
  }
  return {
    known: true,
    label: `Turns ${used} of ${budget}`,
    note: `pauses at turn ${budget + 1}`,
    turnsUsed: used,
    turnBudget: budget,
  };
}

export type StopTone = "warn" | "danger" | "muted";

export interface StopLabelView {
  label: string;
  tone: StopTone;
  liveHumanStop: boolean;
  /** Non-null when the human-stop label needs the reload caveat. */
  caveat: string | null;
  code: CrewStopCode | null;
  legacy: boolean;
}

const STOP_CODE_LABELS: Record<CrewStopCode, { label: string; tone: StopTone }> = {
  turn_budget: { label: "Stopped · turn budget", tone: "warn" },
  repeated_failure: { label: "Stopped · repeated failure", tone: "warn" },
  unacknowledged_stall: { label: "Stopped · unacknowledged stall", tone: "warn" },
  write_outcome_unknown: { label: "Stopped · write outcome unknown", tone: "warn" },
  stalled: { label: "Stopped · stalled", tone: "warn" },
  stopped_by_you: { label: "Stopped · Stopped by you", tone: "warn" },
  restart_interrupted: { label: "Restart interrupted", tone: "warn" },
  paused_for_owner: { label: "Paused for owner", tone: "warn" },
  failed: { label: "Failed", tone: "danger" },
  stopped: { label: "Stopped", tone: "muted" },
  wake_ceiling_reached: { label: "Wake ceiling reached", tone: "warn" },
  no_progress_after_corrective_turn: { label: "No progress after corrective turn", tone: "warn" },
  invalid_plan: { label: "Invalid plan", tone: "warn" },
  attempt_budget_exhausted: { label: "Attempt budget exhausted", tone: "warn" },
  stale_wait: { label: "Stale wait", tone: "warn" },
  missing_wake_condition: { label: "Missing wake condition", tone: "warn" },
};

const LEGACY_LABELS: ReadonlyMap<string, CrewStopCode> = new Map(
  (Object.entries(STOP_CODE_LABELS) as [CrewStopCode, { label: string }][]).map(([code, entry]) => [entry.label, code]),
);

/**
 * Closed stop_code -> reviewed label. When the code is absent, only an exact legacy label or a reliable
 * in-session human-stop observation is used; free text is never parsed for a human stop. `liveHumanStop`
 * is true only for `stopped_by_you` or a live observation; the caveat explains the reload fallback.
 */
export function stopLabelOf(
  code: CrewStopCode | null | undefined,
  options: { liveHumanStop?: boolean; statusLabel?: string | null } = {},
): StopLabelView {
  if (code && Object.hasOwn(STOP_CODE_LABELS, code)) {
    // A live human-stop observation overrides the generic `stopped` code: P0 does not emit
    // `stopped_by_you` for direct bots, so the live client record is the only honest human signal.
    if (code === "stopped" && options.liveHumanStop === true) {
      return {
        label: STOP_CODE_LABELS.stopped_by_you.label,
        tone: "warn",
        liveHumanStop: true,
        caveat: STOP_RELOAD_LIVE_CAVEAT,
        code,
        legacy: false,
      };
    }
    const entry = STOP_CODE_LABELS[code];
    const live = code === "stopped_by_you";
    // A closed `stopped_by_you` is distinguishable on reload, so it carries no live-only caveat.
    return { label: entry.label, tone: entry.tone, liveHumanStop: live, caveat: null, code, legacy: false };
  }
  if (options.liveHumanStop === true) {
    return {
      label: STOP_CODE_LABELS.stopped_by_you.label,
      tone: "warn",
      liveHumanStop: true,
      caveat: STOP_RELOAD_LIVE_CAVEAT,
      code: null,
      legacy: false,
    };
  }
  const legacy = clean(options.statusLabel);
  if (legacy) {
    const mapped = LEGACY_LABELS.get(legacy);
    if (mapped) {
      const entry = STOP_CODE_LABELS[mapped];
      const live = mapped === "stopped_by_you";
      return { label: entry.label, tone: entry.tone, liveHumanStop: false, caveat: live ? STOP_RELOAD_CAVEAT : null, code: null, legacy: true };
    }
    if (legacy.startsWith("Failed")) {
      return { label: "Failed", tone: "danger", liveHumanStop: false, caveat: null, code: null, legacy: true };
    }
    if (legacy.startsWith("Stopped")) {
      return { label: "Stopped", tone: "muted", liveHumanStop: false, caveat: null, code: null, legacy: true };
    }
  }
  return { label: "Stopped", tone: "muted", liveHumanStop: false, caveat: null, code: null, legacy: true };
}

/** Continuous is the only policy that asks before a human stop; Finite/fallback/unknown keep direct stop. */

/** Cancelled-row stop input from P0 goal status + the in-session live observation over known bots. */
export function cancelledRunStopView(input: {
  goalStatus?: CrewGoalStatusRead | null;
  liveBotIds?: readonly string[];
}): { liveHumanStop: boolean; stopCode: "stopped_by_you" | "stopped" | null } {
  const code = input.goalStatus?.stop_code;
  return {
    liveHumanStop: (input.liveBotIds?.length ?? 0) > 0,
    stopCode: code === "stopped_by_you" ? "stopped_by_you" : code === "stopped" ? "stopped" : null,
  };
}

export function shouldConfirmStop(policy: CrewPolicyRead | null | undefined): boolean {
  return policyView(policy).tone === "continuous";
}

/** Only an in-progress/active plan item is the current step; a pending item is never promoted to it. */
export function currentStepOf(plan: readonly { text?: string | null; status?: string | null }[] | null | undefined): string {
  const active = (plan ?? []).find((item) => item.status === "in_progress" || item.status === "in-progress" || item.status === "active");
  return clean(active?.text, 200) || "Unknown";
}

export interface ContinueCopy {
  label: string;
  /** Goal-active run-limit copy: gives another N-turn window explicitly; pauses again at the budget. */
  runLimit: string;
  /** Goal-active fallback copy: no automatic replacement; saved policy stays version 2. */
  fallback: string;
  /** Goal-active session copy: starts another N-turn window explicitly. */
  explicit: string;
  /** Direct-bot copy: resumes the same eligible session; one-shot children stay read-only. */
  direct: string;
  /** To-do action copy: resets the turn counter. */
  todo: string;
  noSilent: string;
  savedLimit: string | null;
}

export function continueCopy(target: string, turnBudget: number | null, options: { goalActive?: boolean; savedVersion?: number | null } = {}): ContinueCopy {
  const name = clean(target, 40) || "the task";
  const budget = finite(turnBudget) && turnBudget >= 1 ? Math.round(turnBudget) : null;
  const window = budget === null ? "another turn window" : `another ${budget}-turn window`;
  const goalActive = options.goalActive !== false;
  const goalPhrase = goalActive ? "; the goal stays Active" : "";
  const savedPolicy = options.savedVersion != null ? `the saved policy stays version ${options.savedVersion}` : "the saved policy stays preserved";
  return {
    label: `Continue ${name}`,
    runLimit: `Continue ${name} resets this task’s turn counter and gives ${window} explicitly. If it reaches the turn limit again, it pauses for you.`,
    fallback: `Continue ${name} resets this task’s turn counter and starts ${window} explicitly${goalPhrase}; no automatic replacement attempt is started; ${savedPolicy}.`,
    explicit: `Continue ${name} resets this task’s turn counter and starts ${window} explicitly${goalPhrase}.`,
    direct: `Continue ${name} resumes the same eligible session explicitly; one-shot children stay read-only.`,
    todo: `Continue ${name} resets this task’s turn counter; explicit new window.`,
    noSilent: goalActive ? `${NO_SILENT_RERUN} ${GOAL_STAYS_ACTIVE}` : NO_SILENT_RERUN,
    savedLimit: budget === null ? null : `The saved turn limit (${budget} turns) is preserved.`,
  };
}

export interface RunLimitView {
  pauseChip: "Paused";
  stopChip: string;
  policyChip: string;
  body: string;
  noSilent: string;
  continueCopy: string;
  fallback: boolean;
  turns: TurnWindowView;
}

/** `crew-run-limit-paused` / `crew-run-policy-finite-fallback` copy from the same P0 policy + worker readings. */
export function runLimitView(input: { targetName?: string | null; turnBudget?: number | null; turnsUsed?: number | null; fallback?: boolean; savedVersion?: number | null; goalActive?: boolean }): RunLimitView {
  const budget = finite(input.turnBudget) && input.turnBudget >= 1 ? Math.round(input.turnBudget) : null;
  const target = clean(input.targetName, 40) || "Builder";
  const fallback = input.fallback === true;
  const stopChip = STOP_CODE_LABELS.turn_budget.label;
  const policyChip = fallback
    ? `Finite fallback · ${budget === null ? "Unknown turns" : `${budget} turns`}`
    : `Finite · ${budget === null ? "Unknown turns" : `${budget} turns`}`;
  const body = fallback
    ? budget === null
      ? "Paused at the turn budget while running as Finite fallback."
      : `Paused at the ${budget}-turn budget while running as Finite fallback.`
    : budget === null
      ? `${target} reached the turn budget for this task.`
      : `${target} reached the ${budget}-turn budget for this task.`;
  const goalActive = input.goalActive !== false;
  const goalSentence = goalActive ? ` ${GOAL_STAYS_ACTIVE}` : "";
  const cont = continueCopy(target, budget, { savedVersion: input.savedVersion, goalActive });
  const noSilent = fallback
    ? `Stop and Continue stay usable. ${cont.fallback}`
    : `${NO_SILENT_RERUN}${goalSentence} ${cont.savedLimit ?? ""} ${cont.runLimit}`.replace(/\s+/g, " " ).trim();
  return {
    pauseChip: "Paused",
    stopChip,
    policyChip,
    body,
    noSilent,
    continueCopy: fallback ? cont.fallback : cont.runLimit,
    fallback,
    turns: turnWindowView({ turnsUsed: input.turnsUsed, turnBudget: budget }),
  };
}

export interface GoalPauseView {
  state: string;
  /** Free-text goal summary; authoritative when present. */
  pauseReason: string | null;
  pauseCode: CrewStopCode | null;
  stopCode: CrewStopCode | null;
  /** Only from a closed P0 code; never derived from the free-text summary. */
  codeLabel: string | null;
  resumeAllowed: boolean;
  resumeCopy: string;
  stopIsHuman: boolean;
  summaryAuthoritative: boolean;
}

/** Goal state/summary + P0 goal_status: free-text summary stays authoritative; codes only when present. */
export function goalPauseView(
  goal: Pick<CrewGoal, "state" | "summary"> | null | undefined,
  goalStatus?: CrewGoalStatusRead | null,
): GoalPauseView {
  const state = clean(goalStatus?.state, 40) || clean(goal?.state, 40) || "unknown";
  const pauseCode = goalStatus?.pause_code ?? null;
  const stopCode = goalStatus?.stop_code ?? null;
  const pauseReason = clean(goal?.summary, 400) || null;
  const code = pauseCode ?? stopCode;
  const mapped = code ? stopLabelOf(code) : null;
  return {
    state,
    pauseReason,
    pauseCode,
    stopCode,
    codeLabel: mapped && mapped.code ? mapped.label : null,
    resumeAllowed: state === "paused",
    resumeCopy: CONTINUE_RESUME_COPY,
    stopIsHuman: stopCode === "stopped_by_you",
    summaryAuthoritative: pauseReason !== null,
  };
}


export function stopTaskConfirmCopy(): { title: string; body: string; keep: string; stop: string; danger: string } {
  return { title: STOP_TASK_CONFIRM_TITLE, body: STOP_TASK_CONFIRM_BODY, keep: STOP_TASK_KEEP_COPY, stop: STOP_TASK_STOP_COPY, danger: G4_STOP_COPY };
}

// Legend copy shared by Activity/Return rows, aligned with crates/orbyn-core/src/crew/policy_read.rs.
export const ACTIVITY_RUN_LEGEND_LABEL = "Stop label legend";
export const ACTIVITY_RUN_LEGEND_HEADING = "Stop labels and goal pause reasons";
export const ACTIVITY_RUN_LEGEND_INTRO =
  "Worker stop labels reflect the recorded cause when available. Stopped · Stopped by you is shown during the live session; after reload, a generic Stopped label is shown unless a specific stop cause was saved.";
export const ACTIVITY_RUN_LEGEND_GOAL =
  "Goal pause reasons show the recorded pause summary when present. A recognized cause also shows its label (Wake ceiling reached, No progress after corrective turn, Invalid plan, Attempt budget exhausted, Stale wait, or Missing wake condition), and a stall pause shows its matching stop label. Other pause reasons show only the recorded summary; no label is invented.";
export const ACTIVITY_RUN_LEGEND_ENTRIES: readonly { label: string; note: string }[] = [
  { label: "Stopped · turn budget", note: "Worker paused at the turn limit; the goal stays Active unless paused or stopped separately; Continue resets the turn counter for an explicit new turn window; no silent re-run." },
  { label: "Stopped · repeated failure", note: "Worker stopped after repeated failures; the goal stays Active unless paused or stopped separately; existing changes are kept." },
  { label: "Stopped · unacknowledged stall", note: "Worker stopped after an unacknowledged stall; no automatic retry or replacement." },
  { label: "Stopped · write outcome unknown", note: "Worker stopped with an unknown write outcome; verify the checkout before retrying; nothing is marked verified." },
  { label: "Stopped · stalled", note: "Worker stopped due to a stall when no more specific cause was recorded." },
  { label: "Restart interrupted", note: "Worker was interrupted by an app restart and automatic resume is paused; a person must resume it." },
  { label: "Failed", note: "Worker failed; recorded changes, checks and receipts are kept; no automatic retry or replacement." },
  { label: "Goal paused", note: "Shows the recorded summary when available. Resume goal clears the pause summary and wakes the lead without resetting a task’s turn counter; Stop goal is final." },
];
