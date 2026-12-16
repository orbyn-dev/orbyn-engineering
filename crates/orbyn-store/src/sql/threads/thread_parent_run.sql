-- Migration 121: optional exact parent run id on delegated/subagent child threads so
-- reused worker threads never leak an earlier attempt's child into the next attempt.
ALTER TABLE threads ADD COLUMN parent_run_id TEXT;
CREATE INDEX threads_by_parent_run ON threads(parent_thread_id, parent_run_id);
