-- Migration 146: cascade private security review reports with their project.
-- Findings already cascade from their report; existing orphaned reports are pruned.
ALTER TABLE private_security_findings RENAME TO private_security_findings_legacy;
ALTER TABLE private_security_reviews RENAME TO private_security_reviews_legacy;
CREATE TABLE private_security_reviews (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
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
CREATE TABLE private_security_findings (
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
INSERT INTO private_security_reviews
SELECT id, project_id, project_name, reviewed_head_sha, provider_name, model_name, created_at,
       retention_days, status, reviewed_files_json, omitted_files_json, summary,
       snapshot_digest, idempotency_key
FROM private_security_reviews_legacy
WHERE project_id IN (SELECT id FROM projects);
INSERT INTO private_security_findings
SELECT id, report_id, severity, title, impact, path, line, redacted_evidence, confidence,
       suggested_fix, source, disposition
FROM private_security_findings_legacy
WHERE report_id IN (SELECT id FROM private_security_reviews);
DROP TABLE private_security_findings_legacy;
DROP TABLE private_security_reviews_legacy;
CREATE INDEX IF NOT EXISTS private_security_reviews_by_project
    ON private_security_reviews (project_id, created_at DESC);
CREATE INDEX IF NOT EXISTS private_security_findings_by_report
    ON private_security_findings (report_id);
