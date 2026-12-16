-- Counterexamples ↔ Reality trusted evidence (migration 133).
-- Kept separate from Next-Gen Crew migrations 128–131 and Counterexamples migration 132.
-- A binding freezes the explicit one-to-one mapping between Reality candidates and the measured
-- Counterexamples comparison (base, fixture, scenario, runner, schedule, merge order, commits,
-- trees and physical workspaces). Gate receipts are independent verifier results at the exact
-- candidate commit/tree; raw command output is not stored, only its SHA-256 and size.
-- Never written from HTTP: the Core-owned trusted producer writes these rows in process.

CREATE TABLE IF NOT EXISTS crew_counterexample_reality_bindings (
    comparison_id TEXT PRIMARY KEY REFERENCES crew_counterexample_comparisons(id) ON DELETE CASCADE,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    reality_run_id TEXT NOT NULL REFERENCES crew_reality_runs(id) ON DELETE CASCADE,
    state TEXT NOT NULL CHECK(state IN ('bound','ready')),
    binding_digest TEXT NOT NULL,
    record TEXT NOT NULL CHECK(json_valid(record)),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE(project_id, reality_run_id)
);
CREATE INDEX IF NOT EXISTS crew_counterexample_reality_bindings_by_project
    ON crew_counterexample_reality_bindings(project_id, updated_at);

CREATE TABLE IF NOT EXISTS crew_counterexample_gate_receipts (
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    comparison_id TEXT NOT NULL,
    candidate_id TEXT NOT NULL,
    digest TEXT NOT NULL,
    record TEXT NOT NULL CHECK(json_valid(record)),
    created_at TEXT NOT NULL,
    PRIMARY KEY (project_id, comparison_id, candidate_id)
);
CREATE INDEX IF NOT EXISTS crew_counterexample_gate_receipts_by_comparison
    ON crew_counterexample_gate_receipts(project_id, comparison_id);
