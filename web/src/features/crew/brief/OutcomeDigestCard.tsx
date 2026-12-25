import { useCallback, useEffect, useState } from "react";
import { ApiFailure } from "../../../api/client";
import {
  MS_PER_DAY,
  fetchOutcomeDigest,
  type OutcomeDigestQuery,
  type OutcomeDigestReport,
} from "./outcomeDigestApi";

export interface OutcomeDigestCardProps {
  projectId: string;
  /** Rolling window in days; when omitted, the service defaults to the last 7 days. */
  days?: number;
  /** Optional preloaded report for direct rendering or tests. */
  report?: OutcomeDigestReport | null;
  /** Optional fetcher override for tests. */
  fetcher?: (projectId: string, query?: OutcomeDigestQuery) => Promise<OutcomeDigestReport>;
}

type LoadState =
  | { status: "loading" }
  | { status: "hidden" }
  | { status: "error"; message: string }
  | { status: "ready"; data: OutcomeDigestReport };

function formatDurationMs(ms: number | null): string {
  if (ms === null || !Number.isFinite(ms)) return "—";
  if (ms < 1_000) return "<1s";
  const totalSec = Math.round(ms / 1_000);
  if (totalSec < 60) return `${totalSec}s`;
  const totalMin = Math.round(totalSec / 60);
  if (totalMin < 60) return `${totalMin}m`;
  const hours = Math.floor(totalMin / 60);
  const mins = totalMin % 60;
  return mins === 0 ? `${hours}h` : `${hours}h ${String(mins).padStart(2, "0")}m`;
}

function formatMicrosUnits(micros: number): string {
  if (micros === 0) return "0 units";
  if (micros < 100) return "<0.0001 units";
  const units = micros / 1_000_000;
  if (units < 0.01) return `${units.toFixed(4)} units`;
  return `${units.toFixed(2)} units`;
}

function formatTokens(tokens: number): string {
  if (tokens >= 1_000_000) return `${(tokens / 1_000_000).toFixed(1)}M`;
  if (tokens >= 1_000) return `${(tokens / 1_000).toFixed(1)}k`;
  return String(tokens);
}

function formatRateBps(bps: number | null): string {
  if (bps === null) return "—";
  return `${(bps / 100).toFixed(1)}%`;
}

function windowDaysLabel(report: OutcomeDigestReport): string {
  const spanMs = Math.max(0, report.window_end_ms - report.window_start_ms);
  const days = Math.max(1, Math.round(spanMs / MS_PER_DAY));
  return `${days}d window`;
}

