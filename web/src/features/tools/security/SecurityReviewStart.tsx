import { shortSha } from "../../../lib/format";
import { NarrowBack } from "../../../product/ui/states";
import { NativeSelect } from "../../../ui/native";
import type { SecurityReviewPreview } from "./securityApi";

export interface SecurityProjectOption {
  id: string;
  name: string;
  trusted: boolean;
}

export interface SecurityReviewStartProps {
  projects: SecurityProjectOption[];
  selectedProjectId: string;
  selectedProject: SecurityProjectOption | null;
  preview: SecurityReviewPreview | null;
  selectedPaths: string[];
  loadingPreview: boolean;
  previewError: string | null;
  confirmed: boolean;
  submitting: boolean;
  cancelRequested: boolean;
  submitError: string | null;
  onSelectProject: (projectId: string) => void;
  onTogglePath: (path: string) => void;
  onRefreshPreview: () => void;
  onConfirmedChange: (next: boolean) => void;
  onRequestReview: () => void;
  onCancelRequest: () => void;
}

export function SecurityReviewStart({
  projects,
  selectedProjectId,
  selectedProject,
  preview,
  selectedPaths,
  loadingPreview,
  previewError,
  confirmed,
  submitting,
  cancelRequested,
  submitError,
  onSelectProject,
  onTogglePath,
  onRefreshPreview,
  onConfirmedChange,
  onRequestReview,
  onCancelRequest,
}: SecurityReviewStartProps) {
  const untrusted = selectedProject !== null && !selectedProject.trusted;
  const availableFiles = Array.isArray(preview?.available_files) ? preview.available_files : [];
  const selectedFiles = Array.isArray(preview?.selected_files) ? preview.selected_files : [];
  const availableSet = new Set(availableFiles);
  const omittedFiles = (Array.isArray(preview?.omitted_files) ? preview.omitted_files : []).filter(
    (item) => !availableSet.has(item.path),
  );
  const hasSelectedFiles = selectedFiles.length > 0;
  const hasRetentionTerms = typeof preview?.retention_terms === "string" && preview.retention_terms.trim().length > 0;
  const hasSnapshot = typeof preview?.snapshot_digest === "string" && preview.snapshot_digest.length > 0;
  const headShaLabel = typeof preview?.head_sha === "string" && preview.head_sha.length > 0 ? shortSha(preview.head_sha) : "—";
  const snapshotDigestLabel = hasSnapshot && preview ? shortSha(preview.snapshot_digest) : "—";

  const disabledReason = (() => {
    if (!selectedProject) return "Choose a project to review.";
    if (untrusted) return "Trust this project before requesting a private security review.";
    if (loadingPreview) return "Updating redacted preview…";
    if (previewError || !preview) return "Load a valid preview before submitting.";
    if (!hasSelectedFiles) return "Select at least one changed text file to review.";
    if (!hasRetentionTerms || !hasSnapshot) return "Disclosure terms and snapshot digest are required.";
    if (!confirmed) return "Confirm the redacted scope and disclosure terms above.";
    if (submitting) return "Review request is already in progress.";
    return null;
  })();

  const canSubmit = disabledReason === null;

  return (
    <section className="psr-start" aria-label="Start private security review">
      <div className="psr-card">
        <div className="psr-card-head">
          <div className="psr-card-head-main">
            <div className="psr-title-row">
              <NarrowBack />
              <h1 className="psr-title" data-page-title tabIndex={-1}>
                Private security review
              </h1>
            </div>
            <p className="psr-subtitle">
              Choose exact changed text files to review. Nothing runs automatically, and results stay in owner-only local storage.
            </p>
          </div>
          {selectedProject && selectedProject.trusted && (
            <button
              type="button"
              className="psr-btn-ghost"
              onClick={onRefreshPreview}
              disabled={loadingPreview || submitting}
            >
              Refresh scope
            </button>
          )}
        </div>

        <div className="psr-field-row">
          <label className="psr-label" htmlFor="psr-project-select">
            Project
          </label>
          <NativeSelect
            id="psr-project-select"
            className="psr-select"
            value={selectedProjectId}
            disabled={submitting || projects.length === 0}
            options={
              projects.length === 0
                ? [{ value: "", label: "No projects available" }]
                : projects.map((p) => ({ value: p.id, label: `${p.name}${p.trusted ? "" : " (Untrusted)"}` }))
            }
            onChange={onSelectProject}
          />
        </div>

        {untrusted && (
          <div className="psr-banner psr-banner-warn" role="alert">
            <strong>Project is untrusted.</strong> Trust this project folder first before previewing or requesting a private security review.
          </div>
        )}

        {previewError && (
          <div className="psr-banner psr-banner-danger" role="alert">
            {previewError}
          </div>
        )}

        {preview && !untrusted && (
          <>
            <dl className="psr-meta-grid">
              <div>
                <dt>Base revision</dt>
                <dd className="psr-mono">{preview.base_ref}</dd>
              </div>
              <div>
                <dt>Head revision</dt>
                <dd className="psr-mono" title={preview.head_sha}>
                  {headShaLabel}
                </dd>
              </div>
              <div>
                <dt>Eligible files</dt>
                <dd>{availableFiles.length}</dd>
              </div>
              <div>
                <dt>Selected</dt>
                <dd>{selectedFiles.length}</dd>
              </div>
            </dl>

            <div className="psr-section">
              <h3 className="psr-section-title">Changed text files</h3>
              {availableFiles.length === 0 ? (
                <p className="psr-muted">No eligible changed text files found in this revision.</p>
              ) : (
                <ul className="psr-file-list">
                  {availableFiles.map((path) => {
                    const checked = selectedPaths.includes(path);
                    const id = `psr-file-${path.replace(/[^a-zA-Z0-9_-]/g, "_")}`;
                    return (
                      <li key={path} className="psr-file-item">
                        <label htmlFor={id} className="psr-check-label">
                          <input
                            id={id}
                            type="checkbox"
                            checked={checked}
                            disabled={submitting}
                            onChange={() => onTogglePath(path)}
                          />
                          <span className="psr-mono">{path}</span>
                        </label>
                      </li>
                    );
                  })}
                </ul>
              )}
            </div>

            {omittedFiles.length > 0 && (
              <div className="psr-section">
                <h3 className="psr-section-title">
                  Omitted files ({omittedFiles.length})
                </h3>
                <ul className="psr-omitted-list">
                  {omittedFiles.map((item) => (
                    <li key={item.path} className="psr-omitted-item">
                      <span className="psr-mono">{item.path}</span>
                      <span className="psr-omitted-reason">{item.reason}</span>
                    </li>
                  ))}
                </ul>
              </div>
            )}

            <div className="psr-section">
              <h3 className="psr-section-title">Exact redacted material preview</h3>
              {selectedFiles.length === 0 ? (
                <p className="psr-muted">
                  Select one or more changed text files above to inspect the exact redacted material before confirming.
                </p>
              ) : (
                <div className="psr-preview-list">
                  {selectedFiles.map((file) => (
                    <div key={file.path} className="psr-preview-file">
                      <div className="psr-preview-file-head">
                        <span className="psr-mono">{file.path}</span>
                        <span className="psr-chip">
                          {file.redacted_count === 0
                            ? "No secrets redacted"
                            : `${file.redacted_count} ${file.redacted_count === 1 ? "value" : "values"} redacted`}
                        </span>
                      </div>
                      <pre className="psr-code-block">{file.redacted_preview}</pre>
                    </div>
                  ))}
                </div>
              )}
            </div>

            <div className="psr-section psr-disclosure">
              <p className="psr-disclosure-bar">
                <span>
                  {preview.provider_name} · <span className="psr-mono">{preview.model_name}</span>
                </span>
                <span aria-hidden>·</span>
                <span>{preview.destination_summary}</span>
                <span aria-hidden>·</span>
                <span>{preview.cost_estimate ?? "Estimate unavailable"}</span>
              </p>
              <details className="psr-disclosure-details">
                <summary>Disclosure details</summary>
                <dl className="psr-disclosure-list">
                  <div>
                    <dt>Retention terms</dt>
                    <dd>{preview.retention_terms}</dd>
                  </div>
                  <div>
                    <dt>Permissions required</dt>
                    <dd>Local authenticated owner with trusted access to this project.</dd>
                  </div>
                  <div>
                    <dt>Snapshot digest</dt>
                    <dd className="psr-mono" title={preview.snapshot_digest}>
                      {snapshotDigestLabel}
                    </dd>
                  </div>
                </dl>
              </details>
            </div>

            <div className="psr-confirm-box">
              <label className="psr-check-label" htmlFor="psr-confirm-checkbox">
                <input
                  id="psr-confirm-checkbox"
                  type="checkbox"
                  checked={confirmed}
                  disabled={!hasSelectedFiles || submitting}
                  onChange={(e) => onConfirmedChange(e.target.checked)}
                />
                <span>
                  I confirm that I am authorized to review these selected redacted files and understand the disclosure and retention terms.
                </span>
              </label>
            </div>

            {submitError && (
              <div className="psr-banner psr-banner-danger" role="alert">
                {submitError}
              </div>
            )}

            {submitting && (
              <div className="psr-waiting" role="status" aria-live="polite">
                <div className="psr-waiting-text">
                  <strong>{cancelRequested ? "Cancellation requested" : "Review requested"}</strong>
                  <span>
                    {cancelRequested
                      ? "Stopped local waiting. If any scoped data was already submitted, cancellation is not confirmed until the host acknowledges it."
                      : `Reviewing ${selectedFiles.length} confirmed ${selectedFiles.length === 1 ? "file" : "files"} at ${headShaLabel}.`}
                  </span>
                </div>
                <button
                  type="button"
                  className="psr-btn-ghost"
                  onClick={onCancelRequest}
                  disabled={cancelRequested}
                >
                  Cancel
                </button>
              </div>
            )}

            <div className="psr-actions">
              <button
                type="button"
                className="psr-btn-primary"
                onClick={onRequestReview}
                disabled={!canSubmit}
              >
                Request private review
              </button>
              {disabledReason && !submitting && (
                <span className="psr-disabled-reason">{disabledReason}</span>
              )}
            </div>
          </>
        )}
      </div>
    </section>
  );
}
