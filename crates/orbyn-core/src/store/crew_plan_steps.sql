-- Migration 122. Keep task provenance after source deletion. Every delivery
-- rechecks the source and must fail closed if it has disappeared.
CREATE TABLE crew_plan_steps (
    task_id TEXT PRIMARY KEY REFERENCES crew_tasks(id) ON DELETE CASCADE,
    source_thread_id TEXT NOT NULL,
    project_id TEXT NOT NULL,
    plan_id TEXT NOT NULL,
    revision INTEGER NOT NULL,
    step_id TEXT NOT NULL,
    claimed_run_id TEXT UNIQUE,
    worker_thread_id TEXT,
    claimed_at TEXT,
    started_at TEXT,
    CHECK ((claimed_at IS NULL) = (claimed_run_id IS NULL)),
    CHECK ((worker_thread_id IS NULL) = (claimed_run_id IS NULL)),
    CHECK (started_at IS NULL OR claimed_at IS NOT NULL)
);
CREATE INDEX crew_plan_steps_by_source ON crew_plan_steps(source_thread_id, plan_id, step_id);
