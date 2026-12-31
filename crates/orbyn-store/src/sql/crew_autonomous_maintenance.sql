-- Autonomous Engineering Maintenance policies and durable deduplicated jobs (migration 173).
-- Policies are opt-in per trusted project (absent row = Off).
-- Jobs deduplicate atomically on job_key and support startup reconciliation & repair caps.

CREATE TABLE crew_maintenance_policies (
    project_id TEXT PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
    policy_json TEXT NOT NULL CHECK(json_valid(policy_json)),
    policy_version TEXT NOT NULL,
    updated_by TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE crew_maintenance_jobs (
    job_key TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    workflow TEXT NOT NULL CHECK(workflow IN ('counterexamples','bug_immunity','future_state_simulator','intent_debugger','complexity_reduction','time_machine')),
    source_revision TEXT NOT NULL,
    trigger_origin TEXT NOT NULL,
    parent_job_key TEXT,
    feature_key TEXT,
    status TEXT NOT NULL CHECK(status IN ('queued','running','completed','deferred','blocked','escalated','cancelled','paused_uncertain_effect')),
    provisional_only INTEGER NOT NULL CHECK(provisional_only IN (0,1)),
    had_external_side_effect INTEGER NOT NULL CHECK(had_external_side_effect IN (0,1)),
    receipt_confirmed INTEGER NOT NULL CHECK(receipt_confirmed IN (0,1)),
    spent_time_secs INTEGER NOT NULL DEFAULT 0 CHECK(spent_time_secs >= 0),
    spent_cost_cents INTEGER NOT NULL DEFAULT 0 CHECK(spent_cost_cents >= 0),
    summary TEXT NOT NULL,
    escalation_reason TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX crew_maintenance_jobs_by_project_status
    ON crew_maintenance_jobs(project_id, status, updated_at DESC);

CREATE INDEX crew_maintenance_jobs_by_project_feature_rev
    ON crew_maintenance_jobs(project_id, feature_key, source_revision);
