import { NarrowBack } from "../../../product/ui/states";
import type { SecurityFindingDisposition, SecurityReviewFinding as FindingModel } from "./securityApi";

export interface SecurityReviewFindingProps {
  finding: FindingModel;
  reviewedHeadSha: string;
  stale: boolean;
  updating: boolean;
  error: string | null;
  onBackToReport: () => void;
  onUpdateDisposition: (disposition: SecurityFindingDisposition) => void;
}

const SEVERITY_LABELS: Record<FindingModel["severity"], string> = {
  critical: "Critical",
  high: "High",
  medium: "Medium",
  low: "Low",
  info: "Info",
};

export function SecurityReviewFinding({
  finding,
  reviewedHeadSha,
  stale,
  updating,
  error,
  onBackToReport,
  onUpdateDisposition,
}: SecurityReviewFindingProps) {
  const isDismissed = finding.disposition === "dismissed";
  const location = finding.line !== null ? `${finding.path}:${finding.line}` : finding.path;
  const shortReviewedSha = typeof reviewedHeadSha === "string" && reviewedHeadSha.length > 0 ? reviewedHeadSha.slice(0, 10) : "—";

  return (
    <section className="psr-finding-detail" aria-label="Security finding detail">
      <div className="psr-card">
        <div className="psr-card-head">
          <div className="psr-detail-heading">
            <button type="button" className="psr-btn-ghost" onClick={onBackToReport}>
              Back to report
            </button>
            <div className="psr-title-row">
              <NarrowBack />
              <span className={`psr-sev psr-sev-${finding.severity}`}>
                {SEVERITY_LABELS[finding.severity]}
              </span>
              <h1 className="psr-title" data-page-title tabIndex={-1}>{finding.title}</h1>
              <span className={`psr-disp psr-disp-${finding.disposition}`}>
                {isDismissed ? "Dismissed" : "Open"}
              </span>
            </div>
            <p className="psr-subtitle psr-mono">
              {location} · reviewed at {shortReviewedSha}
            </p>
          </div>
          <div className="psr-head-actions">
            <button
              type="button"
              className="psr-btn-ghost"
              disabled={updating}
              onClick={() => onUpdateDisposition(isDismissed ? "open" : "dismissed")}
            >
              {updating ? "Saving…" : isDismissed ? "Reopen" : "Dismiss"}
            </button>
          </div>
        </div>

        {stale && (
          <div className="psr-banner psr-banner-warn" role="status">
            <strong>Changes since review.</strong> This location refers to the originally reviewed revision{" "}
            <span className="psr-mono">{shortReviewedSha}</span>.
          </div>
        )}

        {error && (
          <div className="psr-banner psr-banner-danger" role="alert">
            {error}
          </div>
        )}

        <div className="psr-section">
          <h3 className="psr-section-title">Potential impact</h3>
          <p className="psr-body">{finding.impact}</p>
        </div>

        <div className="psr-section">
          <h3 className="psr-section-title">Redacted evidence</h3>
          <pre className="psr-code-block">{finding.redacted_evidence}</pre>
        </div>

        <div className="psr-section">
          <h3 className="psr-section-title">Suggested defensive correction (advice only)</h3>
          <p className="psr-body">{finding.suggested_fix}</p>
          <p className="psr-muted">
            Advice only. Dismissing or viewing this finding makes no changes to source files, Review gate outcomes, or shared Activity.
          </p>
        </div>

        <dl className="psr-meta-grid">
          <div>
            <dt>Confidence</dt>
            <dd>{finding.confidence}</dd>
          </div>
          <div>
            <dt>Source</dt>
            <dd>{finding.source}</dd>
          </div>
          <div>
            <dt>Verification</dt>
            <dd>Automated report only; not independently verified.</dd>
          </div>
        </dl>
      </div>
    </section>
  );
}
