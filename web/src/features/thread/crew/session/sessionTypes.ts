/** Shared vocabulary for the session panel model. */

export type SectionKey = "workers" | "tasks" | "jobs";
export type Tone = "good" | "wait" | "info" | "bad" | "muted";
export type WorkerGroup = "attention" | "running" | "waiting" | "settled";

export const WORKER_GROUP_ORDER: readonly WorkerGroup[] = ["attention", "running", "waiting", "settled"];

/** Local mirror of W5's SessionCheckpoint until generated TS lands (swap to the generated import then). */
export type CheckpointEpisode = "stuck_quiet" | "possible_stall";

export interface SessionCheckpoint {
  state: "requested" | "acknowledged";
  requested_at: string;
  episode: CheckpointEpisode;
  acknowledged_at?: string | null;
  acknowledged_by?: "report" | "progress" | null;
  note?: string | null;
}

/**
 * Reads a checkpoint defensively from a worker, attempt or notice row. A pending request never
 * carries an acknowledgement, even if stray ack fields arrive; malformed rows are Unknown (null).
 */
export function sessionCheckpointOf(value: unknown): SessionCheckpoint | null {
  if (typeof value !== "object" || value === null) return null;
  const record = value as Record<string, unknown>;
  const state = record.state === "requested" || record.state === "acknowledged" ? record.state : null;
  const requestedAt = typeof record.requested_at === "string" && record.requested_at.trim() ? record.requested_at : null;
  const episode = record.episode === "stuck_quiet" || record.episode === "possible_stall" ? record.episode : null;
  if (!state || !requestedAt || !episode) return null;
  const acknowledgedAt = state === "acknowledged" && typeof record.acknowledged_at === "string" && record.acknowledged_at.trim()
    ? record.acknowledged_at
    : null;
  const acknowledgedBy = state === "acknowledged" && (record.acknowledged_by === "report" || record.acknowledged_by === "progress")
    ? record.acknowledged_by
    : null;
  const note = typeof record.note === "string" && record.note.trim() ? record.note.trim() : null;
  return {
    state,
    requested_at: requestedAt,
    episode,
    ...(acknowledgedAt ? { acknowledged_at: acknowledgedAt } : {}),
    ...(acknowledgedBy ? { acknowledged_by: acknowledgedBy } : {}),
    ...(note ? { note } : {}),
  };
}
