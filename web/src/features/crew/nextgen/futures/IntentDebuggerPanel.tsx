import { useEffect, useId, useRef, useState, type FormEvent, type JSX } from "react";
import type { IntentDebugReport } from "../../../../generated/IntentDebugReport";
import type { IntentEpistemicStatus } from "../../../../generated/IntentEpistemicStatus";
import type { IntentRemovalAssessment } from "../../../../generated/IntentRemovalAssessment";
import { runIntentDebug } from "../api/engineeringFuturesApi";
import "./engineeringFutures.css";

const EPISTEMIC_META: Record<IntentEpistemicStatus, { label: string; cls: string }> = {
  documentedFact: { label: "DocumentedFact", cls: "ef-pill ef-pill-good" },
  measuredObservation: { label: "MeasuredObservation", cls: "ef-pill ef-pill-blue" },
  hypothesis: { label: "Hypothesis", cls: "ef-pill ef-pill-warn" },
  unknown: { label: "Unknown", cls: "ef-pill ef-pill-bad" },
};
const REMOVAL_LABEL: Record<IntentRemovalAssessment, string> = {
  blockedByObligations: "Blocked by remaining consumer obligations",
  uncertainMissingEvidence: "Uncertain — missing citation or measurement",
  candidateForHumanReview: "Candidate for human review",
};

export interface IntentDebuggerPanelProps {
  projectId: string; decisionId?: string; decisionTitle?: string; initialReport?: IntentDebugReport | null;
  onRequestAmend?: (decisionId: string) => void; disabled?: boolean;
}

