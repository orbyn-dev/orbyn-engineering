-- Persist per-task prerequisite baseline state and each task run's next eligible run timestamp.
ALTER TABLE scheduled_tasks ADD COLUMN prerequisite_state TEXT;
ALTER TABLE task_runs ADD COLUMN next_run_at TEXT;
