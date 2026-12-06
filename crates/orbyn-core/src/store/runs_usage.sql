-- Migration 105: keep per-run token usage on `runs.usage` so a thread's cumulative token usage
-- can be aggregated across runs, while keeping terminal runs' `usage` immutable.
ALTER TABLE runs ADD COLUMN usage TEXT;
DROP TRIGGER runs_terminal_is_final;
CREATE TRIGGER runs_terminal_is_final BEFORE UPDATE OF
    id, thread_id, engine, state, owner_epoch, error, started_at, ended_at,
    queued_message_id, engine_turn, preparation_retry_of, preparation_handoff,
    stop_requested, crew_note, usage
    ON runs
    WHEN OLD.state IN ('completed', 'failed', 'cancelled', 'interrupted')
BEGIN
    SELECT RAISE(ABORT, 'terminal run is final');
END;
