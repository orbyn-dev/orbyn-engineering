import { useEffect, useMemo } from "react";
import type { SessionPlan } from "../../../../generated/SessionPlan";
import { AWAKE, topics } from "../../../../lib/dataRefresh";
import { useAsync } from "../../../../lib/useAsync";
import { useThreadLogs } from "../../../../product/state/threadLogs";
import { useWorkspace } from "../../../../product/state/workspace";
import { onSessionPlanChanged, readSessionPlan } from "../../api";
import { WorkflowPlanActions } from "../../../crew";
import { ToDoDock, type TodoStep } from "./ToDoDock";
import { latestLivePlan } from "./livePlan";
import "./todos.css";

/** Converts the attached SessionPlan's steps into the dock's to-do list, keeping source order. */
export function planTodoSteps(plan: SessionPlan | null | undefined): TodoStep[] {
  if (!plan) return [];
  return plan.steps.map((step) => {
    const rawDetail = step.evidence?.trim() || step.acceptance?.trim() || "";
    const detail = rawDetail && rawDetail !== step.title.trim() ? rawDetail : undefined;
    return {
      id: step.id,
      text: step.title,
      ...(step.owner_bot ? { owner: step.owner_bot } : {}),
      ...(detail ? { detail } : {}),
      status: step.completed ? "completed" : (step.status ?? "pending"),
    };
  });
}

export interface ChiefPlanData {
  steps: TodoStep[];
  plan: SessionPlan | null;
  projectId: string | null;
  showingLiveSteps: boolean;
}

export function useChiefPlanData(threadId: string): ChiefPlanData {
  const read = useAsync(
    "crew-plan:" + threadId,
    (signal, context) => readSessionPlan(threadId, signal, { share: !context.background && !context.force }),
    { refreshOn: topics(AWAKE, "session-plan:" + threadId) },
  );
  const reload = read.reloadNow;
  useEffect(() => {
    return onSessionPlanChanged((id) => {
      if (id === threadId) void reload();
    });
  }, [threadId, reload]);
  const logItems = useThreadLogs((state) => state.logs[threadId]?.items);
  const liveSteps = useMemo(
    () => latestLivePlan(logItems).map((step) => ({ text: step.text, status: step.status ?? null })),
    [logItems],
  );
  const attachedSteps = useMemo(() => planTodoSteps(read.data?.plan), [read.data]);
  const steps = liveSteps.length > 0 ? liveSteps : attachedSteps;
  const plan = read.data?.plan ?? null;
  const projectId = useWorkspace((state) => state.threads[threadId]?.project_id ?? null);
  return { steps, plan, projectId, showingLiveSteps: liveSteps.length > 0 };
}

export function ChiefPlanDockView({
  threadId,
  steps,
  plan,
  projectId,
  showingLiveSteps,
  embedded = false,
  defaultExpanded = false,
}: ChiefPlanData & {
  threadId: string;
  embedded?: boolean;
  defaultExpanded?: boolean;
}) {
  if (steps.length === 0) return null;
  const actions =
    plan && plan.steps.length > 0 && projectId ? (
      <WorkflowPlanActions threadId={threadId} projectId={projectId} plan={plan} showingLiveSteps={showingLiveSteps} />
    ) : null;
  return (
    <div className={embedded ? "crew-chief-plan is-embedded" : "crew-chief-plan"}>
      <ToDoDock steps={steps} title="To-dos" defaultExpanded={defaultExpanded} />
      {actions ? <div className="crew-chief-plan-actions">{actions}</div> : null}
    </div>
  );
}

/**
 * One composer-tucked To-do pill for Solo and Chief threads. The live provider plan is shown
 * while present; the attached SessionPlan is the fallback and still owns the workflow actions.
 * Live and attached plans stay separate records and are never merged.
 */
export function ChiefPlanDock({ threadId }: { threadId: string }) {
  const data = useChiefPlanData(threadId);
  return <ChiefPlanDockView threadId={threadId} {...data} />;
}
