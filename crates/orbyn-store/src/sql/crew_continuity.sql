-- Crew Continuity & Explicit Authorized Fallback Policy (migration 128).
-- Persists structured worker checkpoints, provider/model rate-limit & quota holds,
-- and per-bot fallback policies (defaulting to strict NoSilentModelSwap when absent).

CREATE TABLE crew_worker_checkpoints (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    run_id TEXT NOT NULL,
    bot_id TEXT NOT NULL,
    thread_id TEXT,
    objective TEXT NOT NULL,
    completed_steps_json TEXT NOT NULL CHECK(json_valid(completed_steps_json)),
    changed_files_json TEXT NOT NULL CHECK(json_valid(changed_files_json)),
    assumptions_json TEXT NOT NULL CHECK(json_valid(assumptions_json)),
    remaining_tasks_json TEXT NOT NULL CHECK(json_valid(remaining_tasks_json)),
    verified_evidence_json TEXT NOT NULL CHECK(json_valid(verified_evidence_json)),
    checkpoint_ref TEXT,
    replay_safety TEXT NOT NULL CHECK(replay_safety IN ('before_accept','after_accept','unknown')),
    interruption_reason TEXT,
    status TEXT NOT NULL CHECK(status IN ('active','paused_for_owner','resumed','completed','abandoned')),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX crew_worker_checkpoints_by_project
    ON crew_worker_checkpoints(project_id, status, updated_at DESC);

CREATE TABLE crew_provider_holds (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    provider TEXT NOT NULL,
    model TEXT NOT NULL,
    reason TEXT NOT NULL CHECK(reason IN ('rate_limit','quota_exhausted','signed_out','transient_outage')),
    held_until TEXT NOT NULL,
    created_at TEXT NOT NULL,
    cleared_at TEXT
);

CREATE INDEX crew_provider_holds_active
    ON crew_provider_holds(project_id, provider, model, cleared_at);

CREATE TABLE crew_fallback_policies (
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    bot_id TEXT NOT NULL,
    mode TEXT NOT NULL CHECK(mode IN ('strict','authorized_fallback')),
    ordered_targets_json TEXT NOT NULL CHECK(json_valid(ordered_targets_json)),
    require_capability_parity INTEGER NOT NULL CHECK(require_capability_parity IN (0,1)) DEFAULT 1,
    updated_by TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    PRIMARY KEY(project_id, bot_id)
);
