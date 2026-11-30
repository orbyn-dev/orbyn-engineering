-- Migration 94: the run a watch's template start created (docs/crew.md, "Watches"). A change row whose action is
-- `started_template` keeps that run's id, so "Open the run" opens it and not the crew's newest run; every other row, and an
-- old one, keeps NULL. No table rebuild is needed; the id is not a foreign key because a crew's runs may be pruned.
ALTER TABLE crew_watch_changes ADD COLUMN run_id TEXT CHECK(run_id IS NULL OR length(run_id) BETWEEN 1 AND 64);
