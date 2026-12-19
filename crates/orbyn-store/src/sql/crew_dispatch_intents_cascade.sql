-- Migration 145: cascade Crew dispatch intents with their project and thread, and remove
-- them when their referenced crew task is deleted. Existing orphan rows are pruned.
DROP TRIGGER IF EXISTS crew_dispatch_intents_cleanup_task;
ALTER TABLE crew_dispatch_intents RENAME TO crew_dispatch_intents_legacy;
CREATE TABLE crew_dispatch_intents (
    dispatch_key TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    task_id TEXT NOT NULL,
    goal_id TEXT,
    step_id TEXT,
    bot_id TEXT NOT NULL,
    created_at INTEGER NOT NULL
);
INSERT INTO crew_dispatch_intents
SELECT dispatch_key, project_id, thread_id, task_id, goal_id, step_id, bot_id, created_at
FROM crew_dispatch_intents_legacy
WHERE project_id IN (SELECT id FROM projects)
  AND thread_id IN (SELECT id FROM threads);
DROP TABLE crew_dispatch_intents_legacy;
CREATE INDEX IF NOT EXISTS crew_dispatch_intents_by_project
    ON crew_dispatch_intents(project_id, created_at);
CREATE INDEX IF NOT EXISTS crew_dispatch_intents_by_task
    ON crew_dispatch_intents(task_id);
CREATE TRIGGER IF NOT EXISTS crew_dispatch_intents_cleanup_task
AFTER DELETE ON crew_tasks
BEGIN
    DELETE FROM crew_dispatch_intents WHERE task_id = OLD.id;
END;
