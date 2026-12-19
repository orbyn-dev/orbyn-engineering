-- Migration 150: dedicated Counterexamples comparison decision provenance.
-- Rebuilds crew_decision_versions and crew_decision_evidence to widen source_kind and
-- check_kind with 'counterexample_comparison'; every existing row is copied unchanged.
-- Child rows (scopes and evidence) are saved across the parent rebuild so an ON DELETE CASCADE
-- enabled connection cannot lose them while the parent table is replaced.
-- Forward-only; older readers keep every pre-existing value.

DROP TABLE IF EXISTS crew_decision_scopes_saved;
CREATE TABLE crew_decision_scopes_saved AS SELECT * FROM crew_decision_scopes;
DROP TABLE IF EXISTS crew_decision_evidence_saved;
CREATE TABLE crew_decision_evidence_saved AS SELECT * FROM crew_decision_evidence;

DROP TABLE IF EXISTS crew_decision_versions_new;
CREATE TABLE crew_decision_versions_new (
    id TEXT PRIMARY KEY,
    decision_id TEXT NOT NULL REFERENCES crew_decisions(id) ON DELETE CASCADE,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    version_num INTEGER NOT NULL,
    predecessor_version_id TEXT REFERENCES crew_decision_versions_new(id),
    rule_summary TEXT NOT NULL,
    choice_kind TEXT NOT NULL,
    rationale TEXT NOT NULL DEFAULT '',
    assumptions_json TEXT NOT NULL CHECK(json_valid(assumptions_json)),
    invalidation_conditions_json TEXT NOT NULL CHECK(json_valid(invalidation_conditions_json)),
    lifecycle_state TEXT NOT NULL CHECK(lifecycle_state IN ('recorded','applicable','challenged','contradicted','superseded','revalidated')),
    source_kind TEXT NOT NULL CHECK(source_kind IN ('futures_experiment','team_decision','adr_import','person_direct','counterexample_comparison')),
    source_ref_id TEXT,
    origin_revision TEXT NOT NULL,
    approved_by TEXT NOT NULL,
    created_at TEXT NOT NULL,
    UNIQUE(decision_id, version_num)
);
INSERT INTO crew_decision_versions_new (
    id, decision_id, project_id, version_num, predecessor_version_id, rule_summary, choice_kind,
    rationale, assumptions_json, invalidation_conditions_json, lifecycle_state, source_kind,
    source_ref_id, origin_revision, approved_by, created_at
)
SELECT id, decision_id, project_id, version_num, predecessor_version_id, rule_summary, choice_kind,
       rationale, assumptions_json, invalidation_conditions_json, lifecycle_state, source_kind,
       source_ref_id, origin_revision, approved_by, created_at
FROM crew_decision_versions;
DROP TABLE crew_decision_versions;
ALTER TABLE crew_decision_versions_new RENAME TO crew_decision_versions;
CREATE INDEX crew_decision_versions_by_state ON crew_decision_versions(project_id, lifecycle_state);
INSERT OR IGNORE INTO crew_decision_scopes
SELECT * FROM crew_decision_scopes_saved;

DROP TABLE IF EXISTS crew_decision_evidence_new;
CREATE TABLE crew_decision_evidence_new (
    id TEXT PRIMARY KEY,
    decision_version_id TEXT NOT NULL REFERENCES crew_decision_versions(id) ON DELETE CASCADE,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    check_id TEXT NOT NULL,
    check_kind TEXT NOT NULL CHECK(check_kind IN ('futures_replay','project_test','review_verdict','design_check','watch_observation','counterexample_comparison')),
    tested_revision TEXT NOT NULL,
    config_digest TEXT NOT NULL,
    result TEXT NOT NULL CHECK(result IN ('pass','fail','unknown')),
    evidence_uri TEXT,
    recorded_at TEXT NOT NULL
);
INSERT INTO crew_decision_evidence_new (
    id, decision_version_id, project_id, check_id, check_kind, tested_revision, config_digest,
    result, evidence_uri, recorded_at
)
SELECT id, decision_version_id, project_id, check_id, check_kind, tested_revision, config_digest,
       result, evidence_uri, recorded_at
FROM crew_decision_evidence_saved;
DROP TABLE crew_decision_evidence;
ALTER TABLE crew_decision_evidence_new RENAME TO crew_decision_evidence;
CREATE INDEX crew_decision_evidence_latest ON crew_decision_evidence(decision_version_id, tested_revision, recorded_at DESC);
DROP TABLE crew_decision_scopes_saved;
DROP TABLE crew_decision_evidence_saved;
