-- Migration 143: durable idempotency index for keyed crew_delegate dispatch intents.
-- This is an index, not a scheduler, task ledger or receipt: one row maps a canonical
-- dispatch key to the real existing task. Prompts, paths and leases are not stored here.
-- Retention is bounded in the store (MAX_DISPATCH_KEYS_PER_PROJECT, 7 days, oldest first).
CREATE TABLE IF NOT EXISTS crew_dispatch_intents (
    dispatch_key TEXT PRIMARY KEY,
    project_id TEXT NOT NULL,
    thread_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    goal_id TEXT,
    step_id TEXT,
    bot_id TEXT NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS crew_dispatch_intents_by_project ON crew_dispatch_intents(project_id, created_at);
CREATE INDEX IF NOT EXISTS crew_dispatch_intents_by_task ON crew_dispatch_intents(task_id);
