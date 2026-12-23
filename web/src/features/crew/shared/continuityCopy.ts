// Shared, pure mapping/copy for continuous run status and stop reasons.
//
// No React, no store imports. Components read these helpers so the reviewed copy lives once.
// Policy, turns and stop codes come from the read model; a missing or unclassified value stays
// Unknown/generic and is never inferred from free text or usage totals.
import type { CrewGoal } from "../../../generated/CrewGoal";
import type { CrewGoalStatusRead } from "../../../generated/CrewGoalStatusRead";
import type { CrewPolicyRead } from "../../../generated/CrewPolicyRead";
import type { CrewStopCode } from "../../../generated/CrewStopCode";

export const STOP_RELOAD_CAVEAT =
  "after reload, a generic Stopped label is shown unless a specific stop cause was saved";
export const STOP_RELOAD_LIVE_CAVEAT =
  "shown during the live session; after reload, a generic Stopped label is shown unless a specific stop cause was saved";
export const G4_STOP_COPY =
  "Stop ended the active run; recorded changes, checks and receipts are kept.";
export const NO_SILENT_RERUN = "No silent re-run.";
export const GOAL_STAYS_ACTIVE = "The goal stays Active.";
export const CONTINUE_RESUME_COPY =
  "Resume goal clears the pause summary and wakes the lead.";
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
    .replace(/\s+/g, " ")
    .trim()
    .slice(0, max);

const validNumber = (value: unknown): value is number => typeof value === "number" && Number.isFinite(value);

export type PolicyTone = "continuous" | "unknown";

export interface PolicyView {
  known: boolean;
  effective: "continuous" | "unknown";
  effectiveLabel: "Continuous" | "Unknown";
  ceiling: number | null;
  tone: PolicyTone;
  /** Short chip: `Continuous · no turn limit` or `Policy: Unknown`. */
  chip: string;
  /** Policy line: `Policy: Continuous · no turn limit` or `Policy: Unknown`. */
  policyLine: string;
}

const POLICY_UNKNOWN_CHIP = "Policy: Unknown";

/** Project policy read -> plain policy copy. Execution is always Continuous when known. */
export function policyView(policy: CrewPolicyRead | null | undefined): PolicyView {
  if (!policy || typeof policy !== "object" || !policy.effective_policy) {
    return {
      known: false,
      effective: "unknown",
      effectiveLabel: "Unknown",
      ceiling: null,
      tone: "unknown",
      chip: POLICY_UNKNOWN_CHIP,
      policyLine: POLICY_UNKNOWN_CHIP,
    };
  }
  const ceiling = validNumber(policy.chief_wake_ceiling) && policy.chief_wake_ceiling >= 1 ? Math.round(policy.chief_wake_ceiling) : null;
  return {
    known: true,
    effective: "continuous",
    effectiveLabel: "Continuous",
    ceiling,
    tone: "continuous",
    chip: "Continuous · no turn limit",
    policyLine: "Policy: Continuous · no turn limit",
  };
}

export interface TurnCountView {
  known: boolean;
  /** `Turns N` when a reading exists; `Turns Unknown` otherwise. */
  label: string;
  turnsUsed: number | null;
}

/** Effective turn count from the launch snapshot; never inferred from SessionStats.turns. */
export function turnWindowView(input: { turnsUsed?: number | null }): TurnCountView {
  const used = validNumber(input.turnsUsed) && input.turnsUsed >= 0 ? Math.round(input.turnsUsed) : null;
  if (used === null) {
    return { known: false, label: "Turns Unknown", turnsUsed: null };
  }
  return {
    known: true,
    label: `Turns ${used}`,
    turnsUsed: used,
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

type SupportedStopCode = Exclude<CrewStopCode, "turn_budget">;

const STOP_CODE_LABELS: Record<SupportedStopCode, { label: string; tone: StopTone }> = {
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

const LEGACY_LABELS: ReadonlyMap<string, SupportedStopCode> = new Map(
  (Object.entries(STOP_CODE_LABELS) as [SupportedStopCode, { label: string }][]).map(([code, entry]) => [entry.label, code]),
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
    const entry = STOP_CODE_LABELS[code as SupportedStopCode];
    const live = code === "stopped_by_you";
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

/** Continuous runs ask before a human stop; an unknown/missing policy stops directly. */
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
  /** Goal-active session copy: resumes this task explicitly. */
  explicit: string;
  /** Direct-bot copy: resumes the same eligible session; one-shot children stay read-only. */
  direct: string;
  noSilent: string;
}

export function continueCopy(target: string, options: { goalActive?: boolean } = {}): ContinueCopy {
  const name = clean(target, 40) || "the task";
  const goalActive = options.goalActive !== false;
  const goalPhrase = goalActive ? "; the goal stays Active" : "";
  return {
    label: `Continue ${name}`,
    explicit: `Continue ${name} resumes this task explicitly${goalPhrase}.`,
    direct: `Continue ${name} resumes the same eligible session explicitly; one-shot children stay read-only.`,
    noSilent: goalActive ? `${NO_SILENT_RERUN} ${GOAL_STAYS_ACTIVE}` : NO_SILENT_RERUN,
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
