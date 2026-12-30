import { useEffect, useId, useRef, useState, type JSX } from "react";
import type { CrewRealityRun } from "../../../../generated/CrewRealityRun";
import type { PropertyVerdict } from "../../../../generated/PropertyVerdict";
import type { RealityComplexityCandidateReport } from "../../../../generated/RealityComplexityCandidateReport";
import type { RealityComplexityOutcome } from "../../../../generated/RealityComplexityOutcome";
import type { RealityComplexityReport } from "../../../../generated/RealityComplexityReport";
import { evaluateRealityComplexity } from "../api/engineeringFuturesApi";
import "./engineeringFutures.css";

function outcomePill(outcome: RealityComplexityOutcome): { label: string; cls: string } {
  switch (outcome) {
    case "recommended_for_human_adoption": return { label: "Ready for human review", cls: "ef-pill ef-pill-good" };
    case "uncertain_keep_baseline": return { label: "Uncertain · Keep baseline", cls: "ef-pill ef-pill-warn" };
    case "inconclusive_missing_evidence": return { label: "Inconclusive · Missing evidence", cls: "ef-pill ef-pill-warn" };
    case "rejected": return { label: "Rejected", cls: "ef-pill ef-pill-bad" };
  }
}

const VERDICT_META: Record<PropertyVerdict, { label: string; cls: string }> = {
  passed: { label: "Passed", cls: "ef-pill ef-pill-good" },
  failed: { label: "Failed", cls: "ef-pill ef-pill-bad" },
  unknown: { label: "Unknown", cls: "ef-pill ef-pill-warn" },
};

function VerdictPill({ verdict }: { verdict: PropertyVerdict }): JSX.Element {
  const meta = VERDICT_META[verdict];
  return <span className={meta.cls}>{meta.label}</span>;
}

function deltaText(candidate: RealityComplexityCandidateReport): string {
  const pct = (Math.abs(candidate.reductionPermille) / 10).toFixed(1).replace(/\.0$/, "");
  const sign = candidate.reductionPermille > 0 ? `-${pct}%` : candidate.reductionPermille < 0 ? `+${pct}%` : "0%";
  return `${candidate.totalDecisionPoints} (${sign}, primary ${candidate.primaryDecisionPoints} + ${candidate.helperDecisionPoints} helper pts)`;
}

function hasUnverifiedProperties(c: RealityComplexityCandidateReport): boolean {
  return c.outcome === "uncertain_keep_baseline" || c.outcome === "inconclusive_missing_evidence"
    || c.unknownProperties.length > 0 || !c.checksPreserved
    || [c.functionalVerdict, c.cancellationVerdict, c.coverageVerdict, c.performanceVerdict].includes("unknown");
}

export interface ComplexityReductionPanelProps { projectId: string; run: CrewRealityRun; initialReport?: RealityComplexityReport | null; disabled?: boolean; }

