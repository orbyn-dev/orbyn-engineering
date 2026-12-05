import { useState } from "react";
import { Button } from "../../../ui/controls";
import type { RunPageStep } from "./runExport";

/** Frame `runpage-plan-long`: how many steps show before "Show all N steps". */
export const PLAN_SHOWN = 8;

const STATE: Record<RunPageStep["status"], string> = { completed: "Done", running: "Working", pending: "Waiting" };

/** The worker's own plan. The first eight steps show; a longer plan says its real count on one button that reveals the rest
 * in the same list. No plan is said so, never an example list. */
export function PlanSteps({ steps }: { steps: RunPageStep[] }) {
  const [all, setAll] = useState(false);
  const shown = all ? steps : steps.slice(0, PLAN_SHOWN);
  const done = steps.filter((one) => one.status === "completed").length;
  return (
    <div className="rp-plan" aria-label="Plan">
      <div className="rp-plan-head">
        <h4>Plan</h4>
        {steps.length > 0 ? <span className="rp-muted">{steps.length} {steps.length === 1 ? "step" : "steps"} · {done === steps.length ? "all done" : `${done} done`}</span> : null}
      </div>
      {steps.length === 0 ? (
        <p className="rp-muted">No plan was reported.</p>
      ) : (
        <ol className="rp-steps">
          {shown.map((one, at) => (
            <li key={at} className="rp-step">
              <span>{one.text}</span>
              <span className="rp-step-who">{one.engine}</span>
              <span className="rp-step-state">{STATE[one.status]}</span>
            </li>
          ))}
        </ol>
      )}
      {steps.length > PLAN_SHOWN ? (
        <div>
          <Button small aria-expanded={all} onClick={() => setAll(!all)}>{all ? "Show fewer steps" : `Show all ${steps.length} steps`}</Button>
        </div>
      ) : null}
    </div>
  );
}
