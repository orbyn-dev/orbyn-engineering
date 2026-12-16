-- Migration 140: project-scoped reusable Crew workflows (plan templates).
-- Steps are a bounded, secret-scanned JSON array; no prompt text, secret, private log or run evidence
-- lives anywhere else. Names are unique per project, case-insensitively.
CREATE TABLE IF NOT EXISTS crew_workflows (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    name TEXT NOT NULL COLLATE NOCASE CHECK(length(trim(name)) BETWEEN 1 AND 80),
    steps TEXT NOT NULL CHECK(json_valid(steps) AND json_type(steps) = 'array'),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE (project_id, name)
);
CREATE INDEX IF NOT EXISTS crew_workflows_by_project ON crew_workflows(project_id, name);
