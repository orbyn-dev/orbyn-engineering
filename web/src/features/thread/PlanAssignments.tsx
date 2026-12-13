import { useState } from "react";
import type { SessionPlanAssignment } from "../../generated/SessionPlanAssignment";
import type { SessionPlanState } from "../../generated/SessionPlanState";
import { useAsync } from "../../lib/useAsync";
import { routeHref } from "../../product/state/route";
import { useVisibleProjects, useWorkspace } from "../../product/state/workspace";
import { Button } from "../../ui/controls";
import { useCrewFlag } from "../crew";
import { readAssignments } from "./assignments/api";
import { PlanHandoff, type HandoffReceipt } from "./PlanHandoff";

interface Props {
  threadId: string;
  current: SessionPlanState;
  canWrite: boolean;
  detaching?: boolean;
  onNavigate(): void;
  onLatest(next: SessionPlanState): void;
}

export function PlanAssignments(props: Props) {
  const enabled = useCrewFlag();
  const [receipt, setReceipt] = useState<HandoffReceipt | null>(null);
  const [selected, setSelected] = useState<{ scope: string; id: string } | null>(null);
  const thread = useWorkspace((state) => state.threads[props.threadId]);
  const failed = useWorkspace((state) => state.projects.error);
  const project = useVisibleProjects()?.find((item) => item.id === thread?.project_id);
  if (!enabled || failed || !project?.trusted || thread?.project_removed || !props.current.revision) return null;
  const scope = JSON.stringify([props.threadId, project.id, props.current.plan?.id]);
  return <>
    <AssignmentList {...props} choice={selected?.scope === scope ? selected.id : undefined}
      choose={(id) => { setReceipt(null); setSelected({ scope, id }); }} onReceipt={setReceipt}
      project={project.id} key={JSON.stringify([props.threadId, project.id, props.current.revision, props.detaching])} />
    {!props.detaching && props.canWrite && receipt?.project === project.id && receipt.threadId === props.threadId &&
      receipt.planId === props.current.plan?.id && receipt.revision === props.current.revision && <div role="status">
        {receipt.state === "running" ? "Crew started." : receipt.state === "failed" ? "Crew task could not start." : "Task assigned to Crew."}
        {" "}{receipt.step} · <a href={routeHref({ name: "crew", tab: "activity", task: receipt.taskId, repo: project.id })}
          onClick={props.onNavigate}>Open on the board</a>
      </div>}
  </>;
}

function AssignmentList({ threadId, project, current, detaching, canWrite, onNavigate, onLatest, choice, choose, onReceipt }: Props & {
  onReceipt(receipt: HandoffReceipt): void;
  project: string; choice: string | undefined; choose(id: string): void;
}) {
  const read = useAsync(`assignments:${threadId}:${project}`, (signal) => readAssignments(threadId, signal), { fresh: true, keepOnManual: true });
  const rows = read.data ?? [];
  const { plan, revision } = current;
  const outstanding = rows.filter((row) => row.active && row.plan_id === plan?.id);
  const ready = read.status === "ready" && !read.refreshing;
  return <>
    {read.status === "loading" && <p role="status">Checking Crew handoffs…</p>}
    {read.status === "error" && <p role="alert">Couldn’t check Crew handoffs. {detaching && "Outstanding work may continue. "}
      <Button small onClick={read.reloadNow}>Retry handoffs</Button>
    </p>}
    {detaching && outstanding.length > 0 && <p role="alert">
      {outstanding.length} active Crew {outstanding.length === 1 ? "task is" : "tasks are"} linked to this plan. Detaching won’t cancel work already started.
    </p>}
    {!detaching && rows.length > 0 && <section className="sp-stack" aria-label="Crew handoffs">
      <div className="sp-line"><strong>Crew handoffs</strong><Button small disabled={read.refreshing} onClick={read.reloadNow}>Refresh handoffs</Button></div>
      <p className="sp-note">A dispatch claim or engine start doesn’t confirm worker acceptance or mark a step complete.</p>
      {rows.map((row) => <Assignment key={row.task_id} row={row} current={current} project={project} onNavigate={onNavigate} />)}
    </section>}
    {!detaching && canWrite && plan && read.data && <PlanHandoff choice={choice} choose={choose} threadId={threadId} plan={plan} revision={revision}
      onLatest={(latest) => {
        if (latest.revision === revision) void read.reloadNow();
        onLatest(latest);
      }} active={outstanding} ready={ready} onCreated={(receipt) => {
        onReceipt(receipt);
        if (receipt.revision === revision) void read.reloadNow();
      }} />}
  </>;
}

function Assignment({ row, current, project, onNavigate }: {
  row: SessionPlanAssignment; current: SessionPlanState; project: string; onNavigate(): void;
}) {
  const historical = row.stale || current.plan?.id !== row.plan_id || current.revision !== row.revision;
  const step = !historical && current.plan?.steps.find((item) => item.id === row.step_id);
  return <div>
    <strong>{step ? step.title : "Earlier handoff"}</strong> · Revision {row.revision} · {row.task_state.replaceAll("_", " ")}
    <p className="sp-note">{row.active ? "Active task" : "Ended task"} · {row.started_at ? "Engine start reported"
      : row.claimed_at ? "Dispatch claimed · engine start unconfirmed" : "No dispatch claim reported"}</p>
    {row.stale && !row.started_at && row.active && <p className="sp-note">The original revision is no longer current. New dispatch is blocked.</p>}
    <a href={routeHref({ name: "crew", tab: "activity", task: row.task_id, repo: project })} onClick={onNavigate}>View Crew task {row.task_id}</a>
  </div>;
}
