-- Migration 163: additive covering, partial, and expression indexes for hot store queries.
-- Zero row rewrites; old databases upgrade in place.

-- Thread list views (4 static branches of list_threads), unread badge, snooze, and limit resume.
CREATE INDEX IF NOT EXISTS threads_live_by_project
    ON threads(project_id, (pinned_at IS NULL), position, created_at DESC)
    WHERE archived_at IS NULL;
CREATE INDEX IF NOT EXISTS threads_live_all
    ON threads((pinned_at IS NULL), position, created_at DESC)
    WHERE archived_at IS NULL;
CREATE INDEX IF NOT EXISTS threads_archived_by_project
    ON threads(project_id, (pinned_at IS NULL), position, created_at DESC)
    WHERE archived_at IS NOT NULL;
CREATE INDEX IF NOT EXISTS threads_archived_all
    ON threads((pinned_at IS NULL), position, created_at DESC)
    WHERE archived_at IS NOT NULL;
CREATE INDEX IF NOT EXISTS threads_unread_live
    ON threads(id) WHERE unread = 1 AND archived_at IS NULL;
CREATE INDEX IF NOT EXISTS threads_snoozed
    ON threads(snoozed_until) WHERE snoozed_until IS NOT NULL;
CREATE INDEX IF NOT EXISTS threads_limit_resume
    ON threads(limit_resume_at) WHERE limit_resume_at IS NOT NULL;

-- Runs: latest run lookup per thread and usage-bearing runs by effective timestamp.
CREATE INDEX IF NOT EXISTS runs_by_thread_latest
    ON runs(thread_id, started_at DESC, id DESC);
CREATE INDEX IF NOT EXISTS runs_with_usage
    ON runs(COALESCE(ended_at, started_at)) WHERE usage IS NOT NULL;

-- Thread events, items, and messages.
CREATE INDEX IF NOT EXISTS thread_events_by_run
    ON thread_events(run_id, seq);
CREATE INDEX IF NOT EXISTS thread_events_by_thread_run
    ON thread_events(thread_id, run_id, seq);
CREATE INDEX IF NOT EXISTS thread_items_by_thread_updated
    ON thread_items(thread_id, updated_at DESC);
CREATE INDEX IF NOT EXISTS thread_items_by_thread_run
    ON thread_items(thread_id, run_id, updated_at, item_id);
CREATE INDEX IF NOT EXISTS thread_messages_by_run_key
    ON thread_messages(run_key, seq);
CREATE INDEX IF NOT EXISTS thread_messages_by_thread_seq
    ON thread_messages(thread_id, seq DESC);
CREATE INDEX IF NOT EXISTS thread_messages_by_time_seq
    ON thread_messages(ts DESC, seq DESC);

-- Approvals: ASC allows forward scan for pending_for_thread and reverse scan for approvals_for_thread.
CREATE INDEX IF NOT EXISTS approvals_by_thread
    ON approvals(thread_id, created_at ASC);

-- Audit log lookups by action and per-target action history.
CREATE INDEX IF NOT EXISTS audit_events_by_action
    ON audit_events(action, id DESC);
CREATE INDEX IF NOT EXISTS audit_events_by_target_action
    ON audit_events(target, action, id DESC);

-- Crew runs, tasks, merges, and bus deliveries.
CREATE INDEX IF NOT EXISTS crew_runs_by_lead_thread
    ON crew_runs(lead_thread_id);
CREATE INDEX IF NOT EXISTS crew_runs_by_fingerprint
    ON crew_runs(fingerprint);
CREATE INDEX IF NOT EXISTS crew_tasks_by_state_updated
    ON crew_tasks(state, updated_at DESC);
CREATE INDEX IF NOT EXISTS crew_merges_by_merged_unix
    ON crew_merges(merged_unix);
CREATE INDEX IF NOT EXISTS crew_merges_waiting
    ON crew_merges(review_state, id) WHERE needs_person IS NOT NULL;
CREATE INDEX IF NOT EXISTS crew_deliveries_by_recipient_mode
    ON crew_deliveries(recipient, mode, id);
