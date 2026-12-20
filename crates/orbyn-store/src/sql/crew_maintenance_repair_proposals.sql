-- Bounded feature repair proposals (migration 152).
-- request_bounded_repair records one open proposal per allowed attempt so the
-- bounded repair exists as a durable record and a Needs you Inbox item instead
-- of only incrementing a counter. Passing revalidation closes open proposals.

CREATE TABLE crew_feature_repair_proposals (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    feature_id TEXT NOT NULL REFERENCES crew_feature_health(id) ON DELETE CASCADE,
    feature_key TEXT NOT NULL,
    title TEXT NOT NULL,
    revision TEXT NOT NULL,
    attempt INTEGER NOT NULL,
    reason TEXT NOT NULL,
    status TEXT NOT NULL CHECK(status IN ('open','done')) DEFAULT 'open',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX crew_feature_repair_proposals_by_project
    ON crew_feature_repair_proposals(project_id, status, created_at DESC);
