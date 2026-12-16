-- Migration 138: Chief checkpoint requests for running goal workers (session view + worker context).
-- One row per requested quiet/stall episode of one attempt: unique (task_id, episode_key), so a
-- re-request in the same episode dedupes and a new meaningful progress/state transition re-arms it.
CREATE TABLE IF NOT EXISTS crew_checkpoint_requests (
    id TEXT PRIMARY KEY,
    parent_thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    goal_id TEXT NOT NULL CHECK(length(goal_id) > 0),
    step_id TEXT NOT NULL CHECK(length(step_id) > 0),
    task_id TEXT NOT NULL CHECK(length(task_id) > 0),
    bot_id TEXT NOT NULL CHECK(length(bot_id) > 0),
    worker_thread_id TEXT NOT NULL CHECK(length(worker_thread_id) > 0),
    episode_key TEXT NOT NULL CHECK(length(episode_key) > 0),
    episode_kind TEXT NOT NULL CHECK(episode_kind IN ('stuck_quiet', 'possible_stall')),
    note TEXT,
    requested_by TEXT NOT NULL CHECK(length(requested_by) > 0),
    requested_at TEXT NOT NULL,
    event_marker INTEGER NOT NULL DEFAULT 0 CHECK(event_marker >= 0),
    acknowledged_at TEXT,
    acknowledged_by TEXT CHECK(acknowledged_by IN ('report', 'progress')),
    UNIQUE(task_id, episode_key)
);
CREATE INDEX IF NOT EXISTS crew_checkpoint_requests_by_parent
    ON crew_checkpoint_requests(parent_thread_id, requested_at);
CREATE INDEX IF NOT EXISTS crew_checkpoint_requests_by_worker
    ON crew_checkpoint_requests(worker_thread_id, acknowledged_at);
CREATE INDEX IF NOT EXISTS crew_checkpoint_requests_by_task
    ON crew_checkpoint_requests(task_id, requested_at);
