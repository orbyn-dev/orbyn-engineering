-- Migration 109: area autonomy promotion ('earning' state and 'promoted' event kind).
CREATE TABLE crew_area_modes_new (
    project_id TEXT NOT NULL,
    area TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN ('earning', 'follows', 'demoted')),
    tripped_at INTEGER,
    trip_reason TEXT CHECK(trip_reason IS NULL OR json_valid(trip_reason)),
    recovery_since INTEGER,
    override TEXT CHECK(override IS NULL OR override IN ('keep_ceiling', 'off')),
    override_at INTEGER,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY(project_id, area)
);
INSERT INTO crew_area_modes_new (project_id, area, state, tripped_at, trip_reason, recovery_since, override, override_at, updated_at)
SELECT project_id, area, state, tripped_at, trip_reason, recovery_since, override, override_at, updated_at
FROM crew_area_modes;
DROP TABLE crew_area_modes;
ALTER TABLE crew_area_modes_new RENAME TO crew_area_modes;

CREATE TABLE crew_area_events_new (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id TEXT NOT NULL,
    area TEXT NOT NULL,
    kind TEXT NOT NULL CHECK(kind IN ('promoted', 'demoted', 'recovery_reset', 'restored', 'override_set', 'override_cleared')),
    from_mode TEXT,
    to_mode TEXT,
    decided_by TEXT NOT NULL CHECK(decided_by IN ('breaker', 'person')),
    cause TEXT NOT NULL,
    record TEXT NOT NULL CHECK(json_valid(record)),
    at INTEGER NOT NULL,
    UNIQUE(project_id, area, kind, cause)
);
INSERT INTO crew_area_events_new (id, project_id, area, kind, from_mode, to_mode, decided_by, cause, record, at)
SELECT id, project_id, area, kind, from_mode, to_mode, decided_by, cause, record, at
FROM crew_area_events;
DROP TABLE crew_area_events;
ALTER TABLE crew_area_events_new RENAME TO crew_area_events;
CREATE INDEX crew_area_events_by_area ON crew_area_events(project_id, area, id);
CREATE TRIGGER crew_area_events_no_update BEFORE UPDATE ON crew_area_events
BEGIN SELECT RAISE(ABORT, 'crew objects are immutable'); END;
CREATE TRIGGER crew_area_events_no_delete BEFORE DELETE ON crew_area_events
BEGIN SELECT RAISE(ABORT, 'crew objects are immutable'); END;
