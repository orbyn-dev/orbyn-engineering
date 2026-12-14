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

function shortSha(sha: string): string {
  return sha.length > 10 ? sha.slice(0, 10) : sha;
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
  const hasSelectedFiles = (preview?.selected_files.length ?? 0) > 0;
  const hasRetentionTerms = Boolean(preview?.retention_terms.trim());
  const hasSnapshot = Boolean(preview?.snapshot_digest);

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
          <div>
            <h2 className="psr-title">Private security review</h2>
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
          <select
            id="psr-project-select"
            className="psr-select"
            value={selectedProjectId}
            onChange={(e) => onSelectProject(e.target.value)}
            disabled={submitting || projects.length === 0}
          >
            {projects.length === 0 && <option value="">No projects available</option>}
            {projects.map((p) => (
              <option key={p.id} value={p.id}>
                {p.name}
                {p.trusted ? "" : " (Untrusted)"}
              </option>
            ))}
          </select>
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
                  {shortSha(preview.head_sha)}
                </dd>
              </div>
              <div>
                <dt>Eligible files</dt>
                <dd>{preview.available_files.length}</dd>
              </div>
              <div>
                <dt>Selected</dt>
                <dd>{preview.selected_files.length}</dd>
              </div>
            </dl>

            <div className="psr-section">
              <h3 className="psr-section-title">Changed text files</h3>
              {preview.available_files.length === 0 ? (
                <p className="psr-muted">No eligible changed text files found in this revision.</p>
              ) : (
                <ul className="psr-file-list">
                  {preview.available_files.map((path) => {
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

            {preview.omitted_files.length > 0 && (
              <div className="psr-section">
                <h3 className="psr-section-title">
                  Omitted files ({preview.omitted_files.length})
                </h3>
                <ul className="psr-omitted-list">
                  {preview.omitted_files.map((item) => (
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
              {preview.selected_files.length === 0 ? (
                <p className="psr-muted">
                  Select one or more changed text files above to inspect the exact redacted material before confirming.
                </p>
              ) : (
                <div className="psr-preview-list">
                  {preview.selected_files.map((file) => (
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
              <h3 className="psr-section-title">Provider and privacy disclosure</h3>
              <dl className="psr-disclosure-list">
                <div>
                  <dt>Provider &amp; model</dt>
                  <dd>
                    {preview.provider_name} · <span className="psr-mono">{preview.model_name}</span>
                  </dd>
                </div>
                <div>
                  <dt>Destination</dt>
                  <dd>{preview.destination_summary}</dd>
                </div>
                <div>
                  <dt>Retention terms</dt>
                  <dd>{preview.retention_terms}</dd>
                </div>
                <div>
                  <dt>Permissions required</dt>
                  <dd>Local authenticated owner with trusted access to this project.</dd>
                </div>
                <div>
                  <dt>Cost estimate</dt>
                  <dd>{preview.cost_estimate ?? "Estimate unavailable"}</dd>
                </div>
                <div>
                  <dt>Snapshot digest</dt>
                  <dd className="psr-mono" title={preview.snapshot_digest}>
                    {shortSha(preview.snapshot_digest)}
                  </dd>
                </div>
              </dl>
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
                      : `Reviewing ${preview.selected_files.length} confirmed ${preview.selected_files.length === 1 ? "file" : "files"} at ${shortSha(preview.head_sha)}.`}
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
