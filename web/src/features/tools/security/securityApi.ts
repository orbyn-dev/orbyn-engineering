import { ApiFailure, request } from "../../../api/client";

export { ApiFailure };

export type SecurityFindingSeverity = "critical" | "high" | "medium" | "low" | "info";

export type SecurityFindingDisposition = "open" | "dismissed";

export type SecurityReviewStatus = "completed" | "partial" | "cancelled" | "unavailable";

export interface SecurityReviewScopeRequest {
  project_id: string;
  selected_paths: string[];
}

export interface SecurityReviewOmittedFile {
  path: string;
  reason: string;
}

export interface SecurityReviewPreviewFile {
  path: string;
  redacted_preview: string;
  redacted_count: number;
}

export interface SecurityReviewPreview {
  project_id: string;
  project_name: string;
  base_ref: string;
  head_sha: string;
  available_files: string[];
  selected_files: SecurityReviewPreviewFile[];
  omitted_files: SecurityReviewOmittedFile[];
  provider_name: string;
  model_name: string;
  destination_summary: string;
  retention_terms: string;
  cost_estimate: string | null;
  snapshot_digest: string;
}

export interface StartSecurityReviewRequest {
  project_id: string;
  selected_paths: string[];
  snapshot_digest: string;
  confirmed: boolean;
  idempotency_key: string;
}

export interface SecurityReviewFinding {
  id: string;
  severity: SecurityFindingSeverity;
  title: string;
  impact: string;
  path: string;
  line: number | null;
  redacted_evidence: string;
  confidence: string;
  suggested_fix: string;
  source: string;
  disposition: SecurityFindingDisposition;
}

export interface SecurityReviewReport {
  id: string;
  project_id: string;
  project_name: string;
  reviewed_head_sha: string;
  current_head_sha: string | null;
  stale: boolean;
  provider_name: string;
  model_name: string;
  created_at: string;
  retention_days: number;
  status: SecurityReviewStatus;
  reviewed_files: string[];
  omitted_files: SecurityReviewOmittedFile[];
  findings: SecurityReviewFinding[];
  summary: string;
}

export interface SecurityReviewSummary {
  id: string;
  project_id: string;
  reviewed_head_sha: string;
  status: SecurityReviewStatus;
  created_at: string;
  finding_count: number;
  stale: boolean;
}

export interface UpdateFindingDispositionRequest {
  disposition: SecurityFindingDisposition;
}

const PRIVATE_OPTIONS = { priority: "foreground" as const, fresh: true };

export const securityApi = {
  previewScope(
    projectId: string,
    selectedPaths: string[],
    signal?: AbortSignal,
  ): Promise<SecurityReviewPreview> {
    const body: SecurityReviewScopeRequest = {
      project_id: projectId,
      selected_paths: selectedPaths,
    };
    return request<SecurityReviewPreview>(
      "POST",
      `/api/projects/${encodeURIComponent(projectId)}/security-reviews/preview`,
      body,
      signal,
      PRIVATE_OPTIONS,
    );
  },

  listReports(projectId: string, signal?: AbortSignal): Promise<SecurityReviewSummary[]> {
    return request<SecurityReviewSummary[]>(
      "GET",
      `/api/projects/${encodeURIComponent(projectId)}/security-reviews`,
      undefined,
      signal,
      PRIVATE_OPTIONS,
    );
  },

  startReview(
    body: StartSecurityReviewRequest,
    signal?: AbortSignal,
  ): Promise<SecurityReviewReport> {
    return request<SecurityReviewReport>(
      "POST",
      `/api/projects/${encodeURIComponent(body.project_id)}/security-reviews`,
      body,
      signal,
      PRIVATE_OPTIONS,
    );
  },

  getReport(
    projectId: string,
    reportId: string,
    signal?: AbortSignal,
  ): Promise<SecurityReviewReport> {
    return request<SecurityReviewReport>(
      "GET",
      `/api/projects/${encodeURIComponent(projectId)}/security-reviews/${encodeURIComponent(reportId)}`,
      undefined,
      signal,
      PRIVATE_OPTIONS,
    );
  },

  deleteReport(projectId: string, reportId: string, signal?: AbortSignal): Promise<void> {
    return request<void>(
      "DELETE",
      `/api/projects/${encodeURIComponent(projectId)}/security-reviews/${encodeURIComponent(reportId)}`,
      undefined,
      signal,
      PRIVATE_OPTIONS,
    );
  },

  updateFindingDisposition(
    projectId: string,
    reportId: string,
    findingId: string,
    disposition: SecurityFindingDisposition,
    signal?: AbortSignal,
  ): Promise<SecurityReviewFinding> {
    const body: UpdateFindingDispositionRequest = { disposition };
    return request<SecurityReviewFinding>(
      "PATCH",
      `/api/projects/${encodeURIComponent(projectId)}/security-reviews/${encodeURIComponent(reportId)}/findings/${encodeURIComponent(findingId)}`,
      body,
      signal,
      PRIVATE_OPTIONS,
    );
  },
};
