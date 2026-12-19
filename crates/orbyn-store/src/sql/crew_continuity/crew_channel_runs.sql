-- Channel bot tasks are not protocol crew tasks (their ids are not sha256 hashes of envelopes) and
-- have no crew_tasks row. Rebuild crew_runs so a channel task can still keep its crew run row for
-- accounting and budget spend, while formal task ids keep their task requirement and delete cascade.
-- Channel rows are identified by their non-sha256 task ids; the table columns are unchanged so a
-- replay over an already-upgraded database copies every row and recreates the triggers safely.
PRAGMA legacy_alter_table=ON;
ALTER TABLE crew_runs RENAME TO crew_runs_legacy;
PRAGMA legacy_alter_table=OFF;
CREATE TABLE crew_runs (
    task_id TEXT PRIMARY KEY,
    lead_thread_id TEXT NOT NULL,
    member TEXT NOT NULL,
    worker_thread_id TEXT UNIQUE,
    worktree TEXT,
    base_commit TEXT,
    attempts INTEGER NOT NULL DEFAULT 0,
    failures INTEGER NOT NULL DEFAULT 0,
    streak INTEGER NOT NULL DEFAULT 0,
    fingerprint TEXT,
    approach_changed INTEGER NOT NULL DEFAULT 0 CHECK(approach_changed IN (0, 1)),
    last_report_run TEXT,
    protected TEXT,
    verifying_since TEXT,
    index_flags TEXT,
    resumed_at TEXT,
    resume_count INTEGER NOT NULL DEFAULT 0 CHECK(resume_count >= 0),
    downtime_secs INTEGER NOT NULL DEFAULT 0 CHECK(downtime_secs >= 0)
);
INSERT INTO crew_runs (
    task_id, lead_thread_id, member, worker_thread_id, worktree, base_commit, attempts, failures,
    streak, fingerprint, approach_changed, last_report_run, protected, verifying_since, index_flags,
    resumed_at, resume_count, downtime_secs
)
SELECT task_id, lead_thread_id, member, worker_thread_id, worktree, base_commit, attempts, failures,
    streak, fingerprint, approach_changed, last_report_run, protected, verifying_since, index_flags,
    resumed_at, resume_count, downtime_secs
FROM crew_runs_legacy;
DROP TABLE crew_runs_legacy;
DROP TRIGGER IF EXISTS crew_runs_formal_task_required;
DROP TRIGGER IF EXISTS crew_tasks_delete_runs;
CREATE TRIGGER crew_runs_formal_task_required BEFORE INSERT ON crew_runs
WHEN NEW.task_id GLOB 'sha256:*' AND NOT EXISTS (SELECT 1 FROM crew_tasks WHERE id = NEW.task_id)
BEGIN SELECT RAISE(ABORT, 'crew run requires its task'); END;
CREATE TRIGGER crew_tasks_delete_runs AFTER DELETE ON crew_tasks
BEGIN DELETE FROM crew_runs WHERE task_id = OLD.id; END;