export function IntentDebuggerPanel({ projectId, decisionId: defaultDecisionId = "dec-019", decisionTitle, initialReport = null, onRequestAmend, disabled = false }: IntentDebuggerPanelProps): JSX.Element {
  const headingId = useId();
  const [decisionId, setDecisionId] = useState(defaultDecisionId);
  const [targetRevision, setTargetRevision] = useState("");
  const [report, setReport] = useState<IntentDebugReport | null>(initialReport);
  const [running, setRunning] = useState(false);
  const [cancelled, setCancelled] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const runTokenRef = useRef(0);

  useEffect(() => {
    runTokenRef.current += 1;
    setDecisionId(defaultDecisionId); setReport(initialReport); setRunning(false); setCancelled(false); setError(null);
    return () => { runTokenRef.current += 1; };
  }, [projectId, defaultDecisionId, initialReport]);

  const executeDebug = async (event?: FormEvent) => {
    event?.preventDefault();
    const id = decisionId.trim();
    if (!id) return;
    const token = ++runTokenRef.current;
    setRunning(true); setCancelled(false); setError(null);
    try {
      const body = targetRevision.trim() ? { targetRevision: targetRevision.trim() } : {};
      const next = await runIntentDebug(projectId, id, body);
      if (runTokenRef.current === token) setReport(next);
    } catch (err) {
      if (runTokenRef.current === token) setError(err instanceof Error ? err.message : "Intent trace unavailable — decision summary remains usable.");
    } finally { if (runTokenRef.current === token) setRunning(false); }
  };

  const cancelDebug = () => { runTokenRef.current += 1; setRunning(false); setCancelled(true); };
  const missingCitation = Boolean(report && (report.rationaleStatus === "unknown" || report.provenanceCitations.length === 0 || report.premiseVerdicts.some((p) => p.epistemic === "unknown" && !p.citation)));
  const obligations = report ? [...report.remainingObligations, ...report.unknownConsumers] : [];

  return (
    <section className="ef-panel" aria-labelledby={headingId} aria-busy={running || undefined}>
      <div className="cng-line">
        <h3 id={headingId} className="cng-title">Architectural intent debugger{decisionTitle ? ` · ${decisionTitle}` : ""}</h3>
        <span className="ef-pill">Read-only analysis · Human amendment required</span>
      </div>
      <form className="cng-form" aria-label="Run architectural intent debugger" onSubmit={(e) => void executeDebug(e)}>
        <label className="cng-field">Decision ID<input className="cng-input" value={decisionId} disabled={disabled || running} onChange={(e) => setDecisionId(e.target.value)} required /></label>
        <label className="cng-field">Target revision (optional)<input className="cng-input" value={targetRevision} placeholder="Auto-discover from HEAD" disabled={disabled || running} onChange={(e) => setTargetRevision(e.target.value)} /></label>
        <div className="cng-actions">
          <button type="submit" className="cng-btn cng-btn-primary" disabled={disabled || running || !decisionId.trim()}>{running ? "Analyzing…" : "Run intent debug"}</button>
          {running ? <button type="button" className="cng-btn cng-btn-danger" onClick={cancelDebug}>Cancel</button> : null}
        </div>
      </form>
      {running ? <><div className="ef-skel" role="status" aria-label="Analyzing intent" /><div className="ef-skel ef-skel-short" /></> : null}
      {error ? <div className="ef-banner ef-banner-bad" role="alert"><span>{error}</span><button type="button" className="cng-btn" disabled={disabled} onClick={() => void executeDebug()}>Retry</button></div> : null}
      {cancelled ? <div className="ef-banner ef-banner-warn" role="status"><strong>Cancelled — obligations unverified</strong></div> : null}
      {!running && !report && !error && !cancelled ? <p className="cng-muted">Run read-only intent analysis with automatic project observation discovery.</p> : null}
      {report && !cancelled ? (
        <div className="cng-stack">
          {missingCitation ? (
            <div className="ef-banner ef-banner-bad" role="note">
              <div><strong>Unknown — citation missing (never inferred from code)</strong> · No ADR, commit, or spec section is linked to this rationale or premise.</div>
              <span className="ef-pill ef-pill-bad">Unknown</span>
            </div>
          ) : null}
          {report.humanAmendmentRequired ? (
            <div className="ef-banner ef-banner-warn" role="status">
              <strong>Human amendment required (Person-only)</strong>
              <span className="ef-pill ef-pill-warn">Advisory · Never auto-edited</span>
            </div>
          ) : null}
          <div className="cng-card cng-card-surface">
            <div className="cng-line">
              <strong className="cng-lead">Rationale &amp; epistemic provenance</strong>
              <div className="cng-row">
                <span className={EPISTEMIC_META[report.rationaleStatus].cls}>{EPISTEMIC_META[report.rationaleStatus].label}</span>
                <span className="ef-pill">Auto-discovered sources: {report.autoDiscoveredSources.length}</span>
                <span className="cng-mono">rev {report.revision}</span>
              </div>
            </div>
            <p className="cng-body">{report.rationaleSummary || "No documented rationale summary."}</p>
            <p className="cng-muted">Verdict: <strong>{report.verdict}</strong> · {REMOVAL_LABEL[report.removalAssessment]}</p>
            {report.autoDiscoveredSources.length > 0 ? (
              <div className="cng-row" aria-label="Auto-discovered sources">
                {report.autoDiscoveredSources.map((src) => <span key={src} className="ef-pill ef-pill-blue">{src}</span>)}
              </div>
            ) : null}
            {report.provenanceCitations.length > 0 ? (
              <ul className="cng-list" aria-label="Provenance citations">
                {report.provenanceCitations.map((cit, idx) => (
                  <li key={`${cit.reference}-${idx}`} className="cng-item">
                    <div><strong>{cit.reference}</strong><p className="cng-muted">{cit.excerpt}</p></div>
                    <span className="cng-mono">{cit.revision}</span>
                  </li>
                ))}
              </ul>
            ) : null}
          </div>
          {report.premiseVerdicts.length > 0 ? (
            <div className="cng-card cng-card-surface">
              <strong className="cng-lead">Premise epistemic trace</strong>
              <dl className="ef-dl">
                {report.premiseVerdicts.map((premise) => (
                  <div key={premise.premiseId} className="ef-dl-row">
                    <dt><span className={EPISTEMIC_META[premise.epistemic].cls}>{EPISTEMIC_META[premise.epistemic].label}</span></dt>
                    <dd><strong>{premise.premiseId}</strong> ({premise.status}) — {premise.reason}{premise.citation ? <> <span className="cng-mono">[{premise.citation.reference} @ {premise.citation.revision}]</span></> : null}</dd>
                  </div>
                ))}
              </dl>
            </div>
          ) : null}
          <div className="cng-card cng-card-surface">
            <strong className="cng-lead">Remaining consumer obligations</strong>
            {obligations.length === 0 ? <p className="cng-muted">0 obligations · No remaining consumer obligations mapped.</p> : (
              <div className="ef-table-scroll">
                <table className="cng-table" aria-label="Consumer obligations">
                  <thead><tr><th scope="col">Consumer</th><th scope="col">Status</th><th scope="col">Epistemic</th><th scope="col">Failing modes</th><th scope="col">Check / Citation</th></tr></thead>
                  <tbody>
                    {obligations.map((ob) => (
                      <tr key={`${ob.consumerId}-${ob.status}`}>
                        <th scope="row">{ob.consumerId}<p className="cng-muted">{ob.reason}</p></th>
                        <td>{ob.status}</td>
                        <td><span className={EPISTEMIC_META[ob.epistemic].cls}>{EPISTEMIC_META[ob.epistemic].label}</span></td>
                        <td className="cng-mono">{ob.failingModes.length > 0 ? ob.failingModes.join(", ") : "—"}</td>
                        <td className="cng-mono">{ob.checkId ?? ob.citation?.reference ?? "none"}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
          </div>
          <div className="cng-actions">
            <span className="ef-pill">Person-only</span>
            {onRequestAmend ? (
              <button type="button" className="cng-btn cng-btn-primary" disabled={disabled} onClick={() => onRequestAmend(report.decisionId)}>Amend decision (Person-only)</button>
            ) : <span className="cng-muted">Only a person may amend, supersede, or delete this decision.</span>}
          </div>
        </div>
      ) : null}
    </section>
  );
}
