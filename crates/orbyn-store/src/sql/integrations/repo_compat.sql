-- Migration 171: cross-repository compatibility matrices and pair results (#6090, docs/multi-repo.md).
CREATE TABLE IF NOT EXISTS repo_compat_matrices (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    service_repo_id TEXT NOT NULL,
    service_repo_name TEXT NOT NULL,
    client_repo_id TEXT NOT NULL,
    client_repo_name TEXT NOT NULL,
    service_current_ref TEXT NOT NULL,
    service_current_sha TEXT NOT NULL,
    service_candidate_ref TEXT NOT NULL,
    service_candidate_sha TEXT NOT NULL,
    client_current_ref TEXT NOT NULL,
    client_current_sha TEXT NOT NULL,
    client_candidate_ref TEXT NOT NULL,
    client_candidate_sha TEXT NOT NULL,
    check_json TEXT NOT NULL,
    check_fingerprint TEXT NOT NULL,
    environment_fingerprint TEXT NOT NULL,
    generation INTEGER NOT NULL DEFAULT 1,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS repo_compat_matrices_by_project ON repo_compat_matrices(project_id, created_at);

CREATE TABLE IF NOT EXISTS repo_compat_pairs (
    matrix_id TEXT NOT NULL REFERENCES repo_compat_matrices(id) ON DELETE CASCADE,
    pair TEXT NOT NULL,
    service_sha TEXT NOT NULL,
    client_sha TEXT NOT NULL,
    check_fingerprint TEXT NOT NULL,
    environment_fingerprint TEXT NOT NULL,
    outcome TEXT NOT NULL,
    exit_code INTEGER,
    duration_ms INTEGER,
    evidence TEXT,
    stale INTEGER NOT NULL DEFAULT 0,
    stale_reason TEXT,
    finished_at TEXT,
    PRIMARY KEY (matrix_id, pair)
) WITHOUT ROWID;
