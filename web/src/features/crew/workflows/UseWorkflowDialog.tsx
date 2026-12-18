/** Start a goal plan from a saved workflow: the person's objective supplies the request in the Chief composer. */
import { useId, useState } from "react";
import { Button } from "../../../ui/controls";
import { Dialog } from "../../../ui/Dialog";
import { workflowUseInstruction, validateWorkflowObjective, WORKFLOW_COPY, type WorkflowView } from "./workflowContract";

/** W2 has no Person plan-from-workflow route: the dialog places an instruction in the Chief composer, never auto-runs. */
export function UseWorkflowDialog({ workflow, onPlace, onClose }: {
  workflow: WorkflowView;
  onPlace(objective: string): void;
  onClose(): void;
}) {
  const [objective, setObjective] = useState("");
  const [touched, setTouched] = useState(false);
  const helperId = useId();
  const previewId = useId();
  const checked = validateWorkflowObjective(objective);
  const invalid = !checked.ok;
  const preview = workflowUseInstruction(workflow, checked.ok ? checked.objective : "…");
  const submit = () => {
    setTouched(true);
    if (!checked.ok) return;
    onPlace(checked.objective);
  };
  return (
    <Dialog
      title="Use workflow"
      onClose={onClose}
      className="crew-workflow-dialog crew-workflow-use-dialog"
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button tone="primary" disabled={invalid} onClick={submit}>Put request in Chief composer</Button>
        </>
      }
    >
      <p className="crew-workflow-note">{WORKFLOW_COPY.useNote}</p>
      <p className="crew-workflow-use-target"><b>{workflow.name}</b> · {workflow.step_count} {workflow.step_count === 1 ? "step" : "steps"}</p>
      <label className="crew-workflow-field">
        <span>Objective</span>
        <input
          type="text"
          value={objective}
          placeholder="Fix the approval timeout without changing the default limit"
          aria-describedby={helperId}
          data-dialog-focus
          onChange={(event) => { setObjective(event.target.value); setTouched(true); }}
        />
      </label>
      <p id={helperId} className="crew-workflow-helper">Your objective supplies the request. One line, up to 200 characters.</p>
      {(touched || objective.length > 0) && invalid ? <p className="field-error" role="alert">{WORKFLOW_COPY.objectiveInvalid}</p> : null}
      <section className="crew-workflow-instruction-preview" aria-labelledby={previewId}>
        <h3 id={previewId}>Request placed in the Chief composer</h3>
        <p className="crew-workflow-instruction">{preview}</p>
      </section>
    </Dialog>
  );
}
