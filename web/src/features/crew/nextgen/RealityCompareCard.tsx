import type { JSX, RefObject } from "react";
import type { CrewRealityCandidate } from "../../../generated/CrewRealityCandidate";
import type { CrewRealityRun } from "../../../generated/CrewRealityRun";
import type { RealityComplexityReport } from "../../../generated/RealityComplexityReport";
import type { RealityEvaluationCriteria } from "../../../generated/RealityEvaluationCriteria";
import { ComplexityReductionPanel } from "./futures";
import "./nextgen.css";

export interface RealityCompareCardProps {
  run: CrewRealityRun;
  complexityReport?: RealityComplexityReport | null;
  onCancelRun?: (run: CrewRealityRun) => void;
  onInspectCandidate?: (candidate: CrewRealityCandidate) => void;
  inspectingCandidateId?: string | null;
  headingRef?: RefObject<HTMLHeadingElement | null>;
  inspectButtonRef?: (candidateId: string, button: HTMLButtonElement | null) => void;
  disabled?: boolean;
}

function evaluated(candidate: CrewRealityCandidate): boolean {
  return candidate.status === "passed" || candidate.status === "failed";
}

function withinLimit(value: number | undefined, limit: number): boolean {
  return value !== undefined && Number.isInteger(value) && value >= 0 && value <= limit;
}

// Keep the required checks aligned with orbyn-store/src/crew_reality/evaluate.rs.
function hardGates(candidate: CrewRealityCandidate, criteria: RealityEvaluationCriteria): JSX.Element {
  if (!evaluated(candidate)) {
    const labels: Partial<Record<CrewRealityCandidate["status"], string>> = { queued: "Queued", running: "Running", timed_out: "Timed out", cancelled: "Cancelled" };
    return <span className="cng-tag cng-tag-muted">{labels[candidate.status] ?? "Unknown"}</span>;
  }
  const checks = [
    candidate.functionalPassed,
    candidate.existingTestsPassed,
    candidate.migrationCompatible,
    candidate.securityPassed,
  ];
  if (criteria.requireOfflineCompatible) checks.push(candidate.offlineCompatible === true);
  if (criteria.requireAccessibilityPassed) checks.push(candidate.accessibilityPassed === true);
  if (criteria.maxLatencyP95Ms !== undefined) checks.push(withinLimit(candidate.latencyP95Ms, criteria.maxLatencyP95Ms));
  if (criteria.maxMemoryPeakMb !== undefined) checks.push(withinLimit(candidate.memoryPeakMb, criteria.maxMemoryPeakMb));

  const passed = checks.filter((value) => value === true).length;
  if (passed === checks.length && candidate.status === "failed") {
    return <span className="cng-tag cng-tag-red">Failed</span>;
  }
  const success = passed === checks.length;
  return <span className={success ? "cng-tag" : "cng-tag cng-tag-red"}>{success ? "Pass" : "Fail"} · {passed}/{checks.length}</span>;
}

function gateCell(candidate: CrewRealityCandidate, value: boolean | undefined, required = true): JSX.Element {
  if (!evaluated(candidate)) return <span className="cng-tag cng-tag-muted" aria-label="Not evaluated yet">—</span>;
  if (value === undefined) {
    return <span className="cng-tag cng-tag-muted">{required ? "Unknown" : "N/A"}</span>;
  }
  return <span className={value || !required ? undefined : "cng-red-txt"}>{value ? "Pass" : "Fail"}</span>;
}

function outcomeTitle(run: CrewRealityRun): string {
  switch (run.status) {
    case "no_winner":
    case "inconclusive":
      return "No winner · Inconclusive";
    case "cancelled":
      return "Comparison cancelled";
    case "proposed":
      return "Comparison queued · Waiting for measurements";
    case "running":
      return "Comparison running";
    case "compared":
      return "Comparison complete · Owner decision required";
  }
}

function outcomeIntro(run: CrewRealityRun): string {
  if (run.status === "proposed") {
    return "Waiting for candidate measurements on this base revision.";
  }
  return "Compare the reported results for this base revision.";
}

/** Pass 614 (`crew-reality-compare`): Side-by-side Parallel Reality Testing candidate matrix.
 *  Never renders AI-preference badges; owner decides from objective measurements. */
