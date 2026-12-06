-- Migration 103: allow updating runs.engine_session on terminal runs when a native rollback
-- moves the thread's engine session to a new session file (for example, Pi's fork-based
-- rollback). All other columns and the terminal state itself remain immutable.
DROP TRIGGER runs_terminal_is_final;
CREATE TRIGGER runs_terminal_is_final BEFORE UPDATE OF
    id, thread_id, engine, state, owner_epoch, error, started_at, ended_at,
    queued_message_id, engine_turn, preparation_retry_of, preparation_handoff,
    stop_requested, crew_note
    ON runs
    WHEN OLD.state IN ('completed', 'failed', 'cancelled', 'interrupted')
BEGIN
    SELECT RAISE(ABORT, 'terminal run is final');
END;
