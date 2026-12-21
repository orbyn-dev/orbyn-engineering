-- Migration 159: versioned Crew workflow templates and automation workflow bindings.
ALTER TABLE crew_workflows ADD COLUMN version INTEGER NOT NULL DEFAULT 1;
ALTER TABLE crew_workflows ADD COLUMN revision TEXT NOT NULL DEFAULT '';
ALTER TABLE scheduled_tasks ADD COLUMN crew_workflow_json TEXT;
