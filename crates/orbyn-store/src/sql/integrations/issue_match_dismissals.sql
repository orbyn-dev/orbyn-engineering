CREATE TABLE IF NOT EXISTS issue_match_dismissals (
    source_tracker TEXT NOT NULL,
    source_scope TEXT NOT NULL,
    source_key TEXT NOT NULL,
    candidate_tracker TEXT NOT NULL,
    candidate_scope TEXT NOT NULL,
    candidate_key TEXT NOT NULL,
    dismissed_at TEXT NOT NULL,
    PRIMARY KEY (source_tracker, source_scope, source_key, candidate_tracker, candidate_scope, candidate_key)
);
