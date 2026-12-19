import type { CrewPolicyRead } from "../../../../../generated/CrewPolicyRead";
import { Button } from "../../../../../ui/controls";
import { formatCount, shortClock } from "../sessionFormat";
import {
  PROJECTION_CHIP,
  PROJECTION_NOTE,
  continueCopy,
  currentStepOf,
  policyView,
  stopLabelOf,
  turnWindowView,
} from "../../../../crew";
import type { WorkerRow } from "../sessionRows";
import "../../continuity/continuity.css";
import "./runDetail.css";

/**
 * Pass 642 session/worker detail additions: Policy + saved-limit/projection chips, stop label, turns,
 * Current step, Last activity, Context, Cumulative usage and Continue (eligible session only).
 * Existing stats/durable progress remain owned by WorkerProgressStats; missing readings stay Unknown.
 */
export function WorkerRunDetail({
  row,
  sessionPolicy,
  goalActive = false,
  onContinue,
  continuing = false,
}: {
  row: WorkerRow;
  sessionPolicy?: CrewPolicyRead | null;
  /** True only when the goal is explicitly active; otherwise neutral run copy (no goal claim). */
  goalActive?: boolean;
  onContinue?: () => void;
  continuing?: boolean;
}) {
  const worker = row.worker;
  const policy = worker.policy ?? sessionPolicy ?? null;
  const pv = policyView(policy);
  const statusText = (worker.status_label ?? "").trim();
  // A generic fallback label is not evidence of a stop: only a closed code or an exact legacy stop/fail
  // label counts, so running/waiting/attention workers never show a stop row or Continue.
  const observedStop = worker.stop_code != null || /^(Stopped|Failed|Restart interrupted|Paused for owner)\b/.test(statusText);
  const stop = stopLabelOf(worker.stop_code, { statusLabel: statusText });
  const running = row.group === "running";
  const pausedAtBudget = observedStop && stop.label === "Stopped · turn budget" && !running;
  const held = observedStop && (stop.label === "Restart interrupted" || stop.label === "Paused for owner");
  const stopped = observedStop && stoppedLabel(stop.label) && !held && !running;
  const budget = policy?.turn_budget ?? null;
  const turns = turnWindowView({ turnsUsed: worker.turns_used, turnBudget: budget });
  const budgetKnown = turns.turnBudget;
  const name = row.name;
  const cont = continueCopy(name, budgetKnown, { goalActive, savedVersion: pv.savedVersion });
  const continueEligible = Boolean(worker.worker_thread_id) && row.group !== "settled";
  // Design shows Continue only for paused-at-budget / stopped-by-you / generic stopped rows; Failed and
  // E1/E2 exhausted/stalled rows stay explicit-stop only (no Continue).
  const continueAllowed = observedStop && (pausedAtBudget || stop.label === "Stopped" || stop.label === "Stopped · Stopped by you");
  const lastActivity = shortClock(row.lastActivityAt ?? row.lastKnownAt) ?? "Unknown";
  const context = row.contextPercent !== null ? row.contextPercent + "%" : "Unknown";
  const cumulative = row.tokens !== null ? formatCount(row.tokens) + " tokens" : "Unknown";
  const fallback = pv.fallback;
  const state = pausedAtBudget ? "paused-turn-budget" : held ? "held-reason" : stopped ? "stopped" : running ? "running" : "unknown";
  const stopNote = pausedAtBudget || held || stopped;
  return (
    <div
      className="cng-session-run"
      data-session-run={state}
      data-execution-policy={pv.known ? (fallback ? "finite-fallback" : pv.effective) : "unknown"}
      data-stop-label={worker.stop_code ?? undefined}
      data-projection="policy-turn-budget-stop-label"
    >
      <p className="cng-session-policy">
        <b>Policy:</b> {pv.known ? pv.policyLine.replace(/^Policy: /, "") : "Unknown"}
        {pv.savedLimitChip ? <span className="cng-chip">{pv.savedLimitChip}</span> : null}
        <span className="cng-chip">{PROJECTION_CHIP}</span>
      </p>
      {pausedAtBudget ? (
        <p className="cng-session-pills">
          <span className="cng-chip cng-chip-paused">Paused</span>
          <span className="cng-chip cng-chip-stop">{stop.label}</span>
          <span className="cng-chip cng-chip-policy">{pv.chip}</span>
        </p>
      ) : null}
      {held ? <p className="cng-session-held"><b>Held reason:</b> {stop.label}</p> : null}
      {stopNote || worker.stop_code === "restart_interrupted" ? (
        <p className="cng-session-stop">
          <b>Stop label:</b> {stop.label}
          {turns.known ? <small> · {turns.label} {turns.note}</small> : null}
          {stop.caveat ? <small> ({stop.caveat})</small> : null}
        </p>
      ) : running && !stopNote ? (
        <p className="cng-session-running">No stop reason is recorded while running.</p>
      ) : null}
      {turns.known && !stopNote ? <p className="cng-session-turns"><b>Turns:</b> {turns.label} <small>{turns.note}</small></p> : null}
      <p className="cng-session-step"><b>Current step:</b> {currentStepOf(row.plan)}</p>
      <p className="cng-session-readings">
        Last activity {lastActivity} · Context {context} · Cumulative usage {cumulative}
        <small>Worker-session readings; never parent or attempt totals. This is never the cost of one attempt.</small>
      </p>
      {continueAllowed ? (
        <>
          <p className="cng-session-note">
            No automatic replacement attempt is started.
            {" "}
            {fallback ? cont.fallback : cont.explicit}
          </p>
          <div className="cng-actions">
            {onContinue && continueEligible ? (
              <Button small tone="primary" busy={continuing} onClick={onContinue}>{cont.label}</Button>
            ) : null}
          </div>
        </>
      ) : null}
      {fallback || pausedAtBudget || held ? <p className="cng-session-projection">{PROJECTION_NOTE}</p> : null}
    </div>
  );
}

function stoppedLabel(label: string): boolean {
  return label === "Stopped" || label === "Failed" || label.startsWith("Stopped · ") || label === "Restart interrupted" || label === "Paused for owner";
}
