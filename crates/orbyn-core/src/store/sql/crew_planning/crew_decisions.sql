-- Living Engineering Memory: versioned project decisions, scopes, verification evidence,
-- and per-run skill read-proof telemetry. Device-local; cascades when a project is removed.

CREATE TABLE crew_decisions (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    domain TEXT NOT NULL,
    setting_key TEXT,
    title TEXT NOT NULL,
    current_version_id TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    deleted_at TEXT
);
CREATE INDEX crew_decisions_by_project ON crew_decisions(project_id, deleted_at, domain);

CREATE TABLE crew_decision_versions (
    id TEXT PRIMARY KEY,
    decision_id TEXT NOT NULL REFERENCES crew_decisions(id) ON DELETE CASCADE,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    version_num INTEGER NOT NULL,
    predecessor_version_id TEXT REFERENCES crew_decision_versions(id),
    rule_summary TEXT NOT NULL,
    choice_kind TEXT NOT NULL,
    rationale TEXT NOT NULL DEFAULT '',
    assumptions_json TEXT NOT NULL CHECK(json_valid(assumptions_json)),
    invalidation_conditions_json TEXT NOT NULL CHECK(json_valid(invalidation_conditions_json)),
    lifecycle_state TEXT NOT NULL CHECK(lifecycle_state IN ('recorded','applicable','challenged','contradicted','superseded','revalidated')),
    source_kind TEXT NOT NULL CHECK(source_kind IN ('futures_experiment','team_decision','adr_import','person_direct')),
    source_ref_id TEXT,
    origin_revision TEXT NOT NULL,
    approved_by TEXT NOT NULL,
    created_at TEXT NOT NULL,
    UNIQUE(decision_id, version_num)
);
CREATE INDEX crew_decision_versions_by_state ON crew_decision_versions(project_id, lifecycle_state);

CREATE TABLE crew_decision_scopes (
    id TEXT PRIMARY KEY,
    decision_version_id TEXT NOT NULL REFERENCES crew_decision_versions(id) ON DELETE CASCADE,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    scope_kind TEXT NOT NULL CHECK(scope_kind IN ('setting_key','repo_path','path_glob','sem_symbol','design_frame','dependency')),
    scope_value TEXT NOT NULL,
    created_at TEXT NOT NULL,
    UNIQUE(decision_version_id, scope_kind, scope_value)
);
CREATE INDEX crew_decision_scopes_lookup ON crew_decision_scopes(project_id, scope_kind, scope_value);

CREATE TABLE crew_decision_evidence (
    id TEXT PRIMARY KEY,
    decision_version_id TEXT NOT NULL REFERENCES crew_decision_versions(id) ON DELETE CASCADE,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    check_id TEXT NOT NULL,
    check_kind TEXT NOT NULL CHECK(check_kind IN ('futures_replay','project_test','review_verdict','design_check','watch_observation')),
    tested_revision TEXT NOT NULL,
    config_digest TEXT NOT NULL,
    result TEXT NOT NULL CHECK(result IN ('pass','fail','unknown')),
    evidence_uri TEXT,
    recorded_at TEXT NOT NULL
);
CREATE INDEX crew_decision_evidence_latest ON crew_decision_evidence(decision_version_id, tested_revision, recorded_at DESC);

CREATE TABLE crew_run_skill_ledger (
    id TEXT PRIMARY KEY,
    run_id TEXT NOT NULL,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    skill_name TEXT NOT NULL,
    skill_revision TEXT NOT NULL,
    selection_reason TEXT NOT NULL,
    delivery_route TEXT NOT NULL,
    observed_read_state TEXT NOT NULL CHECK(observed_read_state IN ('verified_mcp','verified_fs','unobserved','unavailable')),
    obligations_json TEXT NOT NULL CHECK(json_valid(obligations_json)),
    satisfied_state TEXT NOT NULL CHECK(satisfied_state IN ('verified','failed','unknown','waived')),
    recorded_at TEXT NOT NULL
);
CREATE INDEX crew_run_skill_ledger_by_run ON crew_run_skill_ledger(run_id, skill_name);
