import { useLayoutEffect, useMemo, useRef, useState } from "react";
import type { SessionPlanStep } from "../../../generated/SessionPlanStep";
import { checkLimitProblem, checkProblem, checkWarnings, clearingEvidence, staleEvidence } from "../../../lib/planChecks";
import { blockedHelp, dependents, ready, validDependencies } from "../../../lib/sessionPlanSteps";
import { PlanRevisionImpact } from "../plan-review/PlanRevisionImpact";
import { PlanPrerequisites } from "../plan/PlanPrerequisites";
import { Plus, X } from "lucide-react";
import type { SessionPlan } from "../../../generated/SessionPlan";
import { Button, Field, IconButton } from "../../../ui/controls";
import { useListRemovalFocus } from "../focus/focusRestore";

const bytes = (text: string) => new TextEncoder().encode(text).length;

export function validPlan(plan: SessionPlan, previous?: SessionPlanStep[]) {
  return Boolean(plan.title.trim()) && [...plan.title].length <= 200 &&
    bytes(plan.markdown) <= 65536 && bytes(plan.constraints) <= 2048 &&
    validDependencies(plan.steps) && !checkProblem(plan.steps, previous) && plan.steps.every((step) => step.title.trim() && [...step.title].length <= 300);
}

function StepChecks({ step, number, change }: {
  step: SessionPlanStep;
  number: number;
  change(fields: Pick<SessionPlanStep, "acceptance" | "evidence">): void;
}) {
  const [open, setOpen] = useState(false);
  return <div className="sp-checks">
    <Button small aria-expanded={open} aria-label={`Check and evidence for step ${number}`} onClick={() => setOpen(!open)}>
      Check and evidence
    </Button>
    {!open && (step.acceptance?.trim() || step.evidence?.trim()) && <span className="sp-note">
      {[step.acceptance?.trim() && "Check added", step.evidence?.trim() && "Note added"].filter(Boolean).join(" · ")}
    </span>}
    {open && <div className="sp-stack" role="group" aria-label={`Check and evidence for step ${number}`}>
      <Field label="Acceptance check" hint="Shared with Solo and with Crew when you hand off this step.">
        {(props) => <textarea {...props} rows={2} value={step.acceptance ?? ""} onChange={(e) => change({ acceptance: e.target.value })} />}
      </Field>
      <Field label="Evidence note" hint="Private to this session and its draft files. A note doesn’t prove verification.">
        {(props) => <textarea {...props} rows={2} spellCheck={false} autoComplete="off" value={step.evidence ?? ""}
          onChange={(e) => change({ evidence: e.target.value })} />}
      </Field>
    </div>}
  </div>;
}

export function StepCheckText({ step, hideEvidence }: { step: SessionPlanStep; hideEvidence?: boolean }) {
  return <>
    {step.acceptance?.trim() && <div className="sp-source"><b>Acceptance check</b><br />{step.acceptance}</div>}
    {!hideEvidence && step.evidence?.trim() && <div className="sp-source"><b>Evidence note</b><br />{step.evidence}</div>}
  </>;
}

const STEP_BOTTOM_CLEARANCE_PX = 24;

function revealStepInDialog(input: HTMLElement) {
  const row = input.closest<HTMLElement>(".sp-step") ?? input;
  row.scrollIntoView?.({ block: "nearest", inline: "nearest" });
  const body = input.closest<HTMLElement>(".dialog-body");
  if (!body) return;
  const bodyRect = body.getBoundingClientRect();
  const inputRect = input.getBoundingClientRect();
  if (bodyRect.height <= 0 || inputRect.height <= 0) return;
  const bottomOverflow = inputRect.bottom + STEP_BOTTOM_CLEARANCE_PX - bodyRect.bottom;
  if (bottomOverflow > 0) body.scrollTop += bottomOverflow;
}

