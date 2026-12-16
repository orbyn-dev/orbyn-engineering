/** Shared vocabulary for the session panel model. */
import type { SessionCheckpoint } from "../../../../generated/SessionCheckpoint";

export type { SessionCheckpoint };

export type SectionKey = "workers" | "tasks" | "jobs";
export type Tone = "good" | "wait" | "info" | "bad" | "muted";
export type WorkerGroup = "attention" | "running" | "waiting" | "settled";

export const WORKER_GROUP_ORDER: readonly WorkerGroup[] = ["attention", "running", "waiting", "settled"];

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

/** Local mirror of W5's SessionMonitoringRecord/SessionMonitoringEntry until generated TS lands. */
export interface SessionMonitoringEntry {
  code: string;
  title: string;
  reason?: string | null;
  observed_at?: string | null;
}

export interface SessionMonitoringRecord {
  at: string;
  delivered: SessionMonitoringEntry[];
  cleared: SessionMonitoringEntry[];
  active_count: number;
  no_side_effects: boolean;
  note: string;
}

/**
 * Reads the optional Chief monitoring delivery/clear record from the session view. Malformed
 * records/entries are dropped rather than guessed; bounds follow W5's read model (20 records,
 * 8 delivered, 32 cleared).
 */
export function sessionMonitoringOf(value: unknown): SessionMonitoringRecord[] {
  if (!Array.isArray(value)) return [];
  const records: SessionMonitoringRecord[] = [];
  for (const raw of value) {
    if (records.length >= 20) break;
    if (typeof raw !== "object" || raw === null || Array.isArray(raw)) continue;
    const record = raw as Record<string, unknown>;
    const at = typeof record.at === "string" && record.at.trim() ? record.at : null;
    const note = typeof record.note === "string" ? record.note.trim() : "";
    if (!at) continue;
    const entries = (list: unknown, cap: number): SessionMonitoringEntry[] => {
      if (!Array.isArray(list)) return [];
      const out: SessionMonitoringEntry[] = [];
      for (const rawEntry of list) {
        if (out.length >= cap) break;
        if (typeof rawEntry !== "object" || rawEntry === null || Array.isArray(rawEntry)) continue;
        const entry = rawEntry as Record<string, unknown>;
        const code = typeof entry.code === "string" && entry.code.trim() ? entry.code.trim() : null;
        const title = typeof entry.title === "string" && entry.title.trim() ? entry.title.trim() : null;
        if (!code || !title) continue;
        const reason = typeof entry.reason === "string" && entry.reason.trim() ? entry.reason.trim() : undefined;
        const observed = typeof entry.observed_at === "string" && entry.observed_at.trim() ? entry.observed_at : undefined;
        out.push({ code, title, ...(reason ? { reason } : {}), ...(observed ? { observed_at: observed } : {}) });
      }
      return out;
    };
    records.push({
      at,
      delivered: entries(record.delivered, 8),
      cleared: entries(record.cleared, 32),
      active_count: typeof record.active_count === "number" && Number.isFinite(record.active_count) && record.active_count >= 0 ? record.active_count : 0,
      no_side_effects: record.no_side_effects === true,
      note,
    });
  }
  return records;
}
