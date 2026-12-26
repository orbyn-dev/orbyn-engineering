-- Receipts survive queue promotion and removal. The prompt is never copied here.
CREATE TABLE send_attempts (
    thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    attempt_key TEXT NOT NULL,
    digest TEXT NOT NULL,
    receipt TEXT NOT NULL,
    PRIMARY KEY(thread_id, attempt_key)
) WITHOUT ROWID;
