-- Migration 95: plan mode is gone from the product and the service (migration 61 had cleared every flag and runs had
-- ignored it since), so the column goes too.
ALTER TABLE threads DROP COLUMN plan_mode;
