-- Migration 117: persistent FIFO queue for Region D channel bot tasks across restarts.
CREATE TABLE crew_bot_queue (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    task_id TEXT NOT NULL UNIQUE,
    thread_id TEXT NOT NULL,
    project_id TEXT NOT NULL,
    bot_id TEXT NOT NULL,
    item_json TEXT NOT NULL CHECK(json_valid(item_json)),
    enqueued_at TEXT NOT NULL
);
CREATE INDEX crew_bot_queue_by_session ON crew_bot_queue(thread_id, bot_id, seq);
CREATE INDEX crew_bot_queue_by_project ON crew_bot_queue(project_id, seq);
