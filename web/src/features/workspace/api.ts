// The one door this feature uses to reach the API client. Named operations and
// hooks live here; no file in the feature calls the transport directly.
import { request } from "../../api/client";
import type { SessionPlanSummary } from "../../generated/SessionPlanSummary";
import type { ProjectScopeCatalog } from "../../generated/ProjectScopeCatalog";

/** The device's plain preference rows. Reads made together share one request. */
export { readPreferences } from "../../api/preferences";

export function queryProjectScopes(body: unknown, signal?: AbortSignal) {
  return request<ProjectScopeCatalog>("POST", "/api/settings/project-scopes", body, signal);
}

export const projectSessionPlans = (projectId: string, signal: AbortSignal) =>
  request<SessionPlanSummary[]>("GET", `/api/projects/${encodeURIComponent(projectId)}/session-plans`, undefined, signal);

export { api } from "../../api/client";
export { pullsApi } from "../../api/pulls";
export { inDesktopApp, readShellStatus } from "../../api/shell";

/** Local search stays in the request body. A selection is always checked against the current revision. */
export const searchPlanSteps = (id: string, body: import("../../generated/SessionPlanStepSearch").SessionPlanStepSearch, signal: AbortSignal) =>
  request<import("../../generated/SessionPlanStepResults").SessionPlanStepResults>(
    "POST", `/api/projects/${encodeURIComponent(id)}/session-plans/search`, body, signal, { share: true, fresh: true },
  );
