-- An existing task has no verified save-time checkout. Only an explicit save can pin one.
ALTER TABLE scheduled_tasks ADD COLUMN target_checkout TEXT;
