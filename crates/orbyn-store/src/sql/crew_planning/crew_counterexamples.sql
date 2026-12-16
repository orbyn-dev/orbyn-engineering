-- Counterexamples: versioned behavioral scenarios, exploration runs and findings.
-- Scenarios are append-only versions keyed by (id, version); a revision supersedes the
-- previous row in one transaction. Runs and findings hold the closed wire record.
CREATE TABLE IF NOT EXISTS crew_counterexample_scenarios (
    id TEXT NOT NULL,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    version INTEGER NOT NULL CHECK (version >= 1),
    record TEXT NOT NULL CHECK (json_valid(record)),
    digest TEXT NOT NULL,
    status TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (id, version)
);
CREATE INDEX IF NOT EXISTS crew_counterexample_scenarios_by_project ON crew_counterexample_scenarios(project_id, updated_at);
CREATE TABLE IF NOT EXISTS crew_counterexample_runs (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    scenario_id TEXT NOT NULL,
    scenario_version INTEGER NOT NULL,
    record TEXT NOT NULL CHECK (json_valid(record)),
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS crew_counterexample_runs_by_project ON crew_counterexample_runs(project_id, created_at);
CREATE TABLE IF NOT EXISTS crew_counterexample_findings (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    run_id TEXT NOT NULL,
    record TEXT NOT NULL CHECK (json_valid(record)),
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS crew_counterexample_findings_by_project ON crew_counterexample_findings(project_id, created_at);
CREATE INDEX IF NOT EXISTS crew_counterexample_findings_by_run ON crew_counterexample_findings(project_id, run_id);
CREATE TABLE IF NOT EXISTS crew_counterexample_comparisons (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    record TEXT NOT NULL CHECK (json_valid(record)),
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS crew_counterexample_comparisons_by_project ON crew_counterexample_comparisons(project_id, created_at);
