import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { SessionPlanAssignment } from "../../../generated/SessionPlanAssignment";
import type { SessionPlan } from "../../../generated/SessionPlan";
import type { SessionPlanState } from "../../../generated/SessionPlanState";
import { blockedHelp, dependencyLabel, ready } from "../../../lib/sessionPlanSteps";
import { useAsync } from "../../../lib/useAsync";
import { useVisibleProjects, useWorkspace } from "../../../product/state/workspace";
import { Button } from "../../../ui/controls";
import { NativeSelect } from "../../../ui/native";
import { StartCrewDialog, useCrewFlag } from "../../crew";
import { api, readSessionPlan } from "../api";
import { readAssignments } from "../../../api/endpoints/threads";

export interface HandoffReceipt {
  project: string;
  threadId: string;
  planId: string;
  revision: number;
  step: string;
  taskId: string;
  state: "assigned" | "running" | "failed";
}

interface Props {
  threadId: string;
  plan: SessionPlan;
  revision: number;
  active: SessionPlanAssignment[];
  ready: boolean;
  choice: string | undefined;
  choose(id: string): void;
  onCreated(receipt: HandoffReceipt): void;
  onHandoffChange?(open: boolean): void;
  onLatest(latest: SessionPlanState): void;
  restoreFocus?: boolean;
  onFocusRestored?(outcome: "restored" | "unavailable"): void;
}

interface Target {
  project: string;
  step: string;
  reviewed?: SessionPlanState;
}

export function PlanHandoff(props: Props) {
  const { threadId, plan, revision, onLatest, onHandoffChange, restoreFocus, onFocusRestored } = props;
  const enabled = useCrewFlag();
  const thread = useWorkspace((state) => state.threads[threadId]);
  const project = useVisibleProjects()?.find((item) => item.id === thread?.project_id);
  const failed = useWorkspace((state) => state.projects.error);
  const open = plan.steps.filter((step) => !step.completed && !props.active.some((row) => row.step_id === step.id));
  const [initial] = useState(() => (open.find((item) => ready(plan.steps, item)) ?? open[0])?.id);
  const [target, setTarget] = useState<Target | null>(null);
  const latest = useRef<SessionPlanState | null>(null);
  const lineRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const available = enabled && !failed && thread && !thread.scratch && !thread.project_removed && !thread.lifecycle?.archived_at && project?.trusted;
  const previewOpen = available && target?.project === project.id;
  useEffect(() => {
    if (!previewOpen || !onHandoffChange) return;
    onHandoffChange(true);
    return () => onHandoffChange(false);
  }, [previewOpen, onHandoffChange]);
  useLayoutEffect(() => {
    if (!restoreFocus || !props.ready || target) return;
    const active = document.activeElement;
    const nowhereOrDialog =
      !active || active === document.body || active === document.documentElement || active.tagName === "DIALOG";
    if (!nowhereOrDialog) {
      onFocusRestored?.("restored");
      return;
    }
    if (available && triggerRef.current && !triggerRef.current.disabled) {
      triggerRef.current.focus({ preventScroll: true });
      onFocusRestored?.("restored");
      return;
    }
    const selectControl = available
      ? lineRef.current?.querySelector<HTMLElement>('button:not(:disabled), select:not(:disabled)')
      : null;
    if (selectControl) {
      selectControl.focus({ preventScroll: true });
      onFocusRestored?.("restored");
      return;
    }
    onFocusRestored?.("unavailable");
  }, [restoreFocus, props.ready, target, available, open.length, onFocusRestored]);
  if (!available) return null;
  const step = open.find((item) => item.id === (props.choice ?? initial));
  const allowed = step && ready(plan.steps, step);
  const source = target?.reviewed?.plan ?? plan;
  const sourceRevision = target?.reviewed?.revision ?? revision;
  const selected = source.steps.find((item) => item.id === target?.step);
  const close = () => {
    setTarget(null);
    if (latest.current) onLatest(latest.current);
    latest.current = null;
  };
  if (!open.length && !target) return null;
  return <div ref={lineRef} className="sp-line" data-plan-handoff="">
    {open.length > 0 && <>
    <NativeSelect
      ariaLabel="Open step for Crew"
      value={step?.id ?? ""}
      options={[
        ...(!step ? [{ value: "", label: "Choose another open step", disabled: true }] : []),
        ...open.map((item) => ({ value: item.id, label: item.title })),
      ]}
      onChange={props.choose}
    />
    <Button ref={triggerRef} small disabled={!props.ready || !allowed} onClick={() => {
      if (step && allowed) { props.choose(step.id); setTarget({ project: project.id, step: step.id }); }
    }}>Hand off to Crew</Button>
    {step && !allowed && <p role="status" className="sp-note">{dependencyLabel(plan.steps, step)}. {blockedHelp}</p>}
    </>}
    {selected && target?.project === project.id &&
      <StartCrewDialog project={project} onClose={close} fallbackFocus={() => {
        if (triggerRef.current && triggerRef.current.isConnected && !triggerRef.current.disabled) return triggerRef.current;
        const selectControl = lineRef.current?.querySelector<HTMLElement>('button:not(:disabled), select:not(:disabled)');
        if (selectControl) return selectControl;
        return lineRef.current?.closest<HTMLElement>("dialog[open]") ?? null;
      }} handoff={{
        onCreated: (task) => props.onCreated({ ...task, project: project.id, threadId, planId: source.id,
          revision: sourceRevision, step: selected.title }),
        reference: { source_thread_id: threadId, plan_id: source.id, revision: sourceRevision, step_id: selected.id },
        title: selected.title,
        constraints: source.constraints,
        acceptance: selected.acceptance,
        reviewed: !!target.reviewed,
        conflict: (busy, onReviewed) => <ChangedPlan busy={busy} threadId={threadId} plan={source} revision={sourceRevision} target={target}
          onRead={(state) => { latest.current = state; }}
          onReview={(reviewed) => { latest.current = reviewed; setTarget({ ...target, reviewed }); onReviewed(); }}
          onLatest={(state) => { setTarget(null); latest.current = null; onLatest(state); }} />,
      }} />}
  </div>;
}

