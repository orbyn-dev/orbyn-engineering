/** The one door the workflows UI uses to reach the API: project list and Person delete only (W2 R17). */
import { ApiFailure, request } from "../../../api/client";
import type { CrewWorkflowsResponse } from "../../../generated/CrewWorkflowsResponse";
import { deleteFailureCopy, readWorkflowsResponse, type WorkflowView } from "./workflowContract";

const q = encodeURIComponent;
const workflowsPath = (projectId: string) => `/api/crew/projects/${q(projectId)}/workflows`;

/** GET /api/crew/projects/{id}/workflows — Local; project-level, no goal or thread required. */
export async function readWorkflows(projectId: string, signal?: AbortSignal): Promise<{ project_id: string; workflows: WorkflowView[] }> {
  const raw = await request<CrewWorkflowsResponse>("GET", workflowsPath(projectId), undefined, signal);
  return readWorkflowsResponse(raw, projectId);
}

/** DELETE /api/crew/projects/{id}/workflows/{workflow_id} — Person, local-only; 200 null, 404 second delete. */
export async function deleteWorkflow(projectId: string, workflowId: string): Promise<void> {
  try {
    await request<unknown>("DELETE", `${workflowsPath(projectId)}/${encodeURIComponent(workflowId)}`);
  } catch (error) {
    if (error instanceof ApiFailure) throw deleteFailureCopy(error);
    throw error;
  }
}
