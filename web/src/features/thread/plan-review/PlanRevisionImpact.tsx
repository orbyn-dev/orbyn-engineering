import { useLayoutEffect, useRef } from "react";
import type { SessionPlanStep as Step } from "../../../generated/SessionPlanStep";
import { changedRequirements, requirementChanges, reusesNote } from "../../../lib/planChecks";
import { Button } from "../../../ui/controls";

function Comparison({ field, before, after }: { field: string; before?: string; after?: string }) {
  return <div className="sp-source">
    <b>Previous {field}</b><br />{before?.trim() ? before : "None"}<br />
    <b>Proposed {field}</b><br />{after?.trim() ? after : "None"}
  </div>;
}

function prerequisites(steps: Step[], step: Step) {
  return steps.filter((item) => step.depends_on?.includes(item.id))
    .map((item) => item.title.trim() || "Untitled step").join(", ");
}

export function PlanRevisionImpact({ previous, steps, onReopen }: {
  previous: Step[];
  steps: Step[];
  onReopen(steps: Step[]): void;
}) {
  const region = useRef<HTMLElement>(null);
  const returnFocus = useRef(false);
  useLayoutEffect(() => {
    if (!returnFocus.current) return;
    returnFocus.current = false;
    region.current?.focus({ preventScroll: true });
    region.current?.scrollIntoView?.({ block: "start" });
  }, [steps]);
  const affected = changedRequirements(previous, steps);
  if (!affected.size) return null;
  const saved = new Map(previous.map((step) => [step.id, step]));
  const rows = steps.flatMap((step, index) => {
    if (!affected.has(step.id)) return [];
    const prior = saved.get(step.id);
    const changes = prior && requirementChanges(prior, step);
    return [{ step, number: index + 1, prior, changes }];
  });
  const canReopen = rows.some(({ step }) => step.completed);
  const clearsNote = rows.some(({ step, prior }) => reusesNote(step, prior));
  function group(label: string, direct: boolean) {
    const items = rows.filter(({ changes }) => !!changes === direct);
    if (!items.length) return null;
    return <div>
      <b>{label}</b>
      <ul aria-label={label}>
        {items.map(({ step, number, prior, changes }) => <li key={step.id}>
          <div>Step {number} · {step.title.trim() || "Untitled step"}</div>
          <div className="sp-note">{step.completed ? "Marked complete" : "Open"}</div>
          {prior && changes?.title && <Comparison field="title" before={prior.title} after={step.title} />}
          {prior && changes?.acceptance && <Comparison field="acceptance check" before={prior.acceptance} after={step.acceptance} />}
          {prior && changes?.prerequisites && <>
            <b>Prerequisites changed</b>
            <Comparison field="prerequisites" before={prerequisites(previous, prior)} after={prerequisites(steps, step)} />
          </>}
        </li>)}
      </ul>
    </div>;
  }
  return <section ref={region} tabIndex={-1} className="sp-stack sp-summary sp-impact" aria-label="Affected steps">
    <strong>Affected steps · {rows.length}</strong>
    {group("Changed requirements", true)}
    {group("Dependent steps", false)}
    <p className="sp-note">Reopening changes this draft only. Save revision to apply it. Crew tasks keep running.</p>
    {clearsNote && <p className="sp-note">Saving an affected step as open clears its unchanged evidence note. Earlier revisions keep the note.</p>}
    <div><Button small disabled={!canReopen} onClick={() => {
      returnFocus.current = true;
      onReopen(steps.map((step) =>
        step.completed && affected.has(step.id) ? { ...step, completed: false } : step
      ));
    }}>Reopen affected steps</Button></div>
  </section>;
}
