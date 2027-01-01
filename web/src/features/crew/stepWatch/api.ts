import { request } from "../../../api/client";
import type { StartStepWatch } from "../../../generated/StartStepWatch";
import type { ReviewStepWatch } from "../../../generated/ReviewStepWatch";
import type { StepWatch } from "../../../generated/StepWatch";
import type { SessionPlanState } from "../../../generated/SessionPlanState";

export type WatchTarget = Pick<StepWatch, "project_id" | "thread_id" | "repo_id" | "number"> & {
  /** Thread wire `repo_id`: `null` omits `?repo_id=`, a string sends `?repo_id=`, `undefined` falls back to `project === repo`. */
  wireRepoId?: string | null;
};
const q = encodeURIComponent;
const query = (project: string, repo: string, wireRepoId?: string | null) =>
  wireRepoId !== undefined ? (wireRepoId === null ? "" : `?repo_id=${q(wireRepoId)}`) : (project === repo ? "" : `?repo_id=${q(repo)}`);
function path(target: WatchTarget, suffix = "") {
  return `/api/threads/${q(target.thread_id)}/pulls/${target.number}/step-watch${suffix}${query(target.project_id, target.repo_id, target.wireRepoId)}`;
}

export const stepWatchApi = {
  plan: (thread: string, signal?: AbortSignal) =>
    request<SessionPlanState>("GET", `/api/threads/${q(thread)}/session-plan`, undefined, signal),
  project: (project: string, signal: AbortSignal) =>
    request<StepWatch[]>("GET", `/api/projects/${q(project)}/step-watches`, undefined, signal),
  thread: (thread: string, project: string, repo: string, signal: AbortSignal, wireRepoId?: string | null) =>
    request<StepWatch[]>("GET", `/api/threads/${q(thread)}/step-watches${query(project, repo, wireRepoId)}`, undefined, signal),
  needs: (signal: AbortSignal) =>
    request<StepWatch[]>("GET", "/api/step-watches/needs-you", undefined, signal),
  start: (target: WatchTarget, body: StartStepWatch) => request<StepWatch>("POST", path(target), body),
  stop: (target: WatchTarget) => request<void>("DELETE", path(target)),
  review: (target: WatchTarget, body: ReviewStepWatch) => request<StepWatch>("POST", path(target, "/review"), body),
};
