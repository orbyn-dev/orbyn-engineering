import { useState } from "react";
import type { SessionPlanStep } from "../../../generated/SessionPlanStep";
import { ready } from "../../../lib/sessionPlanSteps";
import type { StepOwnership } from "./PlanAssignments";

const labels = ["Marked complete", "Blocked by prerequisites", "Ready to start", "Held by Crew"] as const;
type Group = typeof labels[number];
interface Entry { id: string; number: number; title: string; status?: string }

function ProgressGroups({ steps, ownership }: { steps: SessionPlanStep[]; ownership: StepOwnership }) {
  const groups: Record<Group, Entry[]> = {
    "Marked complete": [], "Blocked by prerequisites": [], "Ready to start": [], "Held by Crew": [],
  };
  const held = ownership.status === "ready" ? new Set(ownership.active.map((row) => row.step_id)) : null;
  steps.forEach((step, index) => {
    const entry = { id: step.id, number: index + 1, title: step.title };
    const state = step.completed ? "Marked complete" : ready(steps, step) ? "Ready to start" : "Blocked by prerequisites";
    // A task on an earlier revision still holds the step. Keep its checklist state visible without counting it twice.
    if (held?.has(step.id)) groups["Held by Crew"].push({ ...entry, status: state === "Ready to start" ? "Open" : state });
    else groups[state].push(entry);
  });
  return <div className="sp-stack">
    {ownership.status !== "ready" && <div>
      <strong>{ownership.status === "checking" ? "Checking Crew ownership…" : "Crew ownership unavailable"}</strong>
      <p className="sp-note">Counts reflect the saved checklist only.</p>
      <p className="sp-note">Ready to start means prerequisites are met. Crew may already hold these steps.</p>
    </div>}
    {labels.map((label) => {
      if (label === "Held by Crew" && !held) return null;
      const entries = groups[label];
      return <section key={label} aria-label={label}>
        <strong>{label} · {entries.length}</strong>
        {entries.length > 0 && <ul>
          {entries.map((entry) => <li key={entry.id}>
            Step {entry.number} · {entry.title}{entry.status && <span className="sp-note"> · {entry.status}</span>}
          </li>)}
        </ul>}
      </section>;
    })}
  </div>;
}

export function PlanProgressSummary({ steps, ownership }: { steps: SessionPlanStep[]; ownership: StepOwnership }) {
  const [open, setOpen] = useState(false);
  return <details className="sp-progress-summary" onToggle={(event) => setOpen(event.currentTarget.open)}>
    <summary>Plan summary</summary>
    {open && <ProgressGroups steps={steps} ownership={ownership} />}
  </details>;
}
