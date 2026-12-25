import type { CrewPolicyRead } from "../../../../generated/CrewPolicyRead";
import type { SessionWorker } from "../../../../generated/SessionWorker";
import { useConnectionKind } from "../../../../product/state/connection";
import { Button } from "../../../../ui/controls";
import { shortClock } from "../session/sessionFormat";
import { continueCopy, policyView, stopLabelOf } from "../../../crew";
import "../continuity/continuity.css";
import "./todoRun.css";

/**
 * To-do dock run state: collapsed shows Policy + running/held summary; expanded shows
 * stop/held state and Continue/Stop actions. Reads only the worker and policy facts.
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
  const held = stop.label === "Restart interrupted" || stop.label === "Paused for owner";
  const stoppedContinuable = !running && !held && (worker?.stop_code === "stopped" || worker?.stop_code === "stopped_by_you");
  const cont = continueCopy(name, { goalActive });
  const eligible = Boolean(worker?.worker_thread_id) && !running && worker?.group !== "settled";
  const policyText = pv.known ? pv.policyLine.replace(/^Policy: /, "") : "Unknown";
  const policyLine = (
    <p className="cng-todo-policy">
      <b>Policy:</b> {policyText}
    </p>
  );

  if (!expanded) {
    return (
      <div className="cng-todo-run" data-todo-run="collapsed" data-execution-policy={pv.known ? pv.effective : "unknown"}>
        {policyLine}
        {running ? (
          <p className="cng-todo-running">No stop reason while running.</p>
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
    <div className="cng-todo-run" data-todo-run="expanded" data-execution-policy={pv.known ? pv.effective : "unknown"} data-projection="policy-stop-label">
      {policyLine}
      {running ? (
        <p className="cng-todo-running">No stop reason while running.</p>
      ) : held ? (
        <p className="cng-todo-running"><b>Held reason:</b> {stop.label}</p>
      ) : stoppedContinuable ? (
        <p className="cng-todo-note">{cont.explicit}</p>
      ) : null}
      <div className="cng-actions">
        {stoppedContinuable && onContinue && eligible ? (
          <Button small tone="primary" busy={continuing} onClick={onContinue}>{cont.label}</Button>
        ) : null}
        {onStop && (running || stoppedContinuable) ? (
          <Button small tone="secondary" busy={stopPending} disabled={offline || stopPending} onClick={onStop}>{stopPending ? "Stopping…" : `Stop ${name}`}</Button>
        ) : null}
      </div>
    </div>
  );
}
