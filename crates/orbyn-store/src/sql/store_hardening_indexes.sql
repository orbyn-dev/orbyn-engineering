-- Migration 144: additive indexes for restart recovery, Crew checkpoint listing,
-- usage request streaming and retention. No row changes; old databases upgrade in place.

-- Startup recovery sweeps (Store::open) match these partial indexes instead of scanning.
CREATE INDEX IF NOT EXISTS task_runs_starting
    ON task_runs(status) WHERE status = 'starting';
CREATE INDEX IF NOT EXISTS crew_futures_experiments_running
    ON crew_futures_experiments(json_extract(record, '$.status'))
    WHERE json_extract(record, '$.status') = 'running';
CREATE INDEX IF NOT EXISTS crew_counterexample_runs_running
    ON crew_counterexample_runs(json_extract(record, '$.status'))
    WHERE json_extract(record, '$.status') = 'running';
CREATE INDEX IF NOT EXISTS crew_counterexample_comparisons_running
    ON crew_counterexample_comparisons(json_extract(record, '$.state'))
    WHERE json_extract(record, '$.state') = 'running';

-- list_crew_worker_checkpoints filters by project and orders by updated_at, id.
CREATE INDEX IF NOT EXISTS crew_worker_checkpoints_by_project_updated
    ON crew_worker_checkpoints(project_id, updated_at DESC, id DESC);

-- Bounded usage request retention and effective (replacement/cumulative) streaming.
CREATE INDEX IF NOT EXISTS usage_requests_by_created
    ON usage_requests(created_at);
CREATE INDEX IF NOT EXISTS usage_requests_replacements
    ON usage_requests(replaces_key) WHERE semantics = 'replacement';
CREATE INDEX IF NOT EXISTS usage_requests_cumulative
    ON usage_requests(account, harness, session, attempt, operation, id)
    WHERE semantics = 'cumulative';
