
ALTER TABLE threads ADD COLUMN permission_mode TEXT NOT NULL DEFAULT 'supervised';
ALTER TABLE threads ADD COLUMN plan_mode INTEGER NOT NULL DEFAULT 0;
CREATE TABLE queued_messages (
    id TEXT PRIMARY KEY,
    thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    prompt TEXT NOT NULL,
    attachment_ids TEXT NOT NULL,
    held INTEGER NOT NULL DEFAULT 0,
    -- Sent next, ahead of the order, and not held by the stop it caused.
    urgent INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL
);
CREATE INDEX queued_by_thread ON queued_messages(thread_id, urgent);
CREATE TABLE attachments (
    id TEXT PRIMARY KEY,
    thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    mime TEXT NOT NULL,
    size INTEGER NOT NULL,
    path TEXT NOT NULL,
    created_at TEXT NOT NULL
);
CREATE INDEX attachments_by_thread ON attachments(thread_id);
