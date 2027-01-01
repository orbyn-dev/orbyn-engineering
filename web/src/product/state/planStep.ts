import { create } from "zustand";
import { NETWORK_ERROR } from "../../api/client";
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

/** Keep an already-opened target eligible across transient transport failures when workspace scope is intact. */
export function retainedPlanThread(state: ReturnType<typeof useWorkspace.getState>, id: string, projectId: string) {
  const direct = eligiblePlanThread(state, id);
  if (direct) return direct;
  const catalog = state.threadIds[projectId];
  if (!catalog) return null;
  const failures = [state.projects.error, catalog.error].filter((error) => error !== null);
  if (!failures.length || !failures.every((error) => error.status === 0 && error.code === NETWORK_ERROR)) return null;
  return eligiblePlanThread({
    ...state,
    projects: { ...state.projects, error: null },
    threadIds: { ...state.threadIds, [projectId]: { ...catalog, error: null } },
  }, id);
}

/** Block writes while disconnected or before a search-opened target passes live workspace eligibility. */
export function planWriteBlockReason(
  threadId: string,
  target?: PlanStepTarget | null,
  state = useWorkspace.getState(),
  kind = connectionKind(useConnection.getState()),
): string | null {
  if (kind === "offline") return "You're offline. Reconnect before saving.";
  if (kind === "service-down") return "Can't reach the Orbyn service. Reconnect before saving.";
  if (target && (useConnection.getState().remote || eligiblePlanThread(state, threadId) !== target.projectId)) {
    return "Reconnecting… wait for workspace sync before saving.";
  }
  return null;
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
