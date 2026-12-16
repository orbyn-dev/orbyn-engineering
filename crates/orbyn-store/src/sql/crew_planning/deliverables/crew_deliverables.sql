-- Migration 137: explicit deliverables selected for a parent conversation (plan P1).
-- One row per (parent_thread_id, path): a final file presented with its producing attempt, candidate
-- revision, sha256 digest and size. Re-presenting the same path updates the row in place; the unique
-- key is (parent_thread_id, path), so one thread cannot hold two rows for one path.
CREATE TABLE IF NOT EXISTS crew_deliverables (
    parent_thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    task_id TEXT NOT NULL CHECK(length(task_id) > 0),
    attempt_id TEXT NOT NULL CHECK(length(attempt_id) > 0),
    path TEXT NOT NULL CHECK(length(path) > 0),
    producing_bot_id TEXT NOT NULL CHECK(length(producing_bot_id) > 0),
    revision TEXT NOT NULL CHECK(length(revision) > 0),
    digest TEXT NOT NULL CHECK(length(digest) = 64),
    size INTEGER NOT NULL CHECK(size >= 0),
    selected_by TEXT NOT NULL CHECK(length(selected_by) > 0),
    selected_at TEXT NOT NULL,
    PRIMARY KEY (parent_thread_id, path)
);
CREATE INDEX IF NOT EXISTS crew_deliverables_by_task ON crew_deliverables(parent_thread_id, task_id);
