-- Migration 153: per-task delivery deduplication for Living Decisions in live planning.
-- A matched decision version is injected once per task key; rows cascade with the project or version.
CREATE TABLE crew_decision_task_seen (
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    task_key TEXT NOT NULL,
    decision_version_id TEXT NOT NULL REFERENCES crew_decision_versions(id) ON DELETE CASCADE,
    seen_at TEXT NOT NULL,
    PRIMARY KEY (project_id, task_key, decision_version_id)
);
CREATE INDEX crew_decision_task_seen_by_version ON crew_decision_task_seen(decision_version_id);
