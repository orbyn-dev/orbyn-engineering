import { create } from "zustand";
import type { SessionPlanStepMatch } from "../../generated/SessionPlanStepMatch";
import { connectionKind, useConnection } from "./connection";
import { navigate, parseRoute } from "./route";
import { useWorkspace } from "./workspace";

export type PlanStepTarget = Pick<SessionPlanStepMatch, "thread_id" | "plan_id" | "revision" | "step_id"> & { projectId: string };

/** A transient destination. Neither the search text nor the step text enters navigation history. */
export const usePlanStepTarget = create<PlanStepTarget | null>(() => null);

export function eligiblePlanThread(state: ReturnType<typeof useWorkspace.getState>, id: string) {
  const thread = state.threads[id];
  if (!thread || thread.scratch || thread.project_removed || thread.lifecycle?.archived_at || thread.lifecycle?.parent_thread_id) return null;
  const project = state.projects.data?.find((item) => item.id === thread.project_id);
  const catalog = state.threadIds[thread.project_id];
  if (!project?.trusted || project.library || project.scratch || project.path === state.managed.data?.library?.path ||
      state.projects.error || catalog?.error || catalog?.loading || !catalog?.data?.includes(id)) return null;
  return project.id;
}

export function openPlanStep(source: string, projectId: string, match: SessionPlanStepMatch) {
  const route = parseRoute(window.location.hash);
  const state = useWorkspace.getState();
  const connection = useConnection.getState();
  if (route.name !== "thread" || route.id !== source || connection.remote || connectionKind(connection) ||
      eligiblePlanThread(state, source) !== projectId || eligiblePlanThread(state, match.thread_id) !== projectId) return false;
  navigate({ name: "thread", id: match.thread_id });
  const next = parseRoute(window.location.hash);
  if (next.name !== "thread" || next.id !== match.thread_id) return false;
  const { thread_id, plan_id, revision, step_id } = match;
  const target = { projectId, thread_id, plan_id, revision, step_id };
  usePlanStepTarget.setState(target, true);
  const leave = () => {
    const route = parseRoute(window.location.hash);
    if (route.name !== "thread" || route.id !== thread_id) usePlanStepTarget.setState(null, true);
  };
  window.addEventListener("hashchange", leave);
  const unsubscribe = usePlanStepTarget.subscribe((value) => {
    if (value === target) return;
    window.removeEventListener("hashchange", leave);
    unsubscribe();
  });
  return true;
}
