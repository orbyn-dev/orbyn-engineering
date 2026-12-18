-- Migration 142: all-channel stall checkpoint asks (Order 4 Slice E2).
-- Extends the existing checkpoint table so non-goal channel workers get the same durable ask:
-- goal_id/step_id become nullable (both NULL for a non-goal channel task; existing goal rows keep
-- their values), and episode_kind gains repeated_failure. task_id/bot_id/worker_thread_id/parent/
-- project remain required; UNIQUE(task_id, episode_key), FKs and indexes are preserved.
-- Ordering note: C #3685 also claims migration 142 on main. Recommended landing order is
-- E1/E1t -> E2/E2t -> C/Ct, so E2 keeps 142 and C renumbers to 143 when it lands. If C lands
-- first instead, E2 renumbers 142 -> 143 at rebase (SQL filename/entry + count tests 128..=143/
-- last 143/plugins 143/docs). No C files are part of E2.
CREATE TABLE crew_checkpoint_requests_all_channel (
    id TEXT PRIMARY KEY,
    parent_thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    goal_id TEXT CHECK(goal_id IS NULL OR length(goal_id) > 0),
    step_id TEXT CHECK(step_id IS NULL OR length(step_id) > 0),
    task_id TEXT NOT NULL CHECK(length(task_id) > 0),
    bot_id TEXT NOT NULL CHECK(length(bot_id) > 0),
    worker_thread_id TEXT NOT NULL CHECK(length(worker_thread_id) > 0),
    episode_key TEXT NOT NULL CHECK(length(episode_key) > 0),
    episode_kind TEXT NOT NULL CHECK(episode_kind IN ('stuck_quiet', 'possible_stall', 'repeated_failure')),
    note TEXT,
    requested_by TEXT NOT NULL CHECK(length(requested_by) > 0),
    requested_at TEXT NOT NULL,
    event_marker INTEGER NOT NULL DEFAULT 0 CHECK(event_marker >= 0),
    acknowledged_at TEXT,
    acknowledged_by TEXT CHECK(acknowledged_by IN ('report', 'progress')),
    CHECK((goal_id IS NULL) = (step_id IS NULL)),
    UNIQUE(task_id, episode_key)
);
INSERT INTO crew_checkpoint_requests_all_channel
    (id, parent_thread_id, project_id, goal_id, step_id, task_id, bot_id, worker_thread_id,
     episode_key, episode_kind, note, requested_by, requested_at, event_marker,
     acknowledged_at, acknowledged_by)
    SELECT id, parent_thread_id, project_id, goal_id, step_id, task_id, bot_id, worker_thread_id,
           episode_key, episode_kind, note, requested_by, requested_at, event_marker,
           acknowledged_at, acknowledged_by
    FROM crew_checkpoint_requests;
DROP TABLE crew_checkpoint_requests;
ALTER TABLE crew_checkpoint_requests_all_channel RENAME TO crew_checkpoint_requests;
CREATE INDEX crew_checkpoint_requests_by_parent
    ON crew_checkpoint_requests(parent_thread_id, requested_at);
CREATE INDEX crew_checkpoint_requests_by_worker
    ON crew_checkpoint_requests(worker_thread_id, acknowledged_at);
CREATE INDEX crew_checkpoint_requests_by_task
    ON crew_checkpoint_requests(task_id, requested_at);
