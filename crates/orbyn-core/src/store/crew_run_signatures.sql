-- Migration 106: local Ed25519 signature of a final Crew run's proof (`POST /api/crew/flow/runs/{id}/verify`).
-- One row per task: the final `CrewResult` id, the canonical proof digest, the Ed25519 signature over it,
-- this device's verifying key, and when it was signed (RFC 3339).
-- Rows are removed when their task is deleted.
CREATE TABLE crew_run_signatures (
    task_id TEXT PRIMARY KEY REFERENCES crew_tasks(id) ON DELETE CASCADE,
    result_id TEXT NOT NULL CHECK(result_id GLOB 'sha256:*'),
    digest TEXT NOT NULL CHECK(digest GLOB 'sha256:*'),
    signature TEXT NOT NULL,
    public_key TEXT NOT NULL,
    signed_at TEXT NOT NULL
);
