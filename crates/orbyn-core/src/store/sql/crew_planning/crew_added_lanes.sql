CREATE TABLE crew_added_lanes (
    id TEXT PRIMARY KEY,
    subject_id TEXT NOT NULL REFERENCES crew_tasks(id) ON DELETE CASCADE,
    lane TEXT NOT NULL,
    instructions TEXT,
    requested_engine TEXT,
    requested_tier TEXT CHECK (requested_tier IS NULL OR requested_tier IN ('standard', 'lead')),
    when_mode TEXT NOT NULL CHECK (when_mode IN ('now', 'next_round')),
    after_pass INTEGER NOT NULL CHECK (after_pass IN (0, 1)),
    lane_task_id TEXT REFERENCES crew_tasks(id) ON DELETE SET NULL,
    state TEXT NOT NULL CHECK (state IN ('queued', 'launched', 'cancelled')),
    actor TEXT NOT NULL CHECK (actor = 'person'),
    created_unix INTEGER NOT NULL,
    updated_unix INTEGER NOT NULL
);
CREATE INDEX crew_added_lanes_subject ON crew_added_lanes(subject_id, state);
