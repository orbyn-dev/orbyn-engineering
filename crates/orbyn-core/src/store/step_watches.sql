-- Migration 121. Pull Watch is an agent wake-up. Step Watch is a local card only.
-- Each observation replaces the pending projection, so a restart needs no replay of effects.
CREATE TABLE step_watches (
    id TEXT PRIMARY KEY,
    thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    repo_id TEXT NOT NULL,
    number INTEGER NOT NULL CHECK(number BETWEEN 1 AND 4294967295),
    origin TEXT NOT NULL,
    active INTEGER NOT NULL CHECK(active IN (0,1)),
    generation INTEGER NOT NULL DEFAULT 1,
    failures INTEGER NOT NULL DEFAULT 0,
    snapshot TEXT NOT NULL,
    delivered TEXT,
    pending INTEGER NOT NULL DEFAULT 1 CHECK(pending IN (0,1))
);
CREATE UNIQUE INDEX step_watch_owner ON step_watches(thread_id,repo_id,number) WHERE active;
CREATE INDEX step_watch_project ON step_watches(project_id,thread_id);
CREATE INDEX step_watch_pending ON step_watches(pending) WHERE pending;
