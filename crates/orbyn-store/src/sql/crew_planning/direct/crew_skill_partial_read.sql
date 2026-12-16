-- Migration 136: allow a partial MCP skill delivery state in the run skill ledger.
-- Rebuilds the table to widen the observed_read_state CHECK; every existing row is copied.
-- Forward-only; old readers keep every pre-existing state value.
DROP TABLE IF EXISTS crew_run_skill_ledger_new;
CREATE TABLE crew_run_skill_ledger_new (
    id TEXT PRIMARY KEY,
    run_id TEXT NOT NULL,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    skill_name TEXT NOT NULL,
    skill_revision TEXT NOT NULL,
    selection_reason TEXT NOT NULL,
    delivery_route TEXT NOT NULL,
    observed_read_state TEXT NOT NULL CHECK(observed_read_state IN ('verified_mcp','partial_mcp','verified_fs','unobserved','unavailable')),
    obligations_json TEXT NOT NULL CHECK(json_valid(obligations_json)),
    satisfied_state TEXT NOT NULL CHECK(satisfied_state IN ('verified','failed','unknown','waived')),
    recorded_at TEXT NOT NULL
);
INSERT INTO crew_run_skill_ledger_new (
    id, run_id, project_id, skill_name, skill_revision, selection_reason,
    delivery_route, observed_read_state, obligations_json, satisfied_state, recorded_at
)
SELECT id, run_id, project_id, skill_name, skill_revision, selection_reason,
       delivery_route, observed_read_state, obligations_json, satisfied_state, recorded_at
FROM crew_run_skill_ledger;
DROP TABLE crew_run_skill_ledger;
ALTER TABLE crew_run_skill_ledger_new RENAME TO crew_run_skill_ledger;
CREATE INDEX crew_run_skill_ledger_by_run ON crew_run_skill_ledger(run_id, skill_name);
