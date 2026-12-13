-- Migration 124. A deleted destination must not make a replay create another session.
-- Keep only its opaque identifiers until the source revision itself is deleted.
CREATE TABLE session_plan_continuations (
    source_thread_id TEXT NOT NULL,
    source_revision INTEGER NOT NULL,
    source_plan_id TEXT NOT NULL,
    project_id TEXT NOT NULL,
    target_thread_id TEXT NOT NULL UNIQUE,
    target_plan_id TEXT NOT NULL,
    created_at TEXT NOT NULL,
    revoked INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (source_thread_id, source_revision),
    FOREIGN KEY (source_thread_id, source_revision)
        REFERENCES session_plan_revisions(thread_id, revision) ON DELETE CASCADE
);
