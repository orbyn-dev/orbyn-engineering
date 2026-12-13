-- Migration 122. A null payload closes this attachment without erasing its history.
CREATE TABLE session_plan_revisions (
    thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    revision INTEGER NOT NULL CHECK (revision BETWEEN 1 AND 4294967295),
    project_id TEXT NOT NULL,
    -- An empty ID reserves a revision for a move before the first attachment.
    plan_id TEXT NOT NULL CHECK (plan_id <> '' OR payload IS NULL),
    payload TEXT,
    created_at TEXT NOT NULL,
    PRIMARY KEY (thread_id, revision)
);
