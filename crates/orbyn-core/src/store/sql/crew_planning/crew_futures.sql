-- Device-only opt-in. Absence of a row always means disabled.
CREATE TABLE crew_futures_settings (
    project_id TEXT PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
    enabled INTEGER NOT NULL CHECK (enabled IN (0, 1))
);
CREATE TABLE crew_futures_experiments (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    record TEXT NOT NULL CHECK (json_valid(record))
);
CREATE INDEX crew_futures_by_project ON crew_futures_experiments(project_id, id DESC);
