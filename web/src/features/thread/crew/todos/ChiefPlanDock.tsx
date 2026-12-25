import { useMemo } from "react";
import type { SessionPlan } from "../../../../generated/SessionPlan";
import { useSessionPlan } from "../../session/reads/useSessionPlan";
import { useThreadLogs } from "../../../../product/state/threadLogs";
import { useWorkspace } from "../../../../product/state/workspace";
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

/**
 * One composer-tucked To-do pill for Solo and Chief threads. The live provider plan is shown
 * while present; the attached SessionPlan is the fallback and still owns the workflow actions.
 * Live and attached plans stay separate records and are never merged.
 */
export function ChiefPlanDock({ threadId }: { threadId: string }) {
  const projectId = useWorkspace((state) => state.threads[threadId]?.project_id ?? null);
  const read = useSessionPlan(threadId, projectId);
  const logItems = useThreadLogs((state) => state.logs[threadId]?.items);
  const liveSteps = useMemo(
    () => latestLivePlan(logItems).map((step) => ({ text: step.text, status: step.status ?? null })),
    [logItems],
  );
  const attachedSteps = useMemo(() => planTodoSteps(read.data?.plan), [read.data]);
  const steps = liveSteps.length > 0 ? liveSteps : attachedSteps;
  const plan = read.data?.plan ?? null;
  if (steps.length === 0) return null;
  const actions =
    plan && plan.steps.length > 0 && projectId ? (
      <WorkflowPlanActions threadId={threadId} projectId={projectId} plan={plan} showingLiveSteps={liveSteps.length > 0} />
    ) : null;
  return (
    <div className="crew-chief-plan">
      {actions ? <div className="crew-chief-plan-actions">{actions}</div> : null}
      <ToDoDock steps={steps} title="To-dos" />
    </div>
  );
}
