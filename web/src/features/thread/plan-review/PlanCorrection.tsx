import { useState } from "react";
import type { SessionPlan } from "../../../generated/SessionPlan";
import type { SessionPlanState } from "../../../generated/SessionPlanState";
import { checkLimitProblem } from "../../../lib/planChecks";
import { Button, Field } from "../../../ui/controls";
import { Dialog } from "../../../ui/Dialog";
import { NativeSelect } from "../../../ui/native";

export interface CorrectionSource {
  text: string;
  current(): boolean;
}

export function PlanCorrection({ current, message, onClose, onReview }: {
  current: SessionPlanState;
  message: string;
  onClose(): void;
  onReview(plan: SessionPlan): void;
}) {
  const [selected, setSelected] = useState("");
  const [acceptance, setAcceptance] = useState(message);
  const { plan } = current;
  const title = "Revise plan from message";
  if (!plan?.steps.length) {
    return <Dialog title={title} onClose={onClose} className="session-plan">
      <p>{plan ? "This plan has no steps to revise." : "No plan attached"}</p>
      <p>Open Session to {plan ? "add a step" : "attach a plan"} first.</p>
    </Dialog>;
  }
  const step = plan.steps.find((item) => item.id === selected);
  const steps = plan.steps.map((item) => item === step ? { ...item, acceptance } : item);
  const problem = step ? checkLimitProblem(steps) : null;
  const changed = acceptance.trim() && acceptance.trim() !== step?.acceptance?.trim();
  return <Dialog title={title} onClose={onClose} className="session-plan" footer={<>
    <Button onClick={onClose}>Cancel</Button>
    <Button tone="primary" disabled={!step || !changed || !!problem}
      onClick={() => onReview({ ...plan, steps })}>Review revision</Button>
  </>}>
    <p className="sp-note">Current revision {current.revision}</p>
    <strong>{plan.title}</strong>
    <Field label="Plan step">
      {(props) => (
        <NativeSelect
          {...props}
          data-dialog-focus
          value={selected}
          options={[
            { value: "", label: "Choose a step", disabled: true },
            ...plan.steps.map((item, index) => ({ value: item.id, label: `${index + 1}. ${item.title}` })),
          ]}
          onChange={setSelected}
        />
      )}
    </Field>
    {step && <div className="sp-correction-current"><strong>Current acceptance check</strong><br />
      {step.acceptance?.trim() ? step.acceptance : "None"}</div>}
    <Field label="Proposed acceptance check" error={problem ?? undefined}
      hint={step && !changed ? "Enter a different, nonempty acceptance check." : undefined}>
      {(props) => <textarea {...props} rows={4} value={acceptance} autoComplete="off"
        onChange={(event) => setAcceptance(event.target.value)} />}
    </Field>
    <p className="sp-note">This replaces the selected step’s acceptance check. Future Solo turns and Crew handoffs for this step can include it. Attachments are excluded.</p>
  </Dialog>;
}
