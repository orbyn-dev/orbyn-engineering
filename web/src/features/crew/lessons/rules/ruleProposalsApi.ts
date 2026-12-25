// Reviewable project rule proposals API client (#4578).
// The list read is Local and Preview-gated; every mutation (propose, approve, reject, disable) is
// Person-class and sends `x-orbyn-person` via `request()` + `PERSON_ROUTES`.
import { ApiFailure, request } from "../../../../api/client";

export type ProposedRuleState = "pending_review" | "approved" | "rejected" | "retired";

export interface ProjectRuleProposal {
  id: string;
  project_id: string;
  state: ProposedRuleState;
  rev: number;
  scope_pattern: string;
  fingerprint: string;
  rule_text: string;
  source_failure_id: string;
  source_evidence_ref: string;
  human_correction_id: string;
  created_at_ms: number;
  expires_at_ms: number;
  reviewed_by: string | null;
  reviewed_at_ms: number | null;
  superseded_by: string | null;
  resolution_note: string | null;
}

export interface ProjectRuleProposalList {
  project_id: string;
  proposals: ProjectRuleProposal[];
}

export interface ProposeProjectRuleInput {
  source_failure_id: string;
  source_evidence_ref: string;
  human_correction_id: string;
  correction_text: string;
  scope_pattern: string;
  expires_at_ms?: number;
}

const validId = (id: string): boolean => id.length > 0 && id.length <= 160 && /^[A-Za-z0-9:_-][A-Za-z0-9:_.-]*$/.test(id);

const basePath = (projectId: string): string => {
  if (!validId(projectId)) throw new ApiFailure("invalid", "That project’s id is not valid.", 0);
  return `/api/crew/projects/${encodeURIComponent(projectId)}/rule-proposals`;
};

const itemPath = (projectId: string, proposalId: string): string => {
  if (!validId(proposalId)) throw new ApiFailure("invalid", "That rule proposal’s id is not valid.", 0);
  return `${basePath(projectId)}/${encodeURIComponent(proposalId)}`;
};

export const ruleProposalsApi = {
  list: (projectId: string, signal?: AbortSignal) =>
    request<ProjectRuleProposalList>("GET", basePath(projectId), undefined, signal),
  propose: (projectId: string, body: ProposeProjectRuleInput) =>
    request<ProjectRuleProposal>("POST", basePath(projectId), body),
  approve: (projectId: string, proposalId: string, rev: number) =>
    request<ProjectRuleProposal>("POST", `${itemPath(projectId, proposalId)}/approve`, { rev }),
  reject: (projectId: string, proposalId: string, rev: number, reason?: string) =>
    request<ProjectRuleProposal>("POST", `${itemPath(projectId, proposalId)}/reject`, reason ? { rev, reason } : { rev }),
  disable: (projectId: string, proposalId: string, rev: number, reason?: string) =>
    request<ProjectRuleProposal>("POST", `${itemPath(projectId, proposalId)}/disable`, reason ? { rev, reason } : { rev }),
};
