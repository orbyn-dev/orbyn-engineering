import { request } from "../../../../api/client";

export interface ToolCallHygieneReport {
  retention_days: number;
  candidate_events: number;
  candidate_items: number;
  reclaimable_bytes: number;
  total_tool_payload_bytes: number;
  protected_active_threads: number;
  deleted_events: number;
  deleted_items: number;
  dry_run: boolean;
}

export const RETENTION_WINDOWS = [7, 30, 90] as const;
export type RetentionWindowDays = (typeof RETENTION_WINDOWS)[number];

export function previewStorageHygiene(
  retentionDays: number,
  signal?: AbortSignal,
): Promise<ToolCallHygieneReport> {
  return request<ToolCallHygieneReport>(
    "GET",
    `/api/diagnostics/storage-hygiene?retention_days=${encodeURIComponent(String(retentionDays))}`,
    undefined,
    signal,
  );
}

export function pruneStorageHygiene(
  retentionDays: number,
  dryRun = false,
): Promise<ToolCallHygieneReport> {
  return request<ToolCallHygieneReport>("POST", "/api/diagnostics/storage-hygiene/prune", {
    retention_days: retentionDays,
    dry_run: dryRun,
  });
}
