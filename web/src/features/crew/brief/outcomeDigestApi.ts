import { request } from "../../../api/client";

export const MS_PER_DAY = 24 * 60 * 60 * 1_000;

export type CandidateOutcomeState = "verified" | "failed" | "unknown" | "cancelled";

export interface CandidateOutcomeEvidence {
  candidate_id: string;
  outcome_state: CandidateOutcomeState;
  proof_ref: string | null;
  reverted: boolean;
  intervention_ms: number;
  cost_micros: number | null;
  tokens_total: number | null;
}

export interface OutcomeDigestReport {
  project_id: string;
  window_start_ms: number;
  window_end_ms: number;
  total_candidates: number;
  verified_count: number;
  failed_count: number;
  unknown_count: number;
  cancelled_count: number;
  reversals_count: number;
  verified_reversals_count: number;
  median_lead_time_ms: number | null;
  p95_lead_time_ms: number | null;
  total_intervention_count: number;
  total_intervention_ms: number;
  intervention_rate_bps: number | null;
  intervention_reasons: Record<string, number>;
  /** Populated only when all known-cost candidates share a single billing unit. */
  known_cost_micros: number | null;
  /** Per-engine / billing-unit cost totals; never summed across different units. */
  cost_micros_by_unit: Record<string, number>;
  known_cost_candidates: number;
  unknown_cost_candidates: number;
  partial_cost_data: boolean;
  /** Populated only when verified_count > 0, !partial_cost_data, and single billing unit. */
  cost_per_verified_micros: number | null;
  known_tokens_total: number;
  known_token_candidates: number;
  unknown_token_candidates: number;
  tokens_per_verified: number | null;
  partial_data_reasons: string[];
  evidence_links: CandidateOutcomeEvidence[];
}

export interface OutcomeDigestQuery {
  windowStartMs?: number;
  windowEndMs?: number;
  signal?: AbortSignal;
}

export function fetchOutcomeDigest(
  projectId: string,
  query: OutcomeDigestQuery = {},
): Promise<OutcomeDigestReport> {
  const params = new URLSearchParams();
  if (query.windowStartMs !== undefined && Number.isFinite(query.windowStartMs)) {
    params.set("window_start_ms", String(Math.trunc(query.windowStartMs)));
  }
  if (query.windowEndMs !== undefined && Number.isFinite(query.windowEndMs)) {
    params.set("window_end_ms", String(Math.trunc(query.windowEndMs)));
  }
  const qs = params.toString();
  const path = `/api/crew/projects/${encodeURIComponent(projectId)}/outcome-digest${qs ? `?${qs}` : ""}`;
  return request<OutcomeDigestReport>("GET", path, undefined, query.signal);
}
