CREATE TABLE crew_task_checks (
    id TEXT PRIMARY KEY,
    task_id TEXT NOT NULL REFERENCES crew_tasks(id) ON DELETE CASCADE,
    project_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    proves TEXT NOT NULL,
    does_not_prove TEXT,
    params TEXT NOT NULL CHECK(json_valid(params)),
    created_at TEXT NOT NULL,
    created_by TEXT NOT NULL
);
CREATE INDEX crew_task_checks_by_task ON crew_task_checks(task_id, created_at);
CREATE INDEX crew_task_checks_by_project ON crew_task_checks(project_id, created_at);
