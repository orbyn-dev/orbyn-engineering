-- Migration 112: local retention tombstones for pruned Crew evidence artifact blobs.
-- Immutable `crew_evidence` rows keep their content-addressed artifact hashes; this table records
-- when and why a task's local artifact files were pruned from disk.
CREATE TABLE crew_artifact_prunes (
    task_id TEXT NOT NULL REFERENCES crew_tasks(id) ON DELETE CASCADE,
    hash TEXT NOT NULL CHECK(hash GLOB 'sha256:*'),
    pruned_at TEXT NOT NULL,
    pruned_reason TEXT NOT NULL CHECK(pruned_reason IN ('retention', 'manual')),
    audit_id INTEGER NOT NULL REFERENCES audit_events(id),
    PRIMARY KEY (task_id, hash)
);
CREATE TRIGGER crew_artifact_prunes_immutable BEFORE UPDATE ON crew_artifact_prunes
BEGIN SELECT RAISE(ABORT, 'crew objects are immutable'); END;
