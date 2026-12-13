import { blockedHelp, dependents, ready, validDependencies } from "../../lib/sessionPlanSteps";
import { PlanPrerequisites } from "./PlanPrerequisites";
import { Plus, X } from "lucide-react";
import type { SessionPlan } from "../../generated/SessionPlan";
import { Button, Field, IconButton } from "../../ui/controls";

const bytes = (text: string) => new TextEncoder().encode(text).length;

export function validPlan(plan: SessionPlan) {
  return Boolean(plan.title.trim()) && [...plan.title].length <= 200 &&
    bytes(plan.markdown) <= 65536 && bytes(plan.constraints) <= 2048 &&
    validDependencies(plan.steps) && plan.steps.every((step) => step.title.trim() && [...step.title].length <= 300);
}

export function SessionPlanFields({ plan, onChange }: { plan: SessionPlan; onChange(next: SessionPlan): void }) {
  const patch = (id: string, change: { title?: string; completed?: boolean; depends_on?: string[] }) =>
    onChange({ ...plan, steps: plan.steps.map((step) => step.id === id ? { ...step, ...change } : step) });
  return <>
    <Field label="Title" error={[...plan.title].length > 200 ? "Use up to 200 characters." : null}>
      {(props) => <input {...props} required value={plan.title} onChange={(e) => onChange({ ...plan, title: e.target.value })} />}
    </Field>
    <Field label="Markdown" error={bytes(plan.markdown) > 65536 ? "Keep the plan within 64 KiB." : null}>
      {(props) => <textarea {...props} rows={5} value={plan.markdown} onChange={(e) => onChange({ ...plan, markdown: e.target.value })} />}
    </Field>
    <Field label="Constraints" error={bytes(plan.constraints) > 2048 ? "Keep constraints within 2 KiB." : null}>
      {(props) => <textarea {...props} rows={2} value={plan.constraints} onChange={(e) => onChange({ ...plan, constraints: e.target.value })} />}
    </Field>
    <div className="sp-line"><strong>Checklist</strong>
      <Button small icon={<Plus size={14} aria-hidden />} disabled={plan.steps.length >= 100}
        onClick={() => onChange({ ...plan, steps: [...plan.steps, { id: crypto.randomUUID(), title: "", completed: false }] })}>Add step</Button>
    </div>
    {plan.steps.map((step, i) => {
      const referenced = dependents(plan.steps, step.id);
      const finished = referenced.find((s) => s.completed);
      const blocked = !step.completed && !ready(plan.steps, step);
      return <div key={step.id}>
      <div className="sp-step">
        <input type="checkbox" aria-label={`Complete step ${i + 1}`} disabled={blocked || !!finished} checked={step.completed} onChange={(e) => patch(step.id, { completed: e.target.checked })} />
        <input type="text" aria-label={`Step ${i + 1}`} required value={step.title} onChange={(e) => patch(step.id, { title: e.target.value })} />
        <IconButton disabled={!!referenced.length} label={`Remove step ${i + 1}`} onClick={() => onChange({ ...plan, steps: plan.steps.filter((s) => s.id !== step.id) })}><X size={14} /></IconButton>
      </div>
      {[...step.title].length > 300 ? <p className="field-error">Use up to 300 characters.</p> : null}
      {blocked && <p className="sp-note">{blockedHelp}</p>}
      {finished && <p className="sp-note">Reopen {finished.title || "the dependent step"} first.</p>}
      {!!referenced.length && <p className="sp-note">Remove this prerequisite from {referenced.map((s) => s.title || "Untitled step").join(", ")} before deleting this step.</p>}
      {plan.steps.length > 1 && <PlanPrerequisites steps={plan.steps} index={i} onChange={(depends_on) => patch(step.id, { depends_on })} />}
    </div>;
    })}
  </>;
}
