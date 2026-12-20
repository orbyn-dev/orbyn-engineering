/** Save the Chief's current plan as a reusable workflow — a request placed in the Chief composer, never a fake POST. */
import { useId, useState } from "react";
import type { SessionPlan } from "../../../generated/SessionPlan";
import { useAsync } from "../../../lib/useAsync";
import { Button } from "../../../ui/controls";
import { Dialog } from "../../../ui/Dialog";
import { readWorkflows } from "./workflowApi";
import { validateWorkflowName, WORKFLOW_COPY } from "./workflowContract";

export interface SaveWorkflowRequest { name: string; includePrompts: boolean; }

/** W2 has no Person save route: the dialog only collects the request and hands it to the Chief composer. */
export function SaveWorkflowDialog({ projectId, plan, showingLiveSteps = false, onRequest, onClose }: {
  projectId: string;
  plan: SessionPlan;
  showingLiveSteps?: boolean;
  onRequest(request: SaveWorkflowRequest): void;
  onClose(): void;
}) {
  const [name, setName] = useState("");
  const [includePrompts, setIncludePrompts] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const helperId = useId();
  const stepHeadingId = useId();
  const includeId = useId();
  // Only used for honest prechecks (duplicate/cap); if the read fails, Chief still validates on save.
  const existing = useAsync("crew-workflows:" + projectId, (signal) => readWorkflows(projectId, signal));
  const checking = existing.status === "loading";
  const names = existing.status === "ready" ? existing.data.workflows.map((workflow) => workflow.name) : [];
  const precheckUnavailable = existing.status === "error";
  const submit = () => {
    const checked = validateWorkflowName(name, names);
    if (!checked.ok) { setError(checked.error); return; }
    onRequest({ name: checked.name, includePrompts });
  };
  return (
    <Dialog
      title={showingLiveSteps ? "Save attached plan as workflow" : "Save as workflow"}
      onClose={onClose}
      className="crew-workflow-dialog crew-workflow-save-dialog"
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button tone="primary" disabled={checking} onClick={submit}>Ask Chief to save</Button>
        </>
      }
    >
      <p className="crew-workflow-note">{WORKFLOW_COPY.saveNote}</p>
      <label className="crew-workflow-field">
        <span>Workflow name</span>
        <input
          type="text"
          value={name}
          placeholder={WORKFLOW_COPY.placeholder}
          aria-describedby={helperId}
          data-dialog-focus
          onChange={(event) => { setName(event.target.value); setError(null); }}
        />
      </label>
      <p id={helperId} className="crew-workflow-helper">1–80 characters on one line.</p>
      <div className="crew-workflow-check">
        <input
          id={includeId}
          type="checkbox"
          aria-label="Include step prompts"
          checked={includePrompts}
          onChange={(event) => setIncludePrompts(event.target.checked)}
        />
        <label htmlFor={includeId}>Include step prompts</label>
      </div>
      <p className="crew-workflow-helper">Keeps each step's prompt template, with {"{objective}"} for the goal's objective; off saves steps without prompts.</p>
      {precheckUnavailable ? (
        <p className="crew-workflow-notice" role="status">Couldn&apos;t check saved workflows; Chief will validate the name when it saves.</p>
      ) : null}
      <section className="crew-workflow-plan-preview" aria-labelledby={stepHeadingId}>
        <h3 id={stepHeadingId}>{showingLiveSteps ? "Steps from the attached plan" : "Steps from this plan"}</h3>
        <ol className="crew-workflow-plan-steps">
          {plan.steps.map((step) => <li key={step.id}>{step.title}</li>)}
        </ol>
        <p className="crew-workflow-helper">Chief assigns each saved step's kind and role from this plan.</p>
      </section>
      {error ? <p className="field-error" role="alert">{error}</p> : null}
    </Dialog>
  );
}
