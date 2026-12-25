// The one door this feature uses to reach the API client. Named operations and
// hooks live here; no file in the feature calls the transport directly.
import { ApiFailure, request } from "../../api/client";
import type { FileContent, LocalServer, ProjectFileView, QuestionRequest, ScheduledTask, TerminalInfo, WireThreadEvent } from "../../api/types";

import type { ContinueSessionPlan } from "../../generated/ContinueSessionPlan";
import type { SessionPlanContinuation } from "../../generated/SessionPlanContinuation";
import type { SessionPlanState } from "../../generated/SessionPlanState";
import type { UpdateSessionPlan } from "../../generated/UpdateSessionPlan";

const q = encodeURIComponent;
const sessionPlanPath = (id: string) => `/api/threads/${q(id)}/session-plan`;

export const readSessionPlan = (id: string, signal?: AbortSignal, options?: { share: boolean }) =>
  request<SessionPlanState>("GET", sessionPlanPath(id), undefined, signal, options);

export const readPlanHistory = (id: string, signal?: AbortSignal) =>
  request<SessionPlanState[]>("GET", `${sessionPlanPath(id)}/history`, undefined, signal);

export const readContinuations = (id: string, signal?: AbortSignal) =>
  request<SessionPlanContinuation[]>("GET", `${sessionPlanPath(id)}/continuations`, undefined, signal);

export const continueSessionPlan = (id: string, body: ContinueSessionPlan) =>
  request<SessionPlanContinuation>("POST", `${sessionPlanPath(id)}/continue`, body);

const planListeners = new Set<(id: string) => void>();

export function onSessionPlanChanged(listener: (id: string) => void) {
  planListeners.add(listener);
  return () => { planListeners.delete(listener); };
}

export async function updateSessionPlan(id: string, body: UpdateSessionPlan) {
  try {
    const saved = await request<SessionPlanState>("POST", sessionPlanPath(id), body);
    for (const listener of planListeners) listener(id);
    return saved;
  } catch (error) {
    if (error instanceof ApiFailure && error.status === 409) {
      for (const listener of planListeners) listener(id);
    }
    throw error;
  }
}

export function listScheduledTasks(signal?: AbortSignal) {
  return request<ScheduledTask[]>("GET", "/api/tasks", undefined, signal);
}

export function setScheduledTaskEnabled(taskId: string, enabled: boolean) {
  return request<ScheduledTask>("POST", `/api/tasks/${q(taskId)}/enabled`, { enabled });
}

export function runScheduledTask(taskId: string) {
  return request("POST", `/api/tasks/${q(taskId)}/run`);
}

export function pendingQuestions(threadId: string, signal?: AbortSignal) {
  return request<QuestionRequest[]>("GET", `/api/questions?thread_id=${q(threadId)}&state=pending`, undefined, signal);
}

export function answerQuestion(questionId: string, path: string, body?: unknown) {
  return request("POST", `/api/questions/${q(questionId)}/${path}`, body);
}

/** `repoId` names one repository of a multi-repository thread whose worktree holds `path`; left out, the primary one. */
export function readThreadFile(threadId: string, path: string, signal?: AbortSignal, repoId?: string) {
  return request<FileContent>("GET", `/api/threads/${q(threadId)}/files/content?path=${q(path)}${repoId === undefined ? "" : `&repo_id=${q(repoId)}`}`, undefined, signal);
}

export function saveThreadFile(threadId: string, body: { path: string; content: string; base_revision: string | null }) {
  return request("PUT", `/api/threads/${q(threadId)}/files/content`, body);
}

export function listThreadServers(threadId: string, signal?: AbortSignal) {
  return request<LocalServer[]>("GET", `/api/threads/${q(threadId)}/servers`, undefined, signal);
}

export function stopThreadServer(threadId: string, pid: number) {
  return request<void>("POST", `/api/threads/${q(threadId)}/servers/${pid}/stop`);
}

export function listThreadScripts(threadId: string, signal?: AbortSignal) {
  return request<ProjectFileView>("GET", `/api/threads/${q(threadId)}/scripts`, undefined, signal);
}

export function listTerminals(threadId: string, signal?: AbortSignal) {
  return request<TerminalInfo[]>("GET", `/api/threads/${q(threadId)}/terminals`, undefined, signal);
}

export function pinHandoffConstraint(threadId: string, text: string) {
  return request<WireThreadEvent>("POST", `/api/threads/${q(threadId)}/handoff-pin`, { text });
}

export { ApiFailure, api, attachmentBlob } from "../../api/client";

/** Ignores a 409 stale conflict (e.g. post-steer removal after a concurrent edit). */
export function ignoreStaleConflict(work: Promise<void>): Promise<void> {
  return work.catch((failure: unknown) => {
    const status =
      failure instanceof ApiFailure
        ? failure.status
        : typeof failure === "object" && failure !== null && "status" in failure
          ? failure.status
          : undefined;
    const code =
      failure instanceof ApiFailure
        ? failure.code
        : typeof failure === "object" && failure !== null && "code" in failure
          ? failure.code
          : undefined;
    if (status === 409 && (code === "stale" || !code)) return;
    throw failure;
  });
}
export { pullsApi } from "../../api/pulls";
export { inDesktopApp } from "../../api/shell";

export { readChatHint } from "../../api/endpoints/chatHints";
