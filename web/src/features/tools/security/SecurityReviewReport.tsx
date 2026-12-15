import { useState } from "react";
import { shortSha } from "../../../lib/format";
import { NativeSelect } from "../../../ui/native";
import type {
  SecurityFindingDisposition,
  SecurityFindingSeverity,
  SecurityReviewFinding,
  SecurityReviewReport as SecurityReviewReportModel,
  SecurityReviewStatus,
} from "./securityApi";

export type SeverityFilter = "all" | SecurityFindingSeverity;
export type DispositionFilter = "all" | SecurityFindingDisposition;

export interface SecurityReviewReportProps {
  report: SecurityReviewReportModel;
  severityFilter: SeverityFilter;
  dispositionFilter: DispositionFilter;
  deleting: boolean;
  error: string | null;
  onSeverityFilterChange: (next: SeverityFilter) => void;
  onDispositionFilterChange: (next: DispositionFilter) => void;
  onSelectFinding: (finding: SecurityReviewFinding) => void;
  onDeleteReport: () => void;
  onStartNewReview: () => void;
}

const STATUS_LABELS: Record<SecurityReviewStatus, string> = {
  completed: "Completed",
  partial: "Partial coverage",
  cancelled: "Cancelled",
  unavailable: "Unavailable",
};

const SEVERITY_LABELS: Record<SecurityFindingSeverity, string> = {
  critical: "Critical",
  high: "High",
  medium: "Medium",
  low: "Low",
  info: "Info",
};

