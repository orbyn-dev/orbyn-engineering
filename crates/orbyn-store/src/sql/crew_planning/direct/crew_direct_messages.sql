-- Migration 135: durable human-to-bot direct messages and their acknowledged state.
-- Text is not stored here: the queued prompt and the worker transcript own it.
CREATE TABLE IF NOT EXISTS crew_direct_messages (
    id TEXT PRIMARY KEY,
    parent_thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    project_id TEXT NOT NULL,
    bot_id TEXT NOT NULL,
    client_message_id TEXT NOT NULL,
    action TEXT NOT NULL CHECK (action IN ('send', 'queue', 'steer', 'continue')),
    status TEXT NOT NULL CHECK (status IN ('queued', 'accepted', 'delivered', 'declined', 'uncertain')),
    task_id TEXT,
    worker_thread_id TEXT,
    reason TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE (parent_thread_id, bot_id, client_message_id)
);
CREATE INDEX IF NOT EXISTS crew_direct_messages_by_task ON crew_direct_messages(task_id);
CREATE INDEX IF NOT EXISTS crew_direct_messages_by_thread ON crew_direct_messages(parent_thread_id, bot_id, created_at);
