-- Migration 162: persist immutable per-run Chief communication mode and silent-handoff marker
-- on `runs`, keeping both columns protected by `runs_terminal_is_final`.
ALTER TABLE runs ADD COLUMN chief_comms_mode TEXT;
ALTER TABLE runs ADD COLUMN chief_silent_handoff INTEGER NOT NULL DEFAULT 0;

DROP TRIGGER runs_terminal_is_final;
CREATE TRIGGER runs_terminal_is_final BEFORE UPDATE OF
    id, thread_id, engine, state, owner_epoch, error, started_at, ended_at,
    queued_message_id, engine_turn, preparation_retry_of, preparation_handoff,
    stop_requested, crew_note, usage,
    chief_comms_mode, chief_silent_handoff
    ON runs
    WHEN OLD.state IN ('completed', 'failed', 'cancelled', 'interrupted')
BEGIN
    SELECT RAISE(ABORT, 'terminal run is final');
END;
