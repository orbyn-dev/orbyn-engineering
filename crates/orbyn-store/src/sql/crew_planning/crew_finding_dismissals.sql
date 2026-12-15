CREATE TABLE crew_finding_dismissals (
    finding_id TEXT PRIMARY KEY REFERENCES crew_findings(id) ON DELETE CASCADE,
    subject_id TEXT NOT NULL REFERENCES crew_tasks(id) ON DELETE CASCADE,
    lane TEXT NOT NULL,
    actor TEXT NOT NULL CHECK (actor = 'person'),
    reason TEXT,
    created_unix INTEGER NOT NULL
);
CREATE INDEX crew_finding_dismissals_subject ON crew_finding_dismissals(subject_id);
CREATE TRIGGER crew_finding_dismissals_immutable BEFORE UPDATE ON crew_finding_dismissals
BEGIN SELECT RAISE(ABORT, 'crew_finding_dismissals rows are immutable'); END;
