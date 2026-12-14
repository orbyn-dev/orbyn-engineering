CREATE TABLE memories (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    lesson TEXT NOT NULL,
    why TEXT NOT NULL DEFAULT '',
    scope TEXT NOT NULL CHECK (scope IN ('project', 'personal')),
    project_id TEXT REFERENCES projects(id) ON DELETE CASCADE,
    saved_by TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('pending', 'approved', 'stale')),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    checked_at TEXT,
    deleted_at TEXT
);

CREATE INDEX memories_by_scope ON memories(deleted_at, scope, project_id, updated_at DESC);