export function RealityCompareCard({
  run,
  complexityReport = null,
  onCancelRun,
  onInspectCandidate,
  inspectingCandidateId = null,
  headingRef,
  inspectButtonRef,
  disabled = false,
}: RealityCompareCardProps): JSX.Element {
  const isInconclusive = run.status === "no_winner" || run.status === "inconclusive";
  const bannerClass = isInconclusive ? "cng-card cng-card-amber" : "cng-card cng-card-surface";
  const hasUnevaluated = run.candidates.some((candidate) => !evaluated(candidate));
  const leadingCandidate = run.status === "compared" && run.winningCandidateId
    ? run.candidates.find((candidate) => candidate.id === run.winningCandidateId)
    : undefined;

  return (
    <section className="cng-section" aria-label="Parallel Reality Testing comparison">
      <div className={bannerClass} role="status" aria-label="Comparison outcome">
        <div className="cng-line">
          <h3 ref={headingRef} tabIndex={-1} className="cng-title">{outcomeTitle(run)}</h3>
          <div className="cng-tags">
            <span className="cng-tag cng-tag-muted">Base rev {run.baseRevision}</span>
            <span className="cng-tag cng-tag-muted">Same test suite</span>
          </div>
        </div>
        <p className="cng-body">
          {outcomeIntro(run)} {run.requirement}
        </p>
      </div>

      <div className="cng-card cng-card-surface">
        <div className="cng-line">
          <strong className="cng-lead">Parallel Reality Testing · Candidate matrix</strong>
          <span className="cng-tag cng-tag-muted">
            {run.candidates.length} {run.candidates.length === 1 ? "candidate" : "candidates"}
          </span>
        </div>

        <div className="cng-table-wrap">
          <table className="cng-table" aria-label="Candidate comparison matrix">
            <thead>
              <tr>
                <th scope="col">Check / Metric</th>
                {run.candidates.map((candidate) => (
                  <th key={candidate.id} scope="col">
                    {candidate.label}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              <tr>
                <th scope="row">Hard gates</th>
                {run.candidates.map((candidate) => (
                  <td key={candidate.id}>{hardGates(candidate, run.criteria)}</td>
                ))}
              </tr>
              <tr>
                <th scope="row">p95 latency{run.criteria.maxLatencyP95Ms !== undefined && <> ≤ {run.criteria.maxLatencyP95Ms} ms</>}</th>
                {run.candidates.map((candidate) => (
                  <td key={candidate.id}>
                    {candidate.latencyP95Ms !== undefined ? `${candidate.latencyP95Ms} ms` : "—"}
                  </td>
                ))}
              </tr>
              <tr>
                <th scope="row">Peak memory{run.criteria.maxMemoryPeakMb !== undefined && <> ≤ {run.criteria.maxMemoryPeakMb} MB</>}</th>
                {run.candidates.map((candidate) => (
                  <td key={candidate.id}>
                    {candidate.memoryPeakMb !== undefined ? `${candidate.memoryPeakMb} MB` : "—"}
                  </td>
                ))}
              </tr>
              <tr>
                <th scope="row">Migration</th>
                {run.candidates.map((candidate) => (
                  <td key={candidate.id}>
                    {gateCell(candidate, candidate.migrationCompatible)}
                  </td>
                ))}
              </tr>
              <tr>
                <th scope="row">Offline</th>
                {run.candidates.map((candidate) => (
                  <td key={candidate.id}>
                    {gateCell(candidate, candidate.offlineCompatible, run.criteria.requireOfflineCompatible)}
                  </td>
                ))}
              </tr>
              <tr>
                <th scope="row">Accessibility</th>
                {run.candidates.map((candidate) => (
                  <td key={candidate.id}>
                    {gateCell(candidate, candidate.accessibilityPassed, run.criteria.requireAccessibilityPassed)}
                  </td>
                ))}
              </tr>
              <tr>
                <th scope="row">Security</th>
                {run.candidates.map((candidate) => (
                  <td key={candidate.id}>
                    {gateCell(candidate, candidate.securityPassed)}
                  </td>
                ))}
              </tr>
            </tbody>
          </table>
        </div>

        {hasUnevaluated ? (
          <p className="cng-muted">“—” indicates no measurement or gate result has been recorded yet.</p>
        ) : null}

        <div className="cng-card">
          <strong className="cng-lead">Trade-off summary</strong>
          <p className="cng-body">{run.tradeOffSummary || "No trade-off summary recorded yet."}</p>
          {run.status === "compared" ? (
            <p className="cng-muted">
              {leadingCandidate ? (
                <>
                  The deterministic comparison rules singled out <strong>{leadingCandidate.label}</strong> (
                  <code className="cng-mono">{leadingCandidate.worktreeBranch}</code>) (by passing gates, primary metric, or strict dominance), but Orbyn never selects or merges a candidate branch automatically.{" "}
                </>
              ) : (
                <>No single candidate was singled out by the comparison rules (candidates may be tied, trade off, or use a custom or missing primary metric). </>
              )}
              Next step: {onInspectCandidate ? "use Inspect below to review" : "review"} each candidate’s branch, worktree path, and evidence, then adopt or merge your chosen branch in Git or your pull-request workflow.
            </p>
          ) : null}
        </div>

        <div className="cng-actions">
          {onInspectCandidate
            ? run.candidates.map((candidate) => (
                <button
                  key={candidate.id}
                  ref={(button) => inspectButtonRef?.(candidate.id, button)}
                  type="button"
                  className="cng-btn"
                  aria-disabled={disabled || undefined}
                  aria-busy={inspectingCandidateId === candidate.id || undefined}
                  onClick={() => {
                    if (disabled) return;
                    onInspectCandidate(candidate);
                  }}
                >
                  Inspect {candidate.label}
                </button>
              ))
            : null}
          {run.status !== "cancelled" && onCancelRun ? (
            <button
              type="button"
              className="cng-btn cng-btn-danger"
              disabled={disabled}
              onClick={() => onCancelRun(run)}
            >
              Cancel
            </button>
          ) : null}
        </div>
      </div>

      {complexityReport ? (
        <ComplexityReductionPanel
          projectId={run.projectId}
          run={run}
          initialReport={complexityReport}
          disabled={disabled}
        />
      ) : null}
    </section>
  );
}
