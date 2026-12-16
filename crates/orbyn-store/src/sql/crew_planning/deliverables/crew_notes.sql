-- Migration 60: the person's queued note and the run that keeps it, moved out of migrations.rs.
ALTER TABLE queued_messages ADD COLUMN crew_note INTEGER NOT NULL DEFAULT 0;
ALTER TABLE runs ADD COLUMN crew_note INTEGER NOT NULL DEFAULT 0;
