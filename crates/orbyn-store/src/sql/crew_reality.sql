-- Parallel Reality Testing runs and isolated candidates (migration 130).
-- Every candidate shares a frozen base_revision, fixture_digest, and explicit criteria.
-- Candidates remain isolated in their own branches/worktrees until normal review.

CREATE TABLE crew_reality_runs (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    title TEXT NOT NULL,
    requirement TEXT NOT NULL,
    base_revision TEXT NOT NULL,
    fixture_digest TEXT NOT NULL,
    criteria_json TEXT NOT NULL CHECK(json_valid(criteria_json)),
    time_budget_secs INTEGER NOT NULL,
    spend_budget_cents INTEGER NOT NULL,
    status TEXT NOT NULL CHECK(status IN ('proposed','running','compared','no_winner','inconclusive','cancelled')),
    winning_candidate_id TEXT,
    trade_off_summary TEXT NOT NULL DEFAULT '',
    created_by TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX crew_reality_runs_by_project
    ON crew_reality_runs(project_id, updated_at DESC);

CREATE TABLE crew_reality_candidates (
    id TEXT PRIMARY KEY,
    run_id TEXT NOT NULL REFERENCES crew_reality_runs(id) ON DELETE CASCADE,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    label TEXT NOT NULL,
    worktree_branch TEXT NOT NULL,
    worktree_path TEXT,
    status TEXT NOT NULL CHECK(status IN ('queued','running','passed','failed','timed_out','cancelled')),
    functional_passed INTEGER NOT NULL CHECK(functional_passed IN (0,1)) DEFAULT 0,
    existing_tests_passed INTEGER NOT NULL CHECK(existing_tests_passed IN (0,1)) DEFAULT 0,
    latency_p95_ms INTEGER,
    memory_peak_mb INTEGER,
    migration_compatible INTEGER NOT NULL CHECK(migration_compatible IN (0,1)) DEFAULT 0,
    offline_compatible INTEGER NOT NULL CHECK(offline_compatible IN (0,1)) DEFAULT 0,
    accessibility_passed INTEGER NOT NULL CHECK(accessibility_passed IN (0,1)) DEFAULT 0,
    security_passed INTEGER NOT NULL CHECK(security_passed IN (0,1)) DEFAULT 0,
    evidence_uri TEXT,
    metrics_json TEXT NOT NULL CHECK(json_valid(metrics_json)),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX crew_reality_candidates_by_run
    ON crew_reality_candidates(run_id, id ASC);
