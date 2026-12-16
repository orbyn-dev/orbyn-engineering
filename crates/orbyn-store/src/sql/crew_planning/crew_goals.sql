-- Each goal is a bounded snapshot. The insertion sequence disambiguates equal clock readings.
CREATE TABLE crew_goals (
    seq INTEGER PRIMARY KEY,
    id TEXT NOT NULL UNIQUE,
    source_run TEXT UNIQUE,
    thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    body TEXT NOT NULL CHECK(json_valid(body) AND json_extract(body, '$.id') = id)
);
CREATE INDEX crew_goals_by_thread ON crew_goals(thread_id, seq DESC);
CREATE UNIQUE INDEX crew_goals_one_open ON crew_goals(thread_id)
    WHERE json_extract(body, '$.state') IN ('planning', 'active', 'paused');

-- Formal verification tasks are bound before routing. A later goal cannot adopt an older task.
CREATE TABLE crew_goal_candidates (
    seq INTEGER PRIMARY KEY,
    task_id TEXT NOT NULL UNIQUE REFERENCES crew_tasks(id) ON DELETE CASCADE,
    goal_id TEXT NOT NULL REFERENCES crew_goals(id) ON DELETE CASCADE,
    baseline_head TEXT NOT NULL,
    head TEXT NOT NULL CHECK(head <> baseline_head)
);
CREATE INDEX crew_goal_candidates_by_goal ON crew_goal_candidates(goal_id, seq DESC);
