-- Migration 164: trigram FTS5 indexes for thread_messages (standalone, WITHOUT ROWID)
-- and memories (external-content synced) for fast case-insensitive substring search.

CREATE TABLE IF NOT EXISTS thread_messages_fts_map (
    fts_id INTEGER PRIMARY KEY,
    thread_id TEXT NOT NULL,
    run_key TEXT NOT NULL,
    message_id TEXT NOT NULL,
    UNIQUE(thread_id, run_key, message_id)
);

CREATE VIRTUAL TABLE IF NOT EXISTS thread_messages_fts USING fts5(
    text,
    tokenize='trigram'
);

CREATE TRIGGER IF NOT EXISTS thread_messages_fts_ai
AFTER INSERT ON thread_messages
BEGIN
    INSERT INTO thread_messages_fts_map (thread_id, run_key, message_id)
    VALUES (NEW.thread_id, NEW.run_key, NEW.message_id);
    INSERT INTO thread_messages_fts (rowid, text)
    VALUES (last_insert_rowid(), NEW.text);
END;

CREATE TRIGGER IF NOT EXISTS thread_messages_fts_au
AFTER UPDATE OF text ON thread_messages
WHEN OLD.text IS NOT NEW.text
BEGIN
    UPDATE thread_messages_fts
    SET text = NEW.text
    WHERE rowid = (
        SELECT fts_id FROM thread_messages_fts_map
        WHERE thread_id = OLD.thread_id
          AND run_key = OLD.run_key
          AND message_id = OLD.message_id
    );
END;

CREATE TRIGGER IF NOT EXISTS thread_messages_fts_ad
AFTER DELETE ON thread_messages
BEGIN
    DELETE FROM thread_messages_fts
    WHERE rowid = (
        SELECT fts_id FROM thread_messages_fts_map
        WHERE thread_id = OLD.thread_id
          AND run_key = OLD.run_key
          AND message_id = OLD.message_id
    );
    DELETE FROM thread_messages_fts_map
    WHERE thread_id = OLD.thread_id
      AND run_key = OLD.run_key
      AND message_id = OLD.message_id;
END;

INSERT OR IGNORE INTO thread_messages_fts_map (thread_id, run_key, message_id)
SELECT thread_id, run_key, message_id FROM thread_messages;

INSERT INTO thread_messages_fts (rowid, text)
SELECT fm.fts_id, m.text
FROM thread_messages_fts_map fm
JOIN thread_messages m
  ON m.thread_id = fm.thread_id
 AND m.run_key = fm.run_key
 AND m.message_id = fm.message_id
WHERE NOT EXISTS (
    SELECT 1 FROM thread_messages_fts f WHERE f.rowid = fm.fts_id
);

-- External-content FTS5 bound to `memories.rowid`; SQLite's `VACUUM` preserves rowids
-- via `xferOptimization` without renumbering existing rows.
CREATE VIRTUAL TABLE IF NOT EXISTS memories_fts USING fts5(
    title,
    lesson,
    why,
    content='memories',
    content_rowid='rowid',
    tokenize='trigram'
);

CREATE TRIGGER IF NOT EXISTS memories_fts_ai
AFTER INSERT ON memories
BEGIN
    INSERT INTO memories_fts (rowid, title, lesson, why)
    VALUES (NEW.rowid, NEW.title, NEW.lesson, NEW.why);
END;

CREATE TRIGGER IF NOT EXISTS memories_fts_ad
AFTER DELETE ON memories
BEGIN
    INSERT INTO memories_fts (memories_fts, rowid, title, lesson, why)
    VALUES ('delete', OLD.rowid, OLD.title, OLD.lesson, OLD.why);
END;

CREATE TRIGGER IF NOT EXISTS memories_fts_au
AFTER UPDATE OF title, lesson, why ON memories
WHEN OLD.title IS NOT NEW.title
  OR OLD.lesson IS NOT NEW.lesson
  OR OLD.why IS NOT NEW.why
BEGIN
    INSERT INTO memories_fts (memories_fts, rowid, title, lesson, why)
    VALUES ('delete', OLD.rowid, OLD.title, OLD.lesson, OLD.why);
    INSERT INTO memories_fts (rowid, title, lesson, why)
    VALUES (NEW.rowid, NEW.title, NEW.lesson, NEW.why);
END;

INSERT INTO memories_fts (memories_fts) VALUES ('rebuild');
