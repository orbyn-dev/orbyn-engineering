import type { JSX } from "react";
import type { CrewRealityCandidate } from "../../../generated/CrewRealityCandidate";
import type { CrewRealityRun } from "../../../generated/CrewRealityRun";
import type { RealityEvaluationCriteria } from "../../../generated/RealityEvaluationCriteria";
import "./nextgen.css";

export interface RealityCompareCardProps {
  run: CrewRealityRun;
  onCancelRun?: (run: CrewRealityRun) => void;
  onInspectCandidate?: (candidate: CrewRealityCandidate) => void;
  disabled?: boolean;
}

function hardGateScore(
  candidate: CrewRealityCandidate,
  criteria: RealityEvaluationCriteria,
): { passed: number; total: number } {
  const checks: boolean[] = [
    candidate.functionalPassed,
    candidate.existingTestsPassed,
    candidate.migrationCompatible,
    candidate.securityPassed,
  ];
  if (candidate.offlineCompatible !== undefined || criteria.requireOfflineCompatible) {
    checks.push(candidate.offlineCompatible === true);
  }
  if (candidate.accessibilityPassed !== undefined || criteria.requireAccessibilityPassed) {
    checks.push(candidate.accessibilityPassed === true);
  }
  return {
    passed: checks.filter(Boolean).length,
    total: checks.length,
  };
}

function optionalGateCell(value: boolean | undefined, required: boolean): JSX.Element {
  if (value === undefined) {
    return <span className="cng-tag cng-tag-muted">{required ? "Unknown" : "N/A"}</span>;
  }
  return <span className={value ? undefined : "cng-red-txt"}>{value ? "Pass" : "Fail"}</span>;
}

function outcomeTitle(run: CrewRealityRun): string {
  switch (run.status) {
    case "no_winner":
    case "inconclusive":
      return "No winner · Inconclusive";
    case "cancelled":
      return "Comparison cancelled";
    case "proposed":
    case "running":
      return "Comparison running";
    case "compared":
      return "Comparison complete · Owner decision required";
  }
}

/** Pass 614 (`crew-reality-compare`): Side-by-side Parallel Reality Testing candidate matrix.
 *  Never renders AI-preference badges; owner decides from objective measurements. */
export function RealityCompareCard({
  run,
  onCancelRun,
  onInspectCandidate,
  disabled = false,
}: RealityCompareCardProps): JSX.Element {
  const isInconclusive = run.status === "no_winner" || run.status === "inconclusive";
  const bannerClass = isInconclusive ? "cng-card cng-card-amber" : "cng-card cng-card-surface";

  return (
    <section className="cng-section" aria-label="Parallel Reality Testing comparison">
      <div className={bannerClass} role="status" aria-label="Comparison outcome">
        <div className="cng-line">
          <h3 className="cng-title">{outcomeTitle(run)}</h3>
          <div className="cng-tags">
            <span className="cng-tag cng-tag-muted">Base rev {run.baseRevision}</span>
            <span className="cng-tag cng-tag-muted">Fixture {run.fixtureDigest}</span>
          </div>
        </div>
        <p className="cng-body">
          Compare the reported results for this base revision and fixture. {run.requirement}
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
                {run.candidates.map((candidate) => {
                  const score = hardGateScore(candidate, run.criteria);
                  const allPassed = score.passed === score.total;
                  return (
                    <td key={candidate.id}>
                      <span className={allPassed ? "cng-tag" : "cng-tag cng-tag-red"}>
                        {allPassed ? "Pass" : "Fail"} · {score.passed}/{score.total}
                      </span>
                    </td>
                  );
                })}
              </tr>
              <tr>
                <th scope="row">p95 latency</th>
                {run.candidates.map((candidate) => (
                  <td key={candidate.id}>
                    {candidate.latencyP95Ms !== undefined ? `${candidate.latencyP95Ms} ms` : "—"}
                  </td>
                ))}
              </tr>
              <tr>
                <th scope="row">Peak memory</th>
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
                    <span className={candidate.migrationCompatible ? undefined : "cng-red-txt"}>
                      {candidate.migrationCompatible ? "Pass" : "Fail"}
                    </span>
                  </td>
                ))}
              </tr>
              <tr>
                <th scope="row">Offline</th>
                {run.candidates.map((candidate) => (
                  <td key={candidate.id}>
                    {optionalGateCell(candidate.offlineCompatible, run.criteria.requireOfflineCompatible)}
                  </td>
                ))}
              </tr>
              <tr>
                <th scope="row">Accessibility</th>
                {run.candidates.map((candidate) => (
                  <td key={candidate.id}>
                    {optionalGateCell(candidate.accessibilityPassed, run.criteria.requireAccessibilityPassed)}
                  </td>
                ))}
              </tr>
              <tr>
                <th scope="row">Security</th>
                {run.candidates.map((candidate) => (
                  <td key={candidate.id}>
                    <span className={candidate.securityPassed ? undefined : "cng-red-txt"}>
                      {candidate.securityPassed ? "Pass" : "Fail"}
                    </span>
                  </td>
                ))}
              </tr>
            </tbody>
          </table>
        </div>

        <div className="cng-card">
          <strong className="cng-lead">Trade-off summary</strong>
          <p className="cng-body">{run.tradeOffSummary || "No trade-off summary recorded yet."}</p>
        </div>

        <div className="cng-actions">
          {onInspectCandidate
            ? run.candidates.map((candidate) => (
                <button
                  key={candidate.id}
                  type="button"
                  className="cng-btn"
                  disabled={disabled}
                  onClick={() => onInspectCandidate(candidate)}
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
    </section>
  );
}
