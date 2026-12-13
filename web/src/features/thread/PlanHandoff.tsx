import { blockedHelp, dependencyLabel, ready } from "../../lib/sessionPlanSteps";
import { useState } from "react";
import type { SessionPlanAssignment } from "../../generated/SessionPlanAssignment";
import type { SessionPlan } from "../../generated/SessionPlan";
import type { SessionPlanState } from "../../generated/SessionPlanState";
import { useAsync } from "../../lib/useAsync";
import { routeHref } from "../../product/state/route";
import { useVisibleProjects, useWorkspace } from "../../product/state/workspace";
import { Button } from "../../ui/controls";
import { StartCrewDialog, useCrewFlag } from "../crew";
import { readSessionPlan } from "./api";
import { SessionPlanComparison } from "./SessionPlanComparison";

interface Props {
  threadId: string;
  plan: SessionPlan;
  revision: number;
  active: SessionPlanAssignment[];
  ready: boolean;
  choice: string | undefined;
  choose(id: string): void;
  onCreated(): void;
  onNavigate(): void;
  onLatest(latest: SessionPlanState): void;
}

export function PlanHandoff(props: Props) {
  const { threadId, plan, revision, onLatest } = props;
  const enabled = useCrewFlag();
  const thread = useWorkspace((state) => state.threads[threadId]);
  const project = useVisibleProjects()?.find((item) => item.id === thread?.project_id);
  const failed = useWorkspace((state) => state.projects.error);
  const [receipt, setReceipt] = useState<{ project: string; step: string; taskId: string; state: "assigned" | "running" | "failed" } | null>(null);
  const open = plan.steps.filter((step) => !step.completed && !props.active.some((row) => row.step_id === step.id));
  const [initial] = useState(() => (open.find((item) => ready(plan.steps, item)) ?? open[0])?.id);
  const [target, setTarget] = useState<{ project: string; step: string } | null>(null);
  if (!enabled || failed || !thread || thread.scratch || thread.project_removed || thread.lifecycle?.archived_at || !project?.trusted) return null;
  const step = open.find((item) => item.id === (props.choice ?? initial));
  const allowed = step && ready(plan.steps, step);
  if (!open.length && !receipt) return null;
  return <div className="sp-line">
    {open.length > 0 && <>
    <select aria-label="Open step for Crew" value={step?.id ?? ""} onChange={(event) => props.choose(event.target.value)}>
      {!step && <option disabled value="">Choose another open step</option>}
      {open.map((item) => <option key={item.id} value={item.id}>{item.title}</option>)}
    </select>
    <Button small disabled={!props.ready || !allowed} onClick={() => {
      if (step && allowed) { props.choose(step.id); setTarget({ project: project.id, step: step.id }); }
    }}>Hand off to Crew</Button>
    {step && !allowed && <p role="status" className="sp-note">{dependencyLabel(plan.steps, step)}. {blockedHelp}</p>}
    </>}
    {receipt?.project === project.id && <div role="status">
      {receipt.state === "running" ? "Crew started." : receipt.state === "failed" ? "Crew task could not start." : "Task assigned to Crew."}
      {" "}{receipt.step} · <a href={routeHref({ name: "crew", tab: "activity", task: receipt.taskId, repo: project.id })}
        onClick={props.onNavigate}>Open on the board</a>
    </div>}
    {step && allowed && target?.project === project.id && target.step === step.id &&
      <StartCrewDialog project={project} onClose={() => setTarget(null)} handoff={{
        onCreated: (task) => {
          setReceipt({ ...task, project: project.id, step: step.title });
          props.onCreated();
        },
        reference: { source_thread_id: threadId, plan_id: plan.id, revision, step_id: step.id },
        title: step.title,
        constraints: plan.constraints,
        acceptance: step.acceptance,
        conflict: <ChangedPlan {...props} onLatest={(latest) => { setTarget(null); onLatest(latest); }} />,
      }} />}
  </div>;
}

/** Compare in place. A revision change always requires another explicit handoff. */
function ChangedPlan({ threadId, plan, revision, onLatest }: Props) {
  const read = useAsync(`handoff-conflict:${threadId}:${revision}`, (signal) => readSessionPlan(threadId, signal));
  const [compare, setCompare] = useState(false);
  return <>
    <p role="alert">The plan changed. No Crew task was created. Your draft is still here.</p>
    {read.status === "loading" && <p role="status">Reading session plan…</p>}
    {read.status === "error" && <p>{read.error.message} <Button onClick={read.reload}>Retry</Button></p>}
    {read.status === "ready" && <>
      {compare ? <div className="session-plan"><SessionPlanComparison hideEvidence left={plan} right={read.data.plan}
        leftLabel={`Revision ${revision}`} rightLabel={`Revision ${read.data.revision}`} /></div>
        : <Button onClick={() => setCompare(true)}>Compare revisions</Button>}
      <p>Using the latest revision discards this Crew draft.</p>
      <Button onClick={() => onLatest(read.data)}>Use latest revision</Button>
    </>}
  </>;
}
