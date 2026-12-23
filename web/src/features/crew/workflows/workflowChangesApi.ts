/** Typed HTTP client for conversational workflow change proposals (#4575). */
import { ApiFailure, request } from "../../../api/client";

const q = encodeURIComponent;
const basePath = (projectId: string) => `/api/crew/projects/${q(projectId)}/workflow-changes`;

export type ProposalSourceOrigin = "human_chat" | "issue_content" | "untrusted_external";

export interface WorkflowChangePatch {
  max_concurrent_workers?: number | null;
  max_active_computers?: number | null;
  max_cost_micros?: number | null;
  permitted_models?: string[] | null;
  scope_summary?: string | null;
}

export interface WorkflowChangeFieldDiff {
  field: string;
  current_value: string;
  proposed_value: string;
}

export type ChangeProposalState =
  | { status: "pending" }
  | { status: "applied"; applied_revision: number; undo_token: string }
  | { status: "rejected" }
  | { status: "undone"; undo_revision: number }
  | { status: "expired" };

export interface WorkflowChangeProposal {
  proposal_id: string;
  project_id: string;
  source_origin: ProposalSourceOrigin;
  base_revision: number;
  timezone: string;
  expires_at_utc_ms: number;
  reason: string;
  patch: WorkflowChangePatch;
  diff: WorkflowChangeFieldDiff[];
  affected_runs: string[];
  state: ChangeProposalState;
}

export interface AppliedChangeReceipt {
  proposal_id: string;
  applied_revision: number;
  undo_token: string;
}

export interface UndoneChangeReceipt {
  proposal_id: string;
  undo_revision: number;
}

export interface OperatingWindowBudget {
  window_id: string;
  window_start_utc_ms: number;
  window_end_utc_ms: number;
  timezone: string;
  max_concurrent_workers: number;
  max_active_computers: number;
  max_input_tokens: number;
  max_output_tokens: number;
  max_cost_micros?: number | null;
}

export interface WindowOverride {
  override_id: string;
  expires_at_utc_ms: number;
  max_concurrent_workers?: number | null;
  max_active_computers?: number | null;
  max_input_tokens?: number | null;
  max_output_tokens?: number | null;
  max_cost_micros?: number | null;
  reason: string;
}

export interface WorkflowChangeConfigSnapshot {
  revision: number;
  permitted_models: string[];
  scope_summary: string;
  effective_budget: OperatingWindowBudget;
  active_override: WindowOverride | null;
}

export interface PreviewWorkflowChangeRequest {
  raw_request_text?: string;
  patch?: WorkflowChangePatch;
  timezone?: string;
  expires_at_utc_ms?: number;
  reason?: string;
  affected_runs?: string[];
}

export function readWorkflowChangeSnapshot(
  projectId: string,
  signal?: AbortSignal,
): Promise<WorkflowChangeConfigSnapshot> {
  return request<WorkflowChangeConfigSnapshot>("GET", `${basePath(projectId)}/snapshot`, undefined, signal);
}

export function previewWorkflowChange(
  projectId: string,
  body: PreviewWorkflowChangeRequest,
): Promise<WorkflowChangeProposal> {
  return request<WorkflowChangeProposal>("POST", `${basePath(projectId)}/preview`, body);
}

export function applyWorkflowChange(
  projectId: string,
  proposalId: string,
  expectedBaseRevision: number,
): Promise<AppliedChangeReceipt> {
  return request<AppliedChangeReceipt>(
    "POST",
    `${basePath(projectId)}/${q(proposalId)}/apply`,
    { expected_base_revision: expectedBaseRevision },
  );
}

export function rejectWorkflowChange(
  projectId: string,
  proposalId: string,
): Promise<WorkflowChangeProposal> {
  return request<WorkflowChangeProposal>(
    "POST",
    `${basePath(projectId)}/${q(proposalId)}/reject`,
    {},
  );
}

export function undoWorkflowChange(
  projectId: string,
  proposalId: string,
  expectedRevision: number,
  undoToken: string,
): Promise<UndoneChangeReceipt> {
  return request<UndoneChangeReceipt>(
    "POST",
    `${basePath(projectId)}/${q(proposalId)}/undo`,
    { expected_revision: expectedRevision, undo_token: undoToken },
  );
}

export function workflowChangeErrorCopy(error: unknown): string {
  if (error instanceof ApiFailure) {
    switch (error.code) {
      case "stale_proposal_revision":
        return "Settings changed since this preview (stale revision). Preview again before applying.";
      case "unauthorized_expansion_forbidden":
        return error.message || "This change exceeds the project's policy cap.";
      case "untrusted_source_forbidden":
        return "Workflow changes can only be proposed from human chat.";
      case "proposal_expired":
        return "This workflow change proposal has expired. Request a new preview.";
      case "invalid_undo_token":
        return "Undo token is no longer valid for this proposal.";
      case "secret_refused":
        return "Remove secrets from the workflow change request and try again.";
      case "person_actor_required":
      case "person_required":
        return error.message || "This action needs the person at the desktop app.";
      case "local_only":
        return error.message || "Do this from the computer the app runs on.";
      default:
        return error.message || "Couldn't complete the workflow change.";
    }
  }
  if (error instanceof Error && error.message) return error.message;
  return "Couldn't complete the workflow change.";
}