export function ComplexityReductionPanel({ projectId, run, initialReport = null, disabled = false }: ComplexityReductionPanelProps): JSX.Element {
  const headingId = useId();
  const [minPct, setMinPct] = useState("20");
  const [report, setReport] = useState<RealityComplexityReport | null>(initialReport);
  const [running, setRunning] = useState(false);
  const [cancelled, setCancelled] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const tokenRef = useRef(0);

  useEffect(() => {
    tokenRef.current += 1;
    setReport(initialReport); setRunning(false); setCancelled(false); setError(null);
    return () => { tokenRef.current += 1; };
  }, [projectId, run.id, initialReport]);

  const evaluate = async () => {
    const token = ++tokenRef.current;
    const parsed = Number(minPct);
    const minDecisionReductionPct = Number.isFinite(parsed) && minPct.trim() !== "" ? Math.max(0, parsed) : 20;
    setRunning(true); setCancelled(false); setError(null);
    try {
      const next = await evaluateRealityComplexity(projectId, run.id, { minDecisionReductionPct, candidateBranches: run.candidates.map((c) => c.worktreeBranch) });
      if (tokenRef.current === token) setReport(next);
    } catch (err) {
      if (tokenRef.current === token) setError(err instanceof Error ? err.message : "Could not evaluate complexity reduction.");
    } finally { if (tokenRef.current === token) setRunning(false); }
  };

  const cancel = () => { tokenRef.current += 1; setRunning(false); setCancelled(true); };
  const hasUncertain = Boolean(report?.candidates.some(hasUnverifiedProperties));
  const reviewCandidate = report?.recommendedCandidate ? report.candidates.find((c) => c.candidateId === report.recommendedCandidate || c.label === report.recommendedCandidate) : undefined;

  return (
    <section className="ef-panel" aria-labelledby={headingId} aria-busy={running || undefined}>
      <div className="cng-line">
        <h4 id={headingId} className="cng-lead">Complexity reduction delta</h4>
        <span className="ef-pill">Owner review required · Never auto-adopted</span>
      </div>
      <div className="cng-row">
        <label className="cng-field">Min decision reduction (%)
          <input className="cng-input" type="number" min="0" max="100" value={minPct} disabled={disabled || running} onChange={(e) => setMinPct(e.target.value)} />
        </label>
        <div className="cng-actions">
          <button type="button" className="cng-btn" disabled={disabled || running} onClick={() => void evaluate()}>{running ? "Measuring complexity…" : "Evaluate complexity"}</button>
          {running ? <button type="button" className="cng-btn cng-btn-danger" onClick={cancel}>Cancel evaluation</button> : null}
        </div>
      </div>
      {running ? <><div className="ef-skel" role="status" aria-label="Measuring complexity" /><div className="ef-skel ef-skel-short" /></> : null}
      {error ? <div className="ef-banner ef-banner-bad" role="alert"><span>{error}</span><button type="button" className="cng-btn" disabled={disabled} onClick={() => void evaluate()}>Retry</button></div> : null}
      {cancelled ? <div className="ef-banner ef-banner-warn" role="status"><strong>Complexity evaluation cancelled</strong><span>Baseline kept.</span></div> : null}
      {!running && !report && !error && !cancelled ? <p className="cng-muted">Measure decision-point and dependency deltas (counting extracted helpers) across candidates.</p> : null}
      {report && !cancelled ? (
        <div className="cng-stack">
          {hasUncertain ? (
            <div className="ef-banner ef-banner-warn" role="status">
              <strong>Unknown / Inconclusive — missing or unverified evidence</strong>
              <span>Keep baseline until all property verdicts are measured and passing; adoption is not verified safe.</span>
            </div>
          ) : null}
          <div className="ef-table-scroll" tabIndex={0} aria-label="Complexity delta comparison matrix">
            <table className="cng-table">
              <thead>
                <tr>
                  <th scope="col">Metric</th><th scope="col">Baseline</th>
                  {report.candidates.map((cand) => {
                    const pill = outcomePill(cand.outcome);
                    return <th key={cand.candidateId} scope="col" className={cand.outcome === "rejected" ? "ef-col-rejected" : undefined}>{cand.label} <span className={pill.cls}>{pill.label}</span></th>;
                  })}
                </tr>
              </thead>
              <tbody>
                <tr>
                  <th scope="row">Decision points <small className="cng-muted">(Includes extracted helpers)</small></th><td>{report.baselineDecisionPoints}</td>
                  {report.candidates.map((cand) => (
                    <td key={cand.candidateId} className={cand.outcome === "rejected" ? "ef-cell-fail" : cand.outcome === "recommended_for_human_adoption" ? "ef-cell-pass" : undefined}>{deltaText(cand)}</td>
                  ))}
                </tr>
                <tr>
                  <th scope="row">Dependencies delta</th><td>0</td>
                  {report.candidates.map((cand) => <td key={cand.candidateId}>{cand.addedDependencies.length === 0 ? "+0 deps" : `+${cand.addedDependencies.length} (${cand.addedDependencies.join(", ")})`}</td>)}
                </tr>
                <tr>
                  <th scope="row">Functional · Cancellation</th><td>Baseline</td>
                  {report.candidates.map((cand) => <td key={cand.candidateId}><div className="cng-row"><VerdictPill verdict={cand.functionalVerdict} /><VerdictPill verdict={cand.cancellationVerdict} /></div></td>)}
                </tr>
                <tr>
                  <th scope="row">Coverage · Performance</th><td>Baseline</td>
                  {report.candidates.map((cand) => <td key={cand.candidateId}><div className="cng-row"><VerdictPill verdict={cand.coverageVerdict} /><VerdictPill verdict={cand.performanceVerdict} /></div></td>)}
                </tr>
                <tr>
                  <th scope="row">Unknown properties &amp; reasons</th><td>—</td>
                  {report.candidates.map((cand) => (
                    <td key={cand.candidateId} className={!cand.checksPreserved || cand.outcome === "rejected" ? "ef-cell-fail" : undefined}>
                      {cand.unknownProperties.length > 0 ? <>Unknown: <span className="cng-mono">{cand.unknownProperties.join(", ")}</span>. </> : null}
                      {cand.rejectionReasons.length > 0 ? cand.rejectionReasons.join("; ") : cand.checksPreserved ? "Checks preserved" : "Checks incomplete — keep baseline"}
                    </td>
                  ))}
                </tr>
              </tbody>
            </table>
          </div>
          <div className="cng-card cng-card-surface">
            <div className="cng-line"><strong className="cng-lead">Human review handoff</strong><span className="ef-pill">Human adoption required</span></div>
            <p className="cng-body">{report.summary}</p>
            {reviewCandidate ? <p className="cng-muted">Review branch <code className="cng-mono">{reviewCandidate.worktreeBranch}</code> ({reviewCandidate.rationale}) and adopt manually in Git/PR.</p> : null}
          </div>
        </div>
      ) : null}
    </section>
  );
}
