import { useState } from "react";
import { Button } from "../../../ui/controls";
import { PLAN_STATUS_WORD, planSummary, type RunPageStep } from "./runExport";

/** Frame `runpage-plan-long`: how many steps show before "Show all N steps". */
export const PLAN_SHOWN = 8;

/** The worker's own plan. The first eight steps show; a longer plan says its real count on one button that reveals the rest
 * in the same list. No plan is said so, never an example list. */
export function PlanSteps({ steps }: { steps: RunPageStep[] }) {
  const [all, setAll] = useState(false);
  const shown = all ? steps : steps.slice(0, PLAN_SHOWN);
  return (
    <div className="rp-plan" aria-label="Plan">
      <div className="rp-plan-head">
        <h4>Plan</h4>
        {steps.length > 0 ? <span className="rp-muted">{planSummary(steps)}</span> : null}
      </div>
      {steps.length === 0 ? (
        <p className="rp-muted">No plan was reported.</p>
      ) : (
        <ol className="rp-steps">
          {shown.map((one, at) => (
            <li key={at} className="rp-step">
              <span>{one.text}</span>
              <span className="rp-step-who">{one.engine}</span>
              <span className="rp-step-state">{PLAN_STATUS_WORD[one.status]}</span>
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
