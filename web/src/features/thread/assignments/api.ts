import { request } from "../../../api/client";
import type { SessionPlanAssignment } from "../../../generated/SessionPlanAssignment";

export function readAssignments(threadId: string, signal: AbortSignal) {
  return request<SessionPlanAssignment[]>("GET", `/api/threads/${encodeURIComponent(threadId)}/session-plan/assignments`, undefined, signal);
}
