/**
 * Round-21 S10/S4 wire mirrors until W10's generated `SessionDurableProgress` and `SessionStats`
 * land on `feat/session-progress-stats`; swap these to generated re-exports on the stacked branch.
 */
export interface SessionDurableProgressCheckpoint {
  state: "requested" | "acknowledged";
  requested_at: string;
  acknowledged_at?: string | null;
  acknowledged_by?: string | null;
}

/** `SessionWorker.progress` / `SessionTask.progress`: the last persisted resume/hold audit snapshot. */
export interface SessionDurableProgress {
  at: string;
  source: "crew.task.resumed" | "crew.task.restart_stopped";
  state: string | null;
  attempts: number | null;
  last_event_at: string | null;
  summary: string | null;
  checkpoint: SessionDurableProgressCheckpoint | null;
  reason: string | null;
  unknown_writes: boolean | null;
}

/** `SessionWorker.stats` / `ThreadSessionView.stats`: worker/selected-thread usage readings. */
export interface SessionStats {
  turns: number | null;
  steps_completed: number | null;
  cache_hit_percent: number | null;
  cache_read_tokens: number | null;
  cache_write_tokens: number | null;
  tokens_per_second: number | null;
  effective_model: string | null;
  effective_effort: string | null;
  measured_zero: boolean;
  unknown: boolean;
}
