import { explicitCheckClears } from "../../../lib/planChecks";
import { StepCheckText } from "./SessionPlanFields";
import { dependencyLabel } from "../../../lib/sessionPlanSteps";
import { useLayoutEffect, useRef, useState } from "react";
import type { SessionPlan } from "../../../generated/SessionPlan";
import type { SessionPlanState } from "../../../generated/SessionPlanState";
import { saveTextFile } from "../../../lib/download";
import { sessionPlanMarkdown } from "./sessionPlanMarkdown";
import { useAsync } from "../../../lib/useAsync";
import { Button } from "../../../ui/controls";
import { NativeSelect } from "../../../ui/native";
import { readPlanHistory } from "../api";

function Snapshot({ plan, other, hideEvidence }: { plan: SessionPlan | null; other: SessionPlan | null; hideEvidence?: boolean }) {
  if (!plan) return <p>No plan attached</p>;
  const match = plan.id === other?.id ? other : null;
  return <>
    <strong>{plan.title}</strong>
    {plan.markdown && <div className="sp-source">{plan.markdown}</div>}
    {plan.constraints && <div className="sp-source"><b>Constraints</b><br />{plan.constraints}</div>}
    <ol>{plan.steps.map((step) => {
      const previous = match?.steps.find((s) => s.id === step.id);
      const changed = previous && (previous.completed !== step.completed || previous.title !== step.title ||
        (previous.acceptance ?? "") !== (step.acceptance ?? "") ||
        (!hideEvidence && (previous.evidence ?? "") !== (step.evidence ?? "")) ||
        JSON.stringify([...(previous.depends_on ?? [])].sort()) !== JSON.stringify([...(step.depends_on ?? [])].sort()));
      return <li key={step.id}>{step.title} · {step.completed ? "Complete" : "Open"}
        {previous ? changed ? " · Changed" : "" : " · Only here"}{!!step.depends_on?.length && <small className="sp-note">{dependencyLabel(plan.steps, step)}</small>}
        <StepCheckText step={step} hideEvidence={hideEvidence} /></li>;
    })}</ol>
  </>;
}

export function SessionPlanComparison({ left, right, leftLabel, rightLabel, hideEvidence }: {
  hideEvidence?: boolean;
  left: SessionPlan | null; right: SessionPlan | null; leftLabel: string; rightLabel: string;
}) {
  return <div className="sp-pair">
    <div><strong>{leftLabel}</strong><Snapshot hideEvidence={hideEvidence} plan={left} other={right} /></div>
    <div><strong>{rightLabel}</strong><Snapshot hideEvidence={hideEvidence} plan={right} other={left} /></div>
  </div>;
}

export function PlanExport({ plan, revision, historical }: { plan: SessionPlan; revision: number; historical?: boolean }) {
  const [failed, setFailed] = useState(false);
  return <>
    <Button small onClick={() => {
      setFailed(false);
      try {
        saveTextFile(`session-plan-r${revision}.md`, sessionPlanMarkdown(plan, revision), "text/markdown;charset=utf-8");
      } catch {
        setFailed(true);
      }
    }}>{historical ? `Export revision ${revision} as Markdown` : "Export Markdown"}</Button>
    {failed && <p role="alert">Couldn’t download the plan. Try exporting again.</p>}
  </>;
}

interface HistoryActions {
  current: SessionPlanState;
  onRestore?: (plan: SessionPlan, revision: number) => void;
}

export function SessionPlanHistory({ threadId, onStatusChange, ...actions }: { threadId: string; onStatusChange?: () => void } & HistoryActions) {
  const read = useAsync(`session-plan-history:${threadId}`, (signal) => readPlanHistory(threadId, signal));
  const prevStatus = useRef(read.status);
  useLayoutEffect(() => {
    if (prevStatus.current === read.status) return;
    prevStatus.current = read.status;
    onStatusChange?.();
  }, [read.status, onStatusChange]);
  if (read.status === "loading") return <p role="status">Reading revisions…</p>;
  if (read.status === "error") return <p role="alert">{read.error.message} <Button onClick={read.reload}>Retry</Button></p>;
  return <HistoryPicker states={read.data} {...actions} />;
}

function HistoryPicker({ states, current, onRestore }: { states: SessionPlanState[] } & HistoryActions) {
  const [from, setFrom] = useState(1);
  const [to, setTo] = useState(0);
  const left = states[from], right = states[to];
  if (!left || !right) return <p>Two saved revisions are needed to compare.</p>;
  const source = left.plan;
  const blocked = states[0]?.revision !== current.revision ? "The saved plan changed. Reopen the session plan before restoring."
    : !source ? "This revision records a detachment. Choose a revision with a plan."
    : current.plan && current.plan.id !== source.id ? "A different plan is attached. Detach it before restoring this plan."
    : left.revision >= current.revision || right.revision !== current.revision
      ? "Compare an earlier revision with the current revision to restore it." : "";
  const select = (label: string, value: number, change: (index: number) => void) => (
    <NativeSelect
      ariaLabel={label}
      value={String(value)}
      options={states.map((state, index) => ({ value: String(index), label: `Revision ${state.revision}` }))}
      onChange={(next) => change(Number(next))}
    />
  );
  return <>
    <div className="sp-line">{select("From revision", from, setFrom)}{select("To revision", to, setTo)}</div>
    <SessionPlanComparison leftLabel={`Revision ${left.revision}`} rightLabel={`Revision ${right.revision}`} left={left.plan} right={right.plan} />
    {onRestore && <>
      <div className="sp-line">
        {source && <PlanExport historical key={left.revision} plan={source} revision={left.revision} />}
        <Button disabled={Boolean(blocked)} onClick={() => {
          if (source && !blocked) onRestore({ ...source, id: current.plan?.id ?? "",
            steps: source.steps.map((step) => {
              const saved = current.plan?.steps.find((s) => s.id === step.id);
              return explicitCheckClears(!step.depends_on && saved?.depends_on?.length ? { ...step, depends_on: [] } : step, saved);
            }),
          }, left.revision);
        }}>Restore revision {left.revision} as draft</Button>
      </div>
      <p className="sp-note" role="status">{blocked || (current.plan
        ? "Review the draft before saving a new revision. Previous revisions stay in history."
        : "Review the draft before attaching it as a new plan.")}</p>
    </>}
  </>;
}
