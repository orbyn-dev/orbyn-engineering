import { useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { SessionPlan } from "../../../generated/SessionPlan";
import { Button } from "../../../ui/controls";
import { mergePlan } from "./planMerge";
import { SessionPlanComparison } from "../session-plan/SessionPlanComparison";

interface Props {
  base: SessionPlan;
  draft: SessionPlan;
  latest: SessionPlan;
  revision: number;
  onBack(): void;
  onUse(plan: SessionPlan): void;
}

export function PlanMergeReview({ base, draft, latest, revision, onBack, onUse }: Props) {
  const [choices, setChoices] = useState<Record<string, "draft" | "latest">>({});
  const result = useMemo(() => mergePlan(base, draft, latest, choices), [base, draft, latest, choices]);
  const unresolved = result.conflicts.some(({ key }) => !Object.hasOwn(choices, key));
  const prefix = useId();
  const intro = useRef<HTMLParagraphElement>(null);
  useLayoutEffect(() => { intro.current?.focus(); }, []);
  return <>
    <p tabIndex={-1} ref={intro}>Independent changes are combined. Choose which version to keep for each conflict.</p>
    {result.conflicts.map((conflict, index) => {
      const name = `${prefix}-choice-${index}`;
      return <fieldset className="sp-stack" key={conflict.key}>
        <legend>{conflict.label}</legend>
        <div className="sp-pair">
          {(["draft", "latest"] as const).map((side) => (
            <div key={side}>
              <label>
                <input type="radio" name={name} value={side} aria-describedby={`${name}-${side}`}
                  checked={choices[conflict.key] === side}
                  onChange={() => setChoices((before) => ({ ...before, [conflict.key]: side }))} />
                {" "}{side === "draft" ? "Your draft" : `Revision ${revision}`}
              </label>
              <div className="sp-source" id={`${name}-${side}`}>{conflict[side] || "Empty"}</div>
            </div>
          ))}
        </div>
      </fieldset>;
    })}
    {result.problem && <p role="alert">{result.problem}</p>}
    {!unresolved && !result.problem && <SessionPlanComparison left={latest} right={result.plan}
      leftLabel={`Revision ${revision}`} rightLabel="Combined draft" />}
    <div className="sp-line">
      <Button onClick={onBack}>Back</Button>
      <Button tone="primary" disabled={unresolved || !!result.problem} onClick={() => onUse(result.plan)}>Use combined draft</Button>
    </div>
  </>;
}
