-- Existing queued rows have no reliable source marker. Only scheduled inserts opt in.
ALTER TABLE queued_messages ADD COLUMN scheduled INTEGER NOT NULL DEFAULT 0;
-- Historical runs do not establish where their threads were at admission.
ALTER TABLE runs ADD COLUMN queued_destination TEXT;
