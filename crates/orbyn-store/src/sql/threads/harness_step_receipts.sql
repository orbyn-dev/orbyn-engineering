-- Migration 154: durable action intent and step receipt ledger for harness turns.
-- Persisted before side-effect dispatch so interrupted turns reconcile without
-- repeating unconfirmed side effects. Additive and cascade-deleted with runs.
CREATE TABLE IF NOT EXISTS harness_step_receipts (
    run_id TEXT NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
    step_index INTEGER NOT NULL,
    call_id TEXT NOT NULL,
    tool_name TEXT NOT NULL,
    request_digest TEXT NOT NULL,
    capability_version INTEGER NOT NULL,
    target_revision TEXT,
    state TEXT NOT NULL CHECK (state IN ('intent', 'dispatched', 'completed', 'denied', 'failed', 'unknown')),
    redacted_result TEXT,
    observed_revision TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (run_id, step_index, call_id)
) WITHOUT ROWID;

CREATE INDEX IF NOT EXISTS harness_step_receipts_by_run_state
    ON harness_step_receipts (run_id, state, step_index);
