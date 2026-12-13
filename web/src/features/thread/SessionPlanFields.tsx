import { Plus, X } from "lucide-react";
import type { SessionPlan } from "../../generated/SessionPlan";
import { Button, Field, IconButton } from "../../ui/controls";

const bytes = (text: string) => new TextEncoder().encode(text).length;

export function validPlan(plan: SessionPlan) {
  return Boolean(plan.title.trim()) && [...plan.title].length <= 200 &&
    bytes(plan.markdown) <= 65536 && bytes(plan.constraints) <= 2048 &&
    plan.steps.length <= 100 && plan.steps.every((step) => step.title.trim() && [...step.title].length <= 300);
}

export function SessionPlanFields({ plan, onChange }: { plan: SessionPlan; onChange(next: SessionPlan): void }) {
  const patch = (id: string, change: { title?: string; completed?: boolean }) =>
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
    {plan.steps.map((step, i) => <div key={step.id}>
      <div className="sp-step">
        <input type="checkbox" aria-label={`Complete step ${i + 1}`} checked={step.completed} onChange={(e) => patch(step.id, { completed: e.target.checked })} />
        <input type="text" aria-label={`Step ${i + 1}`} required value={step.title} onChange={(e) => patch(step.id, { title: e.target.value })} />
        <IconButton label={`Remove step ${i + 1}`} onClick={() => onChange({ ...plan, steps: plan.steps.filter((s) => s.id !== step.id) })}><X size={14} /></IconButton>
      </div>
      {[...step.title].length > 300 ? <p className="field-error">Use up to 300 characters.</p> : null}
    </div>)}
  </>;
}
