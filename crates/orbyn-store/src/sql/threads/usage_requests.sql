-- Migration 134: request-level usage evidence. One row per observed usage event, with the
-- identity needed to deduplicate it across frames, retries and imported history, canonical
-- disjoint counters and the provider's own reported cost. Additive: older rows and readers
-- keep working; a request with no attribution records NULL/unknown rather than borrowing.
CREATE TABLE IF NOT EXISTS usage_requests (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    request_key TEXT NOT NULL UNIQUE,
    workspace TEXT,
    account TEXT NOT NULL,
    harness TEXT NOT NULL,
    backend TEXT,
    endpoint TEXT,
    runtime_version TEXT,
    session TEXT,
    run TEXT,
    bot TEXT,
    attempt INTEGER NOT NULL DEFAULT 0,
    request_id TEXT,
    sequence INTEGER NOT NULL DEFAULT 0,
    at TEXT NOT NULL,
    day TEXT NOT NULL,
    evidence TEXT NOT NULL,
    activity TEXT NOT NULL DEFAULT 'user',
    model TEXT,
    tier TEXT NOT NULL DEFAULT 'standard',
    input_tokens INTEGER,
    output_tokens INTEGER,
    cache_read_tokens INTEGER,
    cache_write_tokens INTEGER,
    prompt_tokens INTEGER,
    reasoning_tokens INTEGER,
    reasoning_in_output INTEGER NOT NULL DEFAULT 1,
    total_tokens INTEGER,
    semantics TEXT NOT NULL DEFAULT 'increment',
    operation TEXT NOT NULL DEFAULT 'billable',
    replaces_key TEXT,
    reported_cost REAL,
    reported_currency TEXT,
    parent_key TEXT,
    overlap TEXT NOT NULL DEFAULT 'none',
    raw_usage TEXT,
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS usage_requests_by_day ON usage_requests(day, id);
CREATE INDEX IF NOT EXISTS usage_requests_by_run ON usage_requests(run);
CREATE INDEX IF NOT EXISTS usage_requests_by_account ON usage_requests(account, day);

-- The connection and resolved model captured when a run starts, so a later usage event is
-- attributed to the model that actually ran rather than the thread's current model.
CREATE TABLE IF NOT EXISTS run_usage_context (
    run_id TEXT PRIMARY KEY REFERENCES runs(id) ON DELETE CASCADE,
    model TEXT,
    backend TEXT,
    endpoint TEXT,
    runtime_version TEXT,
    recorded_at TEXT NOT NULL
);
