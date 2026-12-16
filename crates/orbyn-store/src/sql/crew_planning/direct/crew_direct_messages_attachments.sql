-- Migration 139: direct messages carry the snapshot of their attachments (ids, names, kinds, sizes only).
-- No bytes or paths: the attachment store owns those, and the snapshot lets a removed or declined row
-- still show what it carried.
ALTER TABLE crew_direct_messages ADD COLUMN attachments TEXT NOT NULL DEFAULT '[]';
