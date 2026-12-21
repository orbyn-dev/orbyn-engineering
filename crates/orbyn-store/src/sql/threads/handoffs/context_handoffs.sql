-- Migration 160: structured context handoff ledger and per-engine session watermarks.
CREATE TABLE IF NOT EXISTS context_handoffs (
    id TEXT PRIMARY KEY,
    thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    source_engine TEXT,
    target_engine TEXT,
    strategy TEXT NOT NULL,
    status TEXT NOT NULL,
    through_seq INTEGER NOT NULL,
    summary_text TEXT NOT NULL,
    included_items_json TEXT NOT NULL DEFAULT '[]',
    omitted_item_ids_json TEXT NOT NULL DEFAULT '[]',
    omitted_count INTEGER NOT NULL DEFAULT 0,
    estimated_tokens INTEGER NOT NULL DEFAULT 0,
    token_budget INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    consumed_at TEXT,
    consumed_by_run_id TEXT
);

CREATE INDEX IF NOT EXISTS idx_context_handoffs_thread_status
    ON context_handoffs(thread_id, status, created_at DESC);

CREATE TABLE IF NOT EXISTS provider_thread_sessions (
    thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    engine TEXT NOT NULL,
    engine_session TEXT,
    last_seen_run_ordinal INTEGER NOT NULL DEFAULT 0,
    last_seen_seq INTEGER NOT NULL DEFAULT 0,
    last_used_tokens INTEGER,
    last_max_tokens INTEGER,
    auto_compact_threshold INTEGER,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (thread_id, engine)
);
