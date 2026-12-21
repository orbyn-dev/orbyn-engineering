import type { CrewPolicyRead } from "../../../../generated/CrewPolicyRead";
import type { SessionWorker } from "../../../../generated/SessionWorker";
import { useConnectionKind } from "../../../../product/state/connection";
import { Button } from "../../../../ui/controls";
import { shortClock } from "../session/sessionFormat";
import {
  continueCopy,
  policyView,
  stopLabelOf,
  turnWindowView,
} from "../../../crew";
import "../continuity/continuity.css";
import "./todoRun.css";

function todoTurnsNote(turns: ReturnType<typeof turnWindowView>): string {
  if (!turns.known) return "Turns Unknown";
  return `${turns.label} (${turns.note})`;
}

/**
 * Pass 642 to-do dock run state: collapsed shows Policy + no-stop-reason; expanded shows the paused
 * turn-budget state, turns and Continue/Stop. Reads only the worker and policy facts.
 */
export function TodoRunStatus({
  expanded,
  name,
  worker,
  policy,
  statusLabel = "",
  active = false,
  goalActive = false,
  onContinue,
  onStop,
  stopPending = false,
  continuing = false,
}: {
  expanded: boolean;
  name: string;
  worker?: SessionWorker | null;
  policy?: CrewPolicyRead | null;
  statusLabel?: string;
  active?: boolean;
  /** True only when the goal is explicitly active; otherwise no goal-Active copy. */
  goalActive?: boolean;
  onContinue?: () => void;
  onStop?: () => void;
  stopPending?: boolean;
  continuing?: boolean;
}) {
  const offline = useConnectionKind() !== null;
  const pv = policyView(worker?.policy ?? policy ?? null);
  const stop = stopLabelOf(worker?.stop_code ?? null, { statusLabel: worker?.status_label ?? statusLabel });
  const running = active || worker?.group === "running";
  const pausedAtBudget = stop.label === "Stopped · turn budget" && !running;
  const held = stop.label === "Restart interrupted" || stop.label === "Paused for owner";
  const budget = (worker?.policy ?? policy)?.turn_budget ?? null;
  const turns = turnWindowView({ turnsUsed: worker?.turns_used ?? null, turnBudget: budget });
  const cont = continueCopy(name, budget, { goalActive, savedVersion: pv.savedVersion });
  const eligible = Boolean(worker?.worker_thread_id) && !running && worker?.group !== "settled";
  const policyText = pv.known ? pv.policyLine.replace(/^Policy: /, "") : "Unknown";
  const policyLine = (
    <p className="cng-todo-policy">
      <b>Policy:</b> {policyText}
      {pv.savedLimitChip ? <span className="cng-chip">{pv.savedLimitChip}</span> : null}
    </p>
  );

  if (!expanded) {
    return (
      <div className="cng-todo-run" data-todo-run="collapsed" data-execution-policy={pv.known ? pv.effective : "unknown"}>
        {policyLine}
        {running ? (
          <p className="cng-todo-running">No stop reason while running.</p>
        ) : pausedAtBudget ? (
          <p className="cng-todo-running"><b>Paused</b> · {stop.label}</p>
        ) : held ? (
          <p className="cng-todo-running"><b>Held reason:</b> {stop.label}</p>
        ) : null}
        <div className="cng-todo-collapsed-row">
          <span>Last activity {shortClock(worker?.last_activity_at) ?? "Unknown"}</span>
          {onStop && running ? <Button small tone="secondary" busy={stopPending} disabled={offline || stopPending} onClick={onStop}>{stopPending ? "Stopping…" : `Stop ${name}`}</Button> : null}
        </div>
      </div>
    );
  }

  return (
    <div className="cng-todo-run" data-todo-run="expanded" data-execution-policy={pv.known ? pv.effective : "unknown"} data-projection="policy-turn-budget-stop-label">
      {pausedAtBudget ? (
        <p className="cng-todo-pills">
          <span className="cng-chip cng-chip-paused">Paused</span>
          <span className="cng-chip cng-chip-stop">{stop.label}</span>
          <span className="cng-chip cng-chip-policy">{pv.chip}</span>
        </p>
      ) : null}
      {policyLine}
      {pausedAtBudget ? (
        <>
          <p className="cng-todo-turns">{todoTurnsNote(turns)}</p>
          <p className="cng-todo-note">
            {turns.known
              ? `Paused at the turn limit (${stop.label}; ${turns.turnsUsed} of ${turns.turnBudget} turns used, pauses at turn ${turns.turnBudget! + 1}); ${goalActive ? "the goal stays Active; " : ""}nothing re-runs automatically.`
              : `Paused at the turn limit (${stop.label}); ${goalActive ? "the goal stays Active; " : ""}nothing re-runs automatically.`}
          </p>
        </>
      ) : running ? (
        <p className="cng-todo-running">No stop reason while running.</p>
      ) : held ? (
        <p className="cng-todo-running"><b>Held reason:</b> {stop.label}</p>
      ) : null}
      <div className="cng-actions">
        {pausedAtBudget && onContinue && eligible ? (
          <Button small tone="primary" busy={continuing} onClick={onContinue}>{cont.label}</Button>
        ) : null}
        {onStop && (running || pausedAtBudget) ? (
          <Button small tone="secondary" busy={stopPending} disabled={offline || stopPending} onClick={onStop}>{stopPending ? "Stopping…" : `Stop ${name}`}</Button>
        ) : null}
      </div>
    </div>
  );
}