function DigestBody({ report }: { report: OutcomeDigestReport }) {
  const costEntries = Object.entries(report.cost_micros_by_unit).sort(([a], [b]) =>
    a.localeCompare(b),
  );
  const mixedUnits = costEntries.length > 1;
  const reasonEntries = Object.entries(report.intervention_reasons).sort(
    ([aKey, aCount], [bKey, bCount]) => bCount - aCount || aKey.localeCompare(bKey),
  );

  return (
    <section
      aria-label="Outcome, intervention and cost digest"
      data-testid="outcome-digest-card"
      style={{
        display: "flex",
        flexDirection: "column",
        gap: "10px",
        padding: "12px",
        borderRadius: "12px",
        background: "var(--color-surface)",
        boxShadow: "inset 0 0 0 1px var(--color-borderStrong)",
      }}
    >
      <div style={{ display: "flex", alignItems: "center", gap: "8px", flexWrap: "wrap" }}>
        <span className="cx-t10l" style={{ margin: 0 }}>
          Outcome &amp; intervention digest
        </span>
        <span className="cx-rtag cx-lo">{windowDaysLabel(report)}</span>
        <span className="cx-rtag cx-lo">
          {report.total_candidates} {report.total_candidates === 1 ? "candidate" : "candidates"}
        </span>
      </div>

      <div className="cx-t10g">
        {/* Outcomes: explicitly separates Verified, Failed, Unknown, Cancelled */}
        <div className="cx-t10c" data-testid="outcome-digest-outcomes">
          <span className="cx-t10l">Outcomes</span>
          <div className="cx-t10e">
            <span>
              <i>Verified</i>
              <b>{report.verified_count}</b>
            </span>
            <span>
              <i>Failed</i>
              <b>{report.failed_count}</b>
            </span>
            <span>
              <i>Unknown (unverified)</i>
              <b>{report.unknown_count}</b>
            </span>
            {report.cancelled_count > 0 ? (
              <span>
                <i>Cancelled</i>
                <b>{report.cancelled_count}</b>
              </span>
            ) : null}
          </div>
          <span className="cx-t10f">
            Unverified runs stay in Unknown and are never counted as Verified.
          </span>
        </div>

        {/* Reversals */}
        <div className="cx-t10c" data-testid="outcome-digest-reversals">
          <span className="cx-t10l">Reversals</span>
          <span className="cx-t10b">{report.reversals_count}</span>
          <span className="cx-t10f">
            {report.verified_reversals_count} of {report.verified_count} verified{" "}
            {report.verified_count === 1 ? "outcome" : "outcomes"} reverted
          </span>
        </div>

        {/* Human interventions & lead time */}
        <div className="cx-t10c" data-testid="outcome-digest-interventions">
          <span className="cx-t10l">Human interventions</span>
          <span className="cx-t10b">{report.total_intervention_count}</span>
          <div className="cx-t10e">
            <span>
              <i>Intervention rate</i>
              <b>{formatRateBps(report.intervention_rate_bps)}</b>
            </span>
            <span>
              <i>Wait time</i>
              <b>{formatDurationMs(report.total_intervention_ms)}</b>
            </span>
            <span>
              <i>Median lead</i>
              <b>{formatDurationMs(report.median_lead_time_ms)}</b>
            </span>
            <span>
              <i>p95 lead</i>
              <b>{formatDurationMs(report.p95_lead_time_ms)}</b>
            </span>
          </div>
          {reasonEntries.length > 0 ? (
            <div className="cx-t10e" data-testid="outcome-digest-reasons">
              {reasonEntries.map(([reason, count]) => (
                <span key={reason}>
                  <i>{reason}</i>
                  <b>{count}</b>
                </span>
              ))}
            </div>
          ) : null}
        </div>

        {/* Cost & tokens: strictly per billing unit, never summed across mixed units */}
        <div className="cx-t10c" data-testid="outcome-digest-cost">
          <span className="cx-t10l">Cost &amp; tokens</span>
          {costEntries.length === 0 ? (
            <span className="cx-t10s">No recorded cost in this window.</span>
          ) : (
            <div className="cx-t10e" data-testid="outcome-digest-cost-units">
              {costEntries.map(([unit, micros]) => (
                <span key={unit}>
                  <i>{unit}</i>
                  <b>{formatMicrosUnits(micros)}</b>
                </span>
              ))}
              {report.cost_per_verified_micros !== null ? (
                <span>
                  <i>Per verified</i>
                  <b>{formatMicrosUnits(report.cost_per_verified_micros)}</b>
                </span>
              ) : null}
            </div>
          )}
          <div className="cx-t10e" data-testid="outcome-digest-tokens">
            <span>
              <i>Known tokens</i>
              <b>
                {report.known_token_candidates > 0
                  ? `${formatTokens(report.known_tokens_total)} (${report.known_token_candidates}/${report.total_candidates})`
                  : "—"}
              </b>
            </span>
            {report.tokens_per_verified !== null ? (
              <span>
                <i>Tokens / verified</i>
                <b>{formatTokens(report.tokens_per_verified)}</b>
              </span>
            ) : null}
          </div>
          <span className="cx-t10f">
            {mixedUnits
              ? "Per billing unit only; mixed billing units are never summed."
              : report.cost_per_verified_micros === null
                ? "Per billing unit; incomplete cost data omits per-verified totals."
                : "Per billing unit."}
          </span>
        </div>
      </div>

      {report.partial_data_reasons.length > 0 ? (
        <div
          className="cx-cwbn"
          role="note"
          data-testid="outcome-digest-caveats"
          style={{ margin: 0, flexDirection: "column", alignItems: "flex-start", gap: "4px" }}
        >
          <b>Data caveats ({report.partial_data_reasons.length})</b>
          <ul style={{ margin: 0, paddingLeft: "18px" }}>
            {report.partial_data_reasons.map((reason) => (
              <li key={reason}>{reason}</li>
            ))}
          </ul>
        </div>
      ) : null}
    </section>
  );
}

