import { request } from "../../../../api/client";

export interface OperatingWindowBudget {
  window_id: string;
  window_start_utc_ms: number;
  window_end_utc_ms: number;
  timezone: string;
  max_concurrent_workers: number;
  max_active_computers: number;
  max_input_tokens: number;
  max_output_tokens: number;
  max_cost_micros: number | null;
}

export interface WindowOverride {
  override_id: string;
  expires_at_utc_ms: number;
  max_concurrent_workers: number | null;
  max_active_computers: number | null;
  max_input_tokens: number | null;
  max_output_tokens: number | null;
  max_cost_micros: number | null;
  reason: string;
}

export interface CommittedUsage {
  input_tokens: number;
  output_tokens: number;
  cost_micros: number;
  settled_runs: number;
}

export interface ReservedUsage {
  active_workers: number;
  active_computers: number;
  input_tokens: number;
  output_tokens: number;
  cost_micros: number;
  active_reservations: number;
  unknown_cost_reservations: number;
}

export interface OperatingWindowSnapshot {
  window_id: string;
  window_start_utc_ms: number;
  window_end_utc_ms: number;
  timezone: string;
  paused: boolean;
  pause_reason: string | null;
  effective_budget: OperatingWindowBudget;
  active_override: WindowOverride | null;
  committed: CommittedUsage;
  reserved: ReservedUsage;
  unknown_cost_runs: number;
}

export interface WindowCapacityPauseInput {
  paused: boolean;
  reason?: string;
}

export type TargetPlatform = "macos" | "linux" | "windows";

export type EvidenceClass =
  | "browser_session"
  | "guest_desktop_contract"
  | "live_guest_desktop_hardware"
  | "local_model"
  | "live_integration";

export type QualificationStatus = "qualified" | "contract_only" | "blocked" | "unverified";

export interface QualificationEvidence {
  class: EvidenceClass;
  reference: string;
  hardware_attested: boolean;
  driver: string | null;
  pinned_image_digest: string | null;
}

export interface PlatformCapabilityRecord {
  class: EvidenceClass;
  status: QualificationStatus;
  evidence: QualificationEvidence[];
}

export interface PlatformQualificationEntry {
  platform: TargetPlatform;
  capabilities: Partial<Record<EvidenceClass, PlatformCapabilityRecord>>;
  restrictions: string[];
}

export interface PlatformQualificationMatrix {
  entries: Partial<Record<TargetPlatform, PlatformQualificationEntry>>;
}

/** Formats micro-units in a unit-neutral way without currency symbols. */
export function formatCostMicros(micros: number): string {
  const safe = Math.max(0, Number.isFinite(micros) ? micros : 0);
  if (safe === 0) return "0 cost units";
  if (safe < 100) return "< 0.0001 cost units";
  const units = safe / 1_000_000;
  const formatted = units >= 1 ? units.toFixed(2) : units.toFixed(4).replace(/0+$/, "").replace(/\.$/, "");
  return `${formatted} cost units`;
}

export const windowCapacityApi = {
  snapshot: (projectId: string, signal?: AbortSignal) =>
    request<OperatingWindowSnapshot>(
      "GET",
      `/api/crew/projects/${encodeURIComponent(projectId)}/window-capacity`,
      undefined,
      signal,
    ),
  setPaused: (projectId: string, input: WindowCapacityPauseInput) =>
    request<OperatingWindowSnapshot>(
      "POST",
      `/api/crew/projects/${encodeURIComponent(projectId)}/window-capacity/pause`,
      input,
    ),
  platformQualification: (signal?: AbortSignal) =>
    request<PlatformQualificationMatrix>("GET", "/api/crew/platform-qualification", undefined, signal),
};
