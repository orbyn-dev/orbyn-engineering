-- Crew Connected Conditional Routines & Autonomous Engineering Maintenance (migration 130).
-- Routine chains reject cycles statically, cap runtime hops, deduplicate by (routine_id, source_revision),
-- respect quiet hours, and pause for human approval before any mutating step.
-- Feature health tracks verified -> at_risk -> invalidated -> restored without treating model confidence
-- as proof, caps repair attempts per revision, and preserves all evidence when watcher is disabled.

CREATE TABLE crew_routine_chains (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    trigger_kind TEXT NOT NULL CHECK(trigger_kind IN ('design_change','ci_failure','dependency_update','decision_challenged','schedule')),
    next_routine_id TEXT REFERENCES crew_routine_chains(id) ON DELETE SET NULL,
    action_kind TEXT NOT NULL CHECK(action_kind IN ('compare_design_drift','run_visual_check','prepare_correction','independent_review','prepare_linked_pr','revalidate_feature')),
    requires_approval INTEGER NOT NULL CHECK(requires_approval IN (0,1)) DEFAULT 1,
    quiet_hours_start INTEGER,
    quiet_hours_end INTEGER,
    enabled INTEGER NOT NULL CHECK(enabled IN (0,1)) DEFAULT 1,
    created_by TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX crew_routine_chains_by_project
    ON crew_routine_chains(project_id, enabled);

CREATE TABLE crew_routine_receipts (
    routine_id TEXT NOT NULL REFERENCES crew_routine_chains(id) ON DELETE CASCADE,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    source_revision TEXT NOT NULL,
    hop_count INTEGER NOT NULL,
    status TEXT NOT NULL CHECK(status IN ('dispatched','paused_for_approval','skipped_quiet_hours','completed','failed')),
    recorded_at TEXT NOT NULL,
    PRIMARY KEY(routine_id, source_revision)
);

CREATE INDEX crew_routine_receipts_by_project
    ON crew_routine_receipts(project_id, status, recorded_at DESC);

CREATE TABLE crew_feature_health (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    feature_key TEXT NOT NULL,
    title TEXT NOT NULL,
    health_state TEXT NOT NULL CHECK(health_state IN ('verified','at_risk','invalidated','restored')),
    bound_decision_ids_json TEXT NOT NULL CHECK(json_valid(bound_decision_ids_json)),
    bound_check_ids_json TEXT NOT NULL CHECK(json_valid(bound_check_ids_json)),
    bound_paths_json TEXT NOT NULL CHECK(json_valid(bound_paths_json)),
    bound_design_frames_json TEXT NOT NULL CHECK(json_valid(bound_design_frames_json)),
    verified_revision TEXT,
    last_checked_at TEXT,
    repair_revision TEXT,
    repair_attempts_for_rev INTEGER NOT NULL DEFAULT 0,
    watcher_enabled INTEGER NOT NULL CHECK(watcher_enabled IN (0,1)) DEFAULT 1,
    evidence_uri TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE(project_id, feature_key)
);

CREATE INDEX crew_feature_health_by_project
    ON crew_feature_health(project_id, health_state, updated_at DESC);
