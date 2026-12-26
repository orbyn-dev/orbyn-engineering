-- Remember a deliberate removal even after the now-unused attachment is cleaned up.
ALTER TABLE crew_direct_messages ADD COLUMN removed_snapshot INTEGER NOT NULL DEFAULT 0;
UPDATE crew_direct_messages SET removed_snapshot = 1
WHERE status = 'declined' AND reason = 'Removed before it started.'
  AND EXISTS (SELECT 1 FROM json_each(attachments) item
              JOIN attachment_sources source ON source.attachment_id = json_extract(item.value, '$.id'));