type DigestFetcher = (projectId: string, query?: OutcomeDigestQuery) => Promise<OutcomeDigestReport>;

const unavailableDigestByFetcher = new WeakMap<DigestFetcher, Set<string>>();

function isDigestUnavailable(fetcher: DigestFetcher, projectId: string): boolean {
  return unavailableDigestByFetcher.get(fetcher)?.has(projectId) ?? false;
}

function markDigestUnavailable(fetcher: DigestFetcher, projectId: string): void {
  let set = unavailableDigestByFetcher.get(fetcher);
  if (!set) {
    set = new Set();
    unavailableDigestByFetcher.set(fetcher, set);
  }
  set.add(projectId);
}

/** Clear memoized 404 outcome-digest endpoints (for tests). */
export function resetOutcomeDigest404Cache(fetcher: DigestFetcher = fetchOutcomeDigest): void {
  unavailableDigestByFetcher.delete(fetcher);
}

export function OutcomeDigestCard({
  projectId,
  days,
  report: providedReport,
  fetcher = fetchOutcomeDigest,
}: OutcomeDigestCardProps) {
  const [state, setState] = useState<LoadState>(() =>
    providedReport !== undefined
      ? providedReport
        ? { status: "ready", data: providedReport }
        : { status: "hidden" }
      : isDigestUnavailable(fetcher, projectId)
        ? { status: "hidden" }
        : { status: "loading" },
  );
  const [attempt, setAttempt] = useState(0);

  const reload = useCallback(() => {
    setAttempt((n) => n + 1);
  }, []);

  useEffect(() => {
    if (providedReport !== undefined) {
      setState(providedReport ? { status: "ready", data: providedReport } : { status: "hidden" });
      return;
    }
    if (isDigestUnavailable(fetcher, projectId)) {
      setState({ status: "hidden" });
      return;
    }
    const controller = new AbortController();
    setState({ status: "loading" });

    const query: OutcomeDigestQuery = { signal: controller.signal };
    if (days !== undefined && days > 0) {
      const nowMs = Date.now();
      query.windowEndMs = nowMs;
      query.windowStartMs = nowMs - days * MS_PER_DAY;
    }

    void fetcher(projectId, query).then(
      (data) => {
        if (!controller.signal.aborted) {
          setState({ status: "ready", data });
        }
      },
      (err: unknown) => {
        if (controller.signal.aborted) return;
        if (err instanceof ApiFailure && err.status === 404) {
          markDigestUnavailable(fetcher, projectId);
          setState({ status: "hidden" });
          return;
        }
        const message =
          err instanceof Error ? err.message : "Could not load outcome digest.";
        setState({ status: "error", message });
      },
    );

    return () => controller.abort();
  }, [projectId, days, providedReport, fetcher, attempt]);

  if (state.status === "hidden") return null;
  if (state.status === "loading") {
    return (
      <span className="sr-only" role="status">
        Reading outcome digest
      </span>
    );
  }
  if (state.status === "error") {
    return (
      <div className="cx-cwbn" role="alert" data-testid="outcome-digest-error">
        <span>Outcome digest unavailable: {state.message}</span>
        <button type="button" className="cx-ghost" onClick={reload}>
          Retry
        </button>
      </div>
    );
  }
  return <DigestBody report={state.data} />;
}