export function SecurityReviewReport({
  report,
  severityFilter,
  dispositionFilter,
  deleting,
  error,
  onSeverityFilterChange,
  onDispositionFilterChange,
  onSelectFinding,
  onDeleteReport,
  onStartNewReview,
}: SecurityReviewReportProps) {
  const [confirmDelete, setConfirmDelete] = useState(false);

  const filteredFindings = report.findings.filter((finding) => {
    if (severityFilter !== "all" && finding.severity !== severityFilter) return false;
    if (dispositionFilter !== "all" && finding.disposition !== dispositionFilter) return false;
    return true;
  });

  return (
    <section className="psr-report" aria-label="Private security review report">
      <div className="psr-card">
        <div className="psr-card-head">
          <div>
            <div className="psr-title-row">
              <h2 className="psr-title">Private review report</h2>
              <span className={`psr-status-badge psr-status-${report.status}`}>
                {STATUS_LABELS[report.status]}
              </span>
            </div>
            <p className="psr-subtitle">
              {report.project_name} · {report.provider_name} ({report.model_name}) · {report.created_at}
            </p>
          </div>
          <div className="psr-head-actions">
            <button type="button" className="psr-btn-ghost" onClick={onStartNewReview}>
              New review
            </button>
            {!confirmDelete ? (
              <button
                type="button"
                className="psr-btn-danger-ghost"
                onClick={() => setConfirmDelete(true)}
                disabled={deleting}
              >
                Delete report
              </button>
            ) : (
              <div className="psr-delete-confirm" role="alertdialog" aria-label="Confirm report deletion">
                <span className="psr-delete-note">
                  Deletes local findings and index entries. Any separate provider retention follows its own policy.
                </span>
                <button
                  type="button"
                  className="psr-btn-danger"
                  onClick={() => {
                    setConfirmDelete(false);
                    onDeleteReport();
                  }}
                  disabled={deleting}
                >
                  {deleting ? "Deleting…" : "Confirm delete"}
                </button>
                <button
                  type="button"
                  className="psr-btn-ghost"
                  onClick={() => setConfirmDelete(false)}
                  disabled={deleting}
                >
                  Cancel
                </button>
              </div>
            )}
          </div>
        </div>

        {error && (
          <div className="psr-banner psr-banner-danger" role="alert">
            {error}
          </div>
        )}

        {report.stale && (
          <div className="psr-banner psr-banner-warn" role="status">
            <strong>Changes since review.</strong> This report covers revision{" "}
            <span className="psr-mono">{shortSha(report.reviewed_head_sha)}</span>
            {report.current_head_sha ? (
              <>
                {" "}
                and the checkout is now at{" "}
                <span className="psr-mono">{shortSha(report.current_head_sha)}</span>
              </>
            ) : null}
            .
          </div>
        )}

        <dl className="psr-meta-grid">
          <div>
            <dt>Reviewed revision</dt>
            <dd className="psr-mono" title={report.reviewed_head_sha}>
              {shortSha(report.reviewed_head_sha)}
            </dd>
          </div>
          <div>
            <dt>Reviewed files</dt>
            <dd>{report.reviewed_files.length}</dd>
          </div>
          <div>
            <dt>Omitted files</dt>
            <dd>{report.omitted_files.length}</dd>
          </div>
          <div>
            <dt>Local retention</dt>
            <dd>{report.retention_days} days</dd>
          </div>
        </dl>

        {report.status === "partial" && (
          <div className="psr-banner psr-banner-warn" role="status">
            <strong>Partial coverage.</strong> Not all selected material could be reviewed. Do not treat this report as complete.
          </div>
        )}

        {report.status === "cancelled" && (
          <div className="psr-banner psr-banner-warn" role="status">
            <strong>Review cancelled.</strong> No complete result was produced for this request.
          </div>
        )}

        {report.status === "unavailable" && (
          <div className="psr-banner psr-banner-danger" role="status">
            <strong>Results unavailable.</strong> The review could not finish; no automatic retry was performed.
          </div>
        )}

        <div className="psr-filters" role="group" aria-label="Filter findings">
          <label className="psr-filter-field">
            <span>Severity</span>
            <NativeSelect
              ariaLabel="Filter by severity"
              className="psr-select"
              value={severityFilter}
              options={[
                { value: "all", label: "All severities" },
                { value: "critical", label: "Critical" },
                { value: "high", label: "High" },
                { value: "medium", label: "Medium" },
                { value: "low", label: "Low" },
                { value: "info", label: "Info" },
              ]}
              onChange={(value) => onSeverityFilterChange(value as SeverityFilter)}
            />
          </label>
          <label className="psr-filter-field">
            <span>Disposition</span>
            <NativeSelect
              ariaLabel="Filter by disposition"
              className="psr-select"
              value={dispositionFilter}
              options={[
                { value: "all", label: "All dispositions" },
                { value: "open", label: "Open" },
                { value: "dismissed", label: "Dismissed" },
              ]}
              onChange={(value) => onDispositionFilterChange(value as DispositionFilter)}
            />
          </label>
        </div>

        <div className="psr-section">
          {report.findings.length === 0 ? (
            report.status === "completed" ? (
              <div className="psr-empty-state">
                <strong>No concerns reported in the reviewed changes</strong>
                <p className="psr-muted">
                  Only the {report.reviewed_files.length} selected{" "}
                  {report.reviewed_files.length === 1 ? "file was" : "files were"} reviewed at{" "}
                  <span className="psr-mono">{shortSha(report.reviewed_head_sha)}</span>.
                </p>
              </div>
            ) : (
              <div className="psr-empty-state">
                <strong>No findings recorded</strong>
                <p className="psr-muted">
                  Because this review did not complete, the absence of findings does not indicate that the reviewed changes are clear.
                </p>
              </div>
            )
          ) : filteredFindings.length === 0 ? (
            <p className="psr-muted">No findings match the current filters.</p>
          ) : (
            <ul className="psr-finding-list">
              {filteredFindings.map((finding) => (
                <li key={finding.id}>
                  <button
                    type="button"
                    className="psr-finding-row"
                    onClick={() => onSelectFinding(finding)}
                  >
                    <span className={`psr-sev psr-sev-${finding.severity}`}>
                      {SEVERITY_LABELS[finding.severity]}
                    </span>
                    <span className="psr-finding-main">
                      <strong>{finding.title}</strong>
                      <span className="psr-mono psr-finding-loc">
                        {finding.path}
                        {finding.line !== null ? `:${finding.line}` : ""}
                      </span>
                    </span>
                    <span className={`psr-disp psr-disp-${finding.disposition}`}>
                      {finding.disposition === "dismissed" ? "Dismissed" : "Open"}
                    </span>
                  </button>
                </li>
              ))}
            </ul>
          )}
        </div>
      </div>
    </section>
  );
}
