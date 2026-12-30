import { ApiFailure, type SecurityReviewReport, type SecurityReviewSummary } from "./securityApi";

export const EMPTY_PATHS: string[] = [];
export const ACCESS_UNAVAILABLE_MESSAGE = "Access to this project is unavailable.";
export const ACCESS_REVOKED_MESSAGE = "Access to this project was revoked.";

export function makeIdempotencyKey(): string {
  if (typeof crypto !== "undefined" && typeof crypto.randomUUID === "function") {
    return crypto.randomUUID();
  }
  return `psr-${Date.now()}-${Math.random().toString(36).slice(2, 10)}`;
}

export function errorMessage(error: unknown): string {
  if (error instanceof ApiFailure) return error.message;
  if (error instanceof Error) return error.message;
  return "Request failed.";
}

export function isAccessLoss(error: unknown): boolean {
  return error instanceof ApiFailure && (error.status === 401 || error.status === 403);
}

export function normalizeSummaries(raw: unknown): SecurityReviewSummary[] {
  if (!Array.isArray(raw)) return [];
  return raw.filter((item): item is SecurityReviewSummary => {
    if (typeof item !== "object" || item === null) return false;
    const record = item as Record<string, unknown>;
    return (
      typeof record.id === "string" &&
      typeof record.status === "string" &&
      typeof record.finding_count === "number"
    );
  });
}

export function formatSummarySha(sha: unknown): string {
  return typeof sha === "string" && sha.length > 0 ? sha.slice(0, 10) : "—";
}

export function togglePathSelection(prev: string[], path: string): string[] {
  const next = prev.includes(path) ? prev.filter((p) => p !== path) : [...prev, path].sort();
  return next.length === 0 ? EMPTY_PATHS : next;
}

export function reportSummaryFromReport(report: SecurityReviewReport): SecurityReviewSummary {
  return {
    id: report.id,
    project_id: report.project_id,
    reviewed_head_sha: report.reviewed_head_sha,
    status: report.status,
    created_at: report.created_at,
    finding_count: Array.isArray(report.findings) ? report.findings.length : 0,
    stale: report.stale,
  };
}
