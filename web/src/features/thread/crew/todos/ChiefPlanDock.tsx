import { useEffect, useMemo } from "react";
import type { SessionPlan } from "../../../../generated/SessionPlan";
import { registerView } from "../../../../product/kernel/contributions";
import { AWAKE, topics } from "../../../../lib/dataRefresh";
import { useAsync } from "../../../../lib/useAsync";
import { useWorkspace } from "../../../../product/state/workspace";
import { onSessionPlanChanged, readSessionPlan } from "../../api";
import { WorkflowPlanActions } from "../../../crew";
import { ToDoDock, type TodoStep } from "./ToDoDock";
import "./todos.css";

export const CHIEF_PLAN_VIEW_ID = "thread.chief-plan.v1";

/** Converts the attached SessionPlan's steps into the dock's to-do list, keeping source order. */
export function planTodoSteps(plan: SessionPlan | null | undefined): TodoStep[] {
  if (!plan) return [];
  return plan.steps.map((step) => ({
    text: step.title,
    status: step.completed ? "completed" : (step.status ?? "pending"),
  }));
}

/** The Chief's attached plan above the Chief composer; absent or empty plans reserve no space. */
export function ChiefPlanDock({ threadId }: { threadId: string }) {
  const read = useAsync(
    "crew-plan:" + threadId,
    (signal) => readSessionPlan(threadId, signal),
    { refreshOn: topics(AWAKE, "session-plan:" + threadId) },
  );
  const reload = read.reloadNow;
  useEffect(() => {
    return onSessionPlanChanged((id) => {
      if (id === threadId) void reload();
    });
  }, [threadId, reload]);
  const steps = useMemo(() => planTodoSteps(read.data?.plan), [read.data]);
  const plan = read.data?.plan ?? null;
  const projectId = useWorkspace((state) => state.threads[threadId]?.project_id ?? null);
  return (
    <>
      <ToDoDock steps={steps} title="To-dos" />
      {plan && plan.steps.length > 0 && projectId ? <WorkflowPlanActions threadId={threadId} projectId={projectId} plan={plan} /> : null}
    </>
  );
}

// The existing dock is the compiled contribution for the stable Kernel view id.
registerView(CHIEF_PLAN_VIEW_ID, ChiefPlanDock);
