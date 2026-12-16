/** Safe steps preview: labels, kinds, roles and markers only — never prompt text or commands. */
import { workflowStepMeta, type WorkflowStepView } from "./workflowContract";

export function WorkflowSteps({ steps }: { steps: readonly WorkflowStepView[] }) {
  if (steps.length === 0) return <p className="crew-workflow-steps-empty">No steps were saved with this workflow.</p>;
  return (
    <ol className="crew-workflow-steps" aria-label="Workflow steps">
      {steps.map((step) => (
        <li key={step.id} className="crew-workflow-step" data-step-id={step.id}>
          <span className="crew-workflow-step-label">{step.label}</span>
          <span className="crew-workflow-step-meta">{workflowStepMeta(step)}</span>
        </li>
      ))}
    </ol>
  );
}