/** Restrict comparison to the material a worker could receive for this step. */
function StepPreview({ plan, stepId, revision }: { plan: SessionPlan | null; stepId: string; revision: number }) {
  const step = plan?.steps.find((item) => item.id === stepId);
  return <div>
    <strong>Revision {revision}</strong>
    {step && plan ? <>
      <div className="sp-source"><b>Step</b><br />{step.title}</div>
      <div className="sp-source"><b>Acceptance check</b><br />{step.acceptance?.trim() ? step.acceptance : "None"}</div>
      <div className="sp-source"><b>Constraints</b><br />{plan.constraints || "None"}</div>
    </> : <p>Step unavailable</p>}
  </div>;
}

function ChangedPlan({ threadId, plan, revision, target, busy, onRead, onReview, onLatest }: {
  busy: boolean;
  threadId: string; plan: SessionPlan; revision: number; target: Target;
  onRead(state: SessionPlanState): void;
  onReview(state: SessionPlanState): void;
  onLatest(state: SessionPlanState): void;
}) {
  const scope = JSON.stringify([threadId, target.project, plan.id, revision, target.step]);
  const read = useAsync("handoff-conflict:" + scope, async (signal) => {
    const state = await readSessionPlan(threadId, signal);
    const thread = await api.thread(threadId, signal);
    if (thread.id !== threadId || thread.project_id !== target.project || thread.project_removed ||
        thread.scratch || thread.lifecycle?.archived_at || state.revision < revision) return null;
    return state;
  }, { fresh: true });
  const tasks = useAsync("handoff-assignments:" + scope, (signal) => readAssignments(threadId, signal), { fresh: true });
  const [compare, setCompare] = useState(false);
  const latest = read.status === "ready" && !read.refreshing ? read.data : null;
  useEffect(() => { if (latest) onRead(latest); }, [latest, onRead]);
  const same = !!plan.id.trim() && latest?.plan?.id === plan.id ? latest.plan : null;
  const step = same && target.step.trim() ? same.steps.find((item) => item.id === target.step) : null;
  const assigned = tasks.data?.some((row) => row.active && row.plan_id === plan.id && row.step_id === target.step);
  const refresh = () => { void read.reloadNow(); void tasks.reloadNow(); };
  const available = latest && (latest.revision > revision || (busy && latest.revision === revision)) &&
    same && step && ready(same.steps, step) &&
    tasks.status === "ready" && !tasks.refreshing && !assigned;
  return <>
    <p role="alert">{busy ? "This step was busy." : "The plan changed."} No Crew task was created. Your draft is still here.</p>
    {read.status === "loading" && <p role="status">Reading session plan…</p>}
    {read.status === "error" && <p>Couldn’t read the session plan. <Button onClick={refresh}>Retry</Button></p>}
    {read.status === "ready" && !latest && <p>This session plan is no longer available in this project.</p>}
    {latest && <>
      {latest.revision > revision && (compare ? <div className="session-plan"><div className="sp-pair">
        <StepPreview plan={plan} stepId={target.step} revision={revision} />
        <StepPreview plan={same} stepId={target.step} revision={latest.revision} />
      </div></div> : <Button onClick={() => setCompare(true)}>Compare revisions</Button>)}
      {tasks.status === "error" ? <p>Couldn’t check Crew handoffs. <Button onClick={refresh}>Retry handoffs</Button></p>
        : tasks.status === "loading" ? <p role="status">Checking Crew handoffs…</p>
        : available ? <Button onClick={() => onReview(latest)}>Review with my draft</Button>
        : <p>{assigned ? "This step already has an active Crew task." : "This step is unavailable for handoff in the latest revision."}</p>}
      {assigned && tasks.status === "ready" && <Button onClick={refresh}>Refresh handoffs</Button>}
      <p>Using the latest revision discards this Crew draft.</p>
      <Button onClick={() => onLatest(latest)}>Use latest revision</Button>
    </>}
  </>;
}
