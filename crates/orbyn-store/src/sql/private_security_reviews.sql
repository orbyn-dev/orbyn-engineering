-- Owner-only local storage for Private security reviews.
-- Kept completely separate from activity, memory, threads, runs and search indexes.

CREATE TABLE IF NOT EXISTS private_security_reviews (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL,
    project_name TEXT NOT NULL,
    reviewed_head_sha TEXT NOT NULL,
    provider_name TEXT NOT NULL,
    model_name TEXT NOT NULL,
    created_at TEXT NOT NULL,
    retention_days INTEGER NOT NULL DEFAULT 30,
    status TEXT NOT NULL CHECK (status IN ('completed', 'partial', 'cancelled', 'unavailable')),
    reviewed_files_json TEXT NOT NULL,
    omitted_files_json TEXT NOT NULL,
    summary TEXT NOT NULL,
    snapshot_digest TEXT NOT NULL,
    idempotency_key TEXT NOT NULL,
    UNIQUE (project_id, idempotency_key)
);

CREATE INDEX IF NOT EXISTS private_security_reviews_by_project
    ON private_security_reviews (project_id, created_at DESC);

CREATE TABLE IF NOT EXISTS private_security_findings (
    id TEXT PRIMARY KEY,
    report_id TEXT NOT NULL REFERENCES private_security_reviews(id) ON DELETE CASCADE,
    severity TEXT NOT NULL CHECK (severity IN ('critical', 'high', 'medium', 'low', 'info')),
    title TEXT NOT NULL,
    impact TEXT NOT NULL,
    path TEXT NOT NULL,
    line INTEGER,
    redacted_evidence TEXT NOT NULL,
    confidence TEXT NOT NULL,
    suggested_fix TEXT NOT NULL,
    source TEXT NOT NULL,
    disposition TEXT NOT NULL DEFAULT 'open' CHECK (disposition IN ('open', 'dismissed'))
);

CREATE INDEX IF NOT EXISTS private_security_findings_by_report
    ON private_security_findings (report_id);
