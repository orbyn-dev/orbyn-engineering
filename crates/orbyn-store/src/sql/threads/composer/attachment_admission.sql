-- A run owns its input before launch can append user.attachments.
ALTER TABLE attachments ADD COLUMN admitted INTEGER NOT NULL DEFAULT 0;