export function SessionPlanFields({ plan, previous, onChange }: {
  plan: SessionPlan; previous?: SessionPlanStep[]; onChange(next: SessionPlan): void;
}) {
  const warnings = checkWarnings(plan.steps, previous);
  const limit = checkLimitProblem(plan.steps);
  const addStepBtnRef = useRef<HTMLButtonElement>(null);
  const addedStepIdRef = useRef<string | null>(null);
  const stepInputRefs = useRef(new Map<string, HTMLInputElement>());
  const stepIds = useMemo(() => plan.steps.map((step) => step.id), [plan.steps]);
  const removeFocus = useListRemovalFocus(stepIds, "plan-steps", () => addStepBtnRef.current);

  useLayoutEffect(() => {
    const addedId = addedStepIdRef.current;
    if (!addedId) return;
    const input = stepInputRefs.current.get(addedId);
    if (!input) return;
    addedStepIdRef.current = null;
    input.focus({ preventScroll: true });
    revealStepInDialog(input);
  }, [plan.steps]);

  const patch = (id: string, change: Partial<Omit<SessionPlanStep, "id">>) =>
    onChange({ ...plan, steps: plan.steps.map((step) => step.id === id ? { ...step, ...change } : step) });
  return <>
    <Field label="Title" error={[...plan.title].length > 200 ? "Use up to 200 characters." : null}>
      {(props) => <input {...props} data-dialog-focus required value={plan.title} onChange={(e) => onChange({ ...plan, title: e.target.value })} />}
    </Field>
    <Field label="Markdown" error={bytes(plan.markdown) > 65536 ? "Keep the plan within 64 KiB." : null}>
      {(props) => <textarea {...props} rows={5} value={plan.markdown} onChange={(e) => onChange({ ...plan, markdown: e.target.value })} />}
    </Field>
    <Field label="Constraints" error={bytes(plan.constraints) > 2048 ? "Keep constraints within 2 KiB." : null}>
      {(props) => <textarea {...props} rows={2} value={plan.constraints} onChange={(e) => onChange({ ...plan, constraints: e.target.value })} />}
    </Field>
    {previous && <PlanRevisionImpact previous={previous} steps={plan.steps}
      onReopen={(steps) => onChange({ ...plan, steps })} />}
    <div className="sp-line"><strong>Checklist</strong>
      <Button ref={addStepBtnRef} small icon={<Plus size={14} aria-hidden />} disabled={plan.steps.length >= 100}
        onClick={() => {
          const id = crypto.randomUUID();
          addedStepIdRef.current = id;
          onChange({ ...plan, steps: [...plan.steps, { id, title: "", completed: false }] });
        }}>Add step</Button>
    </div>
    {limit && <p className="field-error" role="alert">{limit}</p>}
    {plan.steps.map((step, i) => {
      const warning = warnings.get(step.id);
      const referenced = dependents(plan.steps, step.id);
      const finished = referenced.find((s) => s.completed);
      const blocked = !step.completed && !ready(plan.steps, step);
      return <div key={step.id} ref={removeFocus.bind(step.id)}>
      <div className="sp-step">
        <input type="checkbox" aria-label={`Complete step ${i + 1}`} disabled={blocked || !!finished || (!step.completed && !!warning)} checked={step.completed} onChange={(e) => patch(step.id, { completed: e.target.checked })} />
        <input
          ref={(el) => {
            if (el) stepInputRefs.current.set(step.id, el);
            else stepInputRefs.current.delete(step.id);
          }}
          type="text"
          aria-label={`Step ${i + 1}`}
          required
          value={step.title}
          onFocus={(e) => revealStepInDialog(e.currentTarget)}
          onChange={(e) => patch(step.id, { title: e.target.value })}
        />
        <IconButton disabled={!!referenced.length} label={`Remove step ${i + 1}`} onClick={() => {
          removeFocus.arm(step.id, i);
          onChange({ ...plan, steps: plan.steps.filter((s) => s.id !== step.id) });
        }}><X size={14} /></IconButton>
      </div>
      {[...step.title].length > 300 ? <p className="field-error">Use up to 300 characters.</p> : null}
      {blocked && <p className="sp-note">{blockedHelp}</p>}
      {finished && <p className="sp-note">Reopen {finished.title || "the dependent step"} first.</p>}
      {!!referenced.length && <p className="sp-note">Remove this prerequisite from {referenced.map((s) => s.title || "Untitled step").join(", ")} before deleting this step.</p>}
      <StepChecks step={step} number={i + 1} change={(fields) => patch(step.id, fields)} />
      {warning && <p className={step.completed ? "field-error" : "sp-note"} role="status">
        Step {i + 1} · {warning === clearingEvidence ? <>
          <span>{clearingEvidence}</span> Add a fresh note to mark this step complete now.
        </> : warning === staleEvidence && !step.completed ? "Save this step as open or add a fresh evidence note before marking it complete again." : warning}
      </p>}
      {plan.steps.length > 1 && <PlanPrerequisites steps={plan.steps} index={i} onChange={(depends_on) => patch(step.id, { depends_on })} />}
    </div>;
    })}
  </>;
}
