-- Migration 118: issue watches and post-run link suggestions (#3259).
CREATE TABLE issue_watches (
    thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    tracker TEXT NOT NULL,
    scope TEXT NOT NULL,
    issue_key TEXT NOT NULL,
    last_state TEXT,
    last_comment_count INTEGER NOT NULL DEFAULT 0,
    last_comment_id TEXT,
    last_checked_at TEXT,
    failures INTEGER NOT NULL DEFAULT 0,
    comment_wakes INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    PRIMARY KEY (thread_id, tracker, scope, issue_key)
);

CREATE TABLE thread_link_suggestions (
    thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    target_key TEXT NOT NULL,
    url TEXT NOT NULL,
    title TEXT,
    run_id TEXT,
    created_at TEXT NOT NULL,
    dismissed_at TEXT,
    PRIMARY KEY (thread_id, kind, target_key)
);
CREATE INDEX thread_link_suggestions_by_thread
    ON thread_link_suggestions (thread_id, dismissed_at, created_at);
