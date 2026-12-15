import { useState } from "react";
import type { SessionPlanStep } from "../../../generated/SessionPlanStep";
import { cycleCandidates, dependencyLabel } from "../../../lib/sessionPlanSteps";
import { Button } from "../../../ui/controls";

export function PlanPrerequisites({ steps, index, onChange }: {
  steps: SessionPlanStep[];
  index: number;
  onChange(ids: string[]): void;
}) {
  const [expanded, setExpanded] = useState(false);
  const step = steps[index]!;
  const selected = step.depends_on ?? [];
  const blocked = expanded ? cycleCandidates(steps, step.id) : null;
  const title = `Prerequisites for step ${index + 1}`;
  return <div className="sp-prerequisites">
    <Button small aria-expanded={expanded} onClick={() => setExpanded(!expanded)}>{title}</Button>
    {expanded && <div role="group" aria-label={title}>
      <p className="sp-note">Select steps that must be complete first.</p>
      {steps.map((candidate, i) => {
        if (candidate.id === step.id) return null;
        const checked = selected.includes(candidate.id);
        const reason = checked ? null : blocked?.has(candidate.id) ? "This would create a cycle."
          : step.completed && !candidate.completed ? "Reopen this step before adding an incomplete prerequisite." : null;
        return <div key={candidate.id}>
          <label><input type="checkbox" disabled={!!reason} checked={checked}
            onChange={() => onChange(checked ? selected.filter((id) => id !== candidate.id) : [...selected, candidate.id])} />
            {candidate.title.trim() || `Step ${i + 1}`}</label>
          {reason && <p className="sp-note">{reason}</p>}
        </div>;
      })}
    </div>}
    {!!selected.length && <p className="sp-note">{dependencyLabel(steps, step)}</p>}
  </div>;
}
