-- Always-On Crew Observations, Single-Owner Runner Leases, Expiring Role Grants,
-- and Role-Scoped Workspaces (migration 129).
-- Watch/observation events are strictly deduplicated and never auto-start an agent.
-- Role grants fail closed (unset = denied) and never persist credentials.

CREATE TABLE crew_always_on_observations (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK(kind IN ('ci_failure','issue_triage','design_drift','dependency_compat','perf_regression','flaky_test','stale_pr')),
    source_key TEXT NOT NULL,
    revision TEXT NOT NULL,
    dedup_key TEXT NOT NULL,
    summary TEXT NOT NULL,
    affected_decision_ids_json TEXT NOT NULL CHECK(json_valid(affected_decision_ids_json)),
    evidence_uri TEXT,
    status TEXT NOT NULL CHECK(status IN ('open','resolved','unknown_coverage','dismissed')),
    first_seen_at TEXT NOT NULL,
    last_seen_at TEXT NOT NULL,
    resolved_at TEXT,
    UNIQUE(project_id, dedup_key)
);

CREATE INDEX crew_always_on_by_project
    ON crew_always_on_observations(project_id, status, last_seen_at DESC);

CREATE TABLE crew_runner_leases (
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    job_key TEXT NOT NULL,
    owner_host TEXT NOT NULL,
    lease_token TEXT NOT NULL,
    acquired_at TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    stuck_deadline_at TEXT NOT NULL,
    PRIMARY KEY(project_id, job_key)
);

CREATE TABLE crew_role_grants (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    role TEXT NOT NULL CHECK(role IN ('frontend','backend','designer','qa','reviewer','delivery')),
    app_id TEXT NOT NULL,
    scope TEXT NOT NULL CHECK(scope IN ('read','write','deploy_preview')),
    expires_at TEXT NOT NULL,
    revoked_at TEXT,
    granted_by TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE INDEX crew_role_grants_active
    ON crew_role_grants(project_id, role, app_id, revoked_at);

CREATE TABLE crew_role_workspaces (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    run_id TEXT NOT NULL,
    role TEXT NOT NULL CHECK(role IN ('frontend','backend','designer','qa','reviewer','delivery')),
    worktree_path TEXT,
    browser_profile_id TEXT,
    isolated_db_path TEXT,
    ephemeral_port INTEGER,
    memory_budget_mb INTEGER NOT NULL,
    status TEXT NOT NULL CHECK(status IN ('active','paused_for_takeover','torn_down')),
    created_at TEXT NOT NULL,
    torn_down_at TEXT
);

CREATE INDEX crew_role_workspaces_by_project
    ON crew_role_workspaces(project_id, status, created_at DESC);

CREATE UNIQUE INDEX crew_role_workspaces_active_port
    ON crew_role_workspaces(ephemeral_port)
    WHERE status != 'torn_down' AND ephemeral_port IS NOT NULL;
