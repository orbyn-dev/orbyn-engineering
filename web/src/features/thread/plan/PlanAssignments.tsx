import { useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import type { SessionPlanAssignment } from "../../../generated/SessionPlanAssignment";
import type { SessionPlanState } from "../../../generated/SessionPlanState";
import { fullTime } from "../../../lib/format";
import { useAsync } from "../../../lib/useAsync";
import { routeHref } from "../../../product/state/route";
import { useVisibleProjects, useWorkspace } from "../../../product/state/workspace";
import { Button } from "../../../ui/controls";
import { useCrewFlag } from "../../crew";
import { readAssignments } from "../../../api/endpoints/threads";
import { PlanHandoff, type HandoffReceipt } from "./PlanHandoff";

export type StepOwnership =
  | { status: "unavailable" | "checking" }
  | { status: "ready"; active: SessionPlanAssignment[]; revision: number; project: string; onNavigate(): void };

interface Props {
  summary?(ownership: StepOwnership): ReactNode;
  threadId: string;
  current: SessionPlanState;
  canWrite: boolean;
  detaching?: boolean;
  onNavigate(): void;
  onHandoffChange?(open: boolean): void;
  onLatest(next: SessionPlanState): void;
  restoreHandoffFocus?: boolean;
  onHandoffFocusRestored?(outcome: "restored" | "unavailable"): void;
}

export function PlanAssignments(props: Props) {
  const enabled = useCrewFlag();
  const [receipt, setReceipt] = useState<HandoffReceipt | null>(null);
  const [selected, setSelected] = useState<{ scope: string; id: string } | null>(null);
  const thread = useWorkspace((state) => state.threads[props.threadId]);
  const failed = useWorkspace((state) => state.projects.error);
  const project = useVisibleProjects()?.find((item) => item.id === thread?.project_id);
  const projectId = enabled && !failed && project?.trusted && !thread?.project_removed && props.current.revision
    ? project.id : null;
  const scope = JSON.stringify([props.threadId, projectId, props.current.plan?.id]);
  return <>
    <AssignmentList {...props} choice={selected?.scope === scope ? selected.id : undefined}
      choose={(id) => { setReceipt(null); setSelected({ scope, id }); }} onReceipt={setReceipt}
      project={projectId} key={JSON.stringify([props.threadId, props.current.revision, props.detaching])} />
    {!props.detaching && props.canWrite && projectId && receipt?.project === projectId && receipt.threadId === props.threadId &&
      receipt.planId === props.current.plan?.id && receipt.revision === props.current.revision && <div role="status">
        {receipt.state === "running" ? "Crew started." : receipt.state === "failed" ? "Crew task could not start." : "Task assigned to Crew."}
        {" "}{receipt.step} · <a href={routeHref({ name: "crew", tab: "activity", task: receipt.taskId, repo: projectId })}
          onClick={props.onNavigate}>Open on the board</a>
      </div>}
  </>;
}

function AssignmentList({ threadId, project, summary, current, detaching, canWrite, onNavigate, onLatest, onHandoffChange, restoreHandoffFocus, onHandoffFocusRestored, choice, choose, onReceipt }: Props & {
  onReceipt(receipt: HandoffReceipt): void;
  project: string | null; choice: string | undefined; choose(id: string): void;
}) {
  // A trust change must hide prior results immediately without remounting the focused checklist.
  const scope = useMemo(() => ({ threadId, project }), [threadId, project]);
  const read = useAsync(JSON.stringify(["assignments", threadId, project]), async (signal) => ({
    scope, rows: project ? await readAssignments(threadId, signal) : [],
  }), { enabled: !!project, fresh: true, keepOnManual: true });
  const data = read.data?.scope === scope ? read.data.rows : null;
  const rows = data ?? [];
  const { plan, revision } = current;
  const outstanding = rows.filter((row) => row.active && row.plan_id === plan?.id);
  const ready = !!data && read.status === "ready" && !read.refreshing;
  const checking = read.refreshing || read.status === "loading" || (read.status === "ready" && !data);
  const retryRef = useRef<HTMLButtonElement>(null);
  const willRenderHandoff = Boolean(project && !detaching && canWrite && plan && data);
  useLayoutEffect(() => {
    if (!restoreHandoffFocus || willRenderHandoff) return;
    if (project && checking) return;
    const active = document.activeElement;
    const nowhereOrDialog =
      !active || active === document.body || active === document.documentElement || active.tagName === "DIALOG";
    if (!nowhereOrDialog) {
      onHandoffFocusRestored?.("restored");
      return;
    }
    if (read.status === "error" && retryRef.current && !retryRef.current.disabled) {
      retryRef.current.focus({ preventScroll: true });
      onHandoffFocusRestored?.("restored");
      return;
    }
    onHandoffFocusRestored?.("unavailable");
  }, [restoreHandoffFocus, willRenderHandoff, project, checking, read.status, onHandoffFocusRestored]);
  return <>
    {summary?.(project && ready
      ? { status: "ready", active: outstanding, revision, project, onNavigate }
      : { status: project && checking ? "checking" : "unavailable" })}
    {project && <>
      {read.status === "loading" && <p role="status">Checking Crew handoffs…</p>}
      {read.status === "error" && <p role="alert">Couldn’t check Crew handoffs. {detaching && "Outstanding work may continue. "}
        <Button ref={retryRef} small onClick={read.reloadNow}>Retry handoffs</Button>
      </p>}
      {detaching && outstanding.length > 0 && <p role="alert">
        {outstanding.length} active Crew {outstanding.length === 1 ? "task" : "tasks"} linked; detaching won’t cancel running work.
      </p>}
      {!detaching && rows.length > 0 && <section className="sp-stack" aria-label="Crew handoffs">
        <div className="sp-line"><strong>Crew handoffs</strong><Button small disabled={read.refreshing} onClick={read.reloadNow}>Refresh handoffs</Button></div>
        <p className="sp-note">Dispatch and acceptance don’t mark a step verified.</p>
        {rows.map((row) => <Assignment key={row.task_id} row={row} current={current} project={project} onNavigate={onNavigate} />)}
      </section>}
      {!detaching && canWrite && plan && data && <PlanHandoff onHandoffChange={onHandoffChange} restoreFocus={restoreHandoffFocus} onFocusRestored={onHandoffFocusRestored} choice={choice} choose={choose} threadId={threadId} plan={plan} revision={revision}
        onLatest={(latest) => {
          if (latest.revision === revision) void read.reloadNow();
          onLatest(latest);
        }} active={outstanding} ready={ready} onCreated={(receipt) => {
          onReceipt(receipt);
          if (receipt.revision === revision) void read.reloadNow();
        }} />}
    </>}
  </>;
}

function WorkerReceipt({ row }: { row: SessionPlanAssignment }) {
  const accepted = row.accepted_at;
  if (typeof accepted !== "string" || !Number.isFinite(Date.parse(accepted))) {
    return <p className="sp-note">Worker acceptance unconfirmed</p>;
  }
  return <p className="sp-note">Worker accepted revision {row.revision} · <time dateTime={accepted}>{fullTime(accepted)}</time></p>;
}

export function StepOwner({ ownership, stepId }: { ownership: StepOwnership; stepId: string }) {
  if (ownership.status !== "ready") return <p className="sp-note">
    {ownership.status === "checking" ? "Checking Crew ownership…" : "Crew ownership unavailable"}
  </p>;
  const assignments = ownership.active.filter((row) => row.step_id === stepId);
  if (!assignments.length) return <p className="sp-note">No active Crew handoff</p>;
  return <>{assignments.map((row) => {
    const earlier = row.stale || row.revision !== ownership.revision;
    return <div key={row.task_id}>
      <a onClick={ownership.onNavigate} href={routeHref({ name: "crew", tab: "activity", task: row.task_id, repo: ownership.project })}>
        Assigned to Crew · Revision {row.revision}{earlier && " (earlier revision)"}
      </a>
      <WorkerReceipt row={row} />
      {earlier && <p className="sp-note">This handoff used the earlier step details.</p>}
    </div>;
  })}</>;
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
    <WorkerReceipt row={row} />
    {row.stale && !row.started_at && row.active && <p className="sp-note">Outdated revision; new dispatch is blocked.</p>}
    <a href={routeHref({ name: "crew", tab: "activity", task: row.task_id, repo: project })} onClick={onNavigate}>View Crew task {row.task_id}</a>
  </div>;
}
