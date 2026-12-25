-- thread_messages is WITHOUT ROWID. Keep its composite key and give the
-- standalone FTS index a stable integer key, including across VACUUM.
CREATE TABLE IF NOT EXISTS message_keys (
    id INTEGER PRIMARY KEY,
    thread_id TEXT NOT NULL,
    run_key TEXT NOT NULL,
    message_id TEXT NOT NULL,
    UNIQUE(thread_id, run_key, message_id)
);
CREATE VIRTUAL TABLE IF NOT EXISTS message_fts USING fts5(text, tokenize='trigram');

-- Backfill and live writes share the same indexing path. An update can
-- precede the worker, in which case its key is already indexed.
CREATE TRIGGER IF NOT EXISTS message_keys_insert AFTER INSERT ON message_keys BEGIN
    INSERT INTO message_fts(rowid, text)
    SELECT NEW.id, orbyn_search_lower(text) FROM thread_messages
    WHERE (thread_id, run_key, message_id) = (NEW.thread_id, NEW.run_key, NEW.message_id);
END;
CREATE TRIGGER IF NOT EXISTS message_keys_delete AFTER DELETE ON message_keys BEGIN
    DELETE FROM message_fts WHERE rowid = OLD.id;
END;
CREATE TRIGGER IF NOT EXISTS message_search_insert AFTER INSERT ON thread_messages BEGIN
    INSERT INTO message_keys(thread_id, run_key, message_id)
    VALUES (NEW.thread_id, NEW.run_key, NEW.message_id);
END;
CREATE TRIGGER IF NOT EXISTS message_search_delete AFTER DELETE ON thread_messages BEGIN
    DELETE FROM message_keys WHERE (thread_id, run_key, message_id) =
        (OLD.thread_id, OLD.run_key, OLD.message_id);
END;
CREATE TRIGGER IF NOT EXISTS message_search_update AFTER UPDATE OF text, thread_id, run_key, message_id
ON thread_messages BEGIN
    DELETE FROM message_keys WHERE (thread_id, run_key, message_id) =
        (OLD.thread_id, OLD.run_key, OLD.message_id);
    INSERT INTO message_keys(thread_id, run_key, message_id)
    VALUES (NEW.thread_id, NEW.run_key, NEW.message_id);
END;

-- Presence of this singleton means searches must still use the old path.
CREATE TABLE IF NOT EXISTS message_search_progress (
    thread_id TEXT NOT NULL, run_key TEXT NOT NULL, message_id TEXT NOT NULL
);
INSERT INTO message_search_progress SELECT '', '', '' WHERE EXISTS (SELECT 1 FROM thread_messages)
    AND NOT EXISTS (SELECT 1 FROM message_search_progress);

CREATE VIRTUAL TABLE IF NOT EXISTS memory_fts USING fts5(
    title, lesson, why, content='memories', content_rowid='rowid', tokenize='trigram'
);
INSERT INTO memory_fts(memory_fts) VALUES ('rebuild');
CREATE TRIGGER IF NOT EXISTS memory_search_insert AFTER INSERT ON memories BEGIN
    INSERT INTO memory_fts(rowid, title, lesson, why)
    VALUES (NEW.rowid, NEW.title, NEW.lesson, NEW.why);
END;
CREATE TRIGGER IF NOT EXISTS memory_search_delete AFTER DELETE ON memories BEGIN
    INSERT INTO memory_fts(memory_fts, rowid, title, lesson, why)
    VALUES ('delete', OLD.rowid, OLD.title, OLD.lesson, OLD.why);
END;
CREATE TRIGGER IF NOT EXISTS memory_search_update AFTER UPDATE OF title, lesson, why, rowid ON memories BEGIN
    INSERT INTO memory_fts(memory_fts, rowid, title, lesson, why)
    VALUES ('delete', OLD.rowid, OLD.title, OLD.lesson, OLD.why);
    INSERT INTO memory_fts(rowid, title, lesson, why)
    VALUES (NEW.rowid, NEW.title, NEW.lesson, NEW.why);
END;
