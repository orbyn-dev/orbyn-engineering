/** Round-21 S10/S4: defensive readers and honest display copy for durable progress and session stats. */
import type { SessionDurableProgress } from "../../../../../generated/SessionDurableProgress";
import type { SessionProgressCheckpoint } from "../../../../../generated/SessionProgressCheckpoint";
import type { SessionStats } from "../../../../../generated/SessionStats";
import { shortClock } from "../sessionFormat";

export type { SessionDurableProgress, SessionProgressCheckpoint, SessionStats };

/**
 * The subset of `SessionStats` the S10/S4 bars read; cache token sums are not shown here and stay
 * on the wire type. Absent/malformed values normalize to null, never 0.
 */
export type SessionStatsView = Pick<
  SessionStats,
  "turns" | "steps_completed" | "cache_hit_percent" | "tokens_per_second" | "effective_model" | "effective_effort" | "measured_zero" | "unknown"
>;

const isRecord = (value: unknown): value is Record<string, unknown> => typeof value === "object" && value !== null && !Array.isArray(value);
const textOf = (value: unknown): string | null => (typeof value === "string" && value.trim() ? value.trim() : null);
const countOf = (value: unknown): number | null => (typeof value === "number" && Number.isFinite(value) && value >= 0 ? value : null);

function checkpointOf(value: unknown): SessionProgressCheckpoint | null {
  if (!isRecord(value)) return null;
  const state = value.state === "requested" || value.state === "acknowledged" ? value.state : null;
  const requestedAt = textOf(value.requested_at);
  if (!state || !requestedAt) return null;
  const acknowledgedAt = textOf(value.acknowledged_at);
  const acknowledgedBy = textOf(value.acknowledged_by);
  return {
    state,
    requested_at: requestedAt,
    ...(acknowledgedAt ? { acknowledged_at: acknowledgedAt } : {}),
    ...(acknowledgedBy ? { acknowledged_by: acknowledgedBy } : {}),
  };
}

/** Reads W10's durable-progress record; malformed records are absent (never invented). */
export function sessionDurableProgressOf(value: unknown): SessionDurableProgress | null {
  if (!isRecord(value)) return null;
  const at = textOf(value.at);
  const source = textOf(value.source);
  if (!at || (source !== "crew.task.resumed" && source !== "crew.task.restart_stopped")) return null;
  const summaryRaw = textOf(value.summary);
  const summary = summaryRaw ? summaryRaw.slice(0, 160) : null;
  return {
    at,
    source,
    state: textOf(value.state),
    attempts: countOf(value.attempts),
    last_event_at: textOf(value.last_event_at),
    summary,
    checkpoint: checkpointOf(value.checkpoint),
    reason: textOf(value.reason),
    unknown_writes: typeof value.unknown_writes === "boolean" ? value.unknown_writes : null,
  };
}

/** Reads W10's SessionStats; absent/malformed values stay null (Unknown), never 0. */
export function sessionStatsOf(value: unknown): SessionStatsView | null {
  if (!isRecord(value)) return null;
  const percent = value.cache_hit_percent;
  const cachePercent = typeof percent === "number" && Number.isFinite(percent) && percent >= 0 && percent <= 100 ? percent : null;
  const speed = value.tokens_per_second;
  const tokensPerSecond = typeof speed === "number" && Number.isFinite(speed) && speed >= 0 ? speed : null;
  return {
    turns: countOf(value.turns),
    steps_completed: countOf(value.steps_completed),
    cache_hit_percent: cachePercent,
    tokens_per_second: tokensPerSecond,
    effective_model: textOf(value.effective_model),
    effective_effort: textOf(value.effective_effort),
    measured_zero: value.measured_zero === true,
    unknown: value.unknown === true,
  };
}

export interface DurableProgressCopy {
  /** `Last durable progress: …` — recorded summary (with audit time when known) or Unknown. */
  line: string;
  /** Honest detail only when nothing was recorded (or no report exists); null when recorded. */
  detail: string | null;
  state: "recorded" | "unknown";
}

/** `Last durable progress: <summary> · recorded HH:MM`; absent → Unknown + the no-inference detail. */
export function durableProgressCopy(progress: SessionDurableProgress | null): DurableProgressCopy {
  if (!progress) {
    return {
      state: "unknown",
      line: "Last durable progress: Unknown",
      detail: "No durable progress was recorded for this attempt; nothing is inferred.",
    };
  }
  const clock = shortClock(progress.at);
  if (progress.summary) {
    return {
      state: "recorded",
      line: "Last durable progress: " + progress.summary + (clock ? " · recorded " + clock : ""),
      detail: null,
    };
  }
  // A record exists (state/attempts/checkpoint) but no worker report: say so without inventing a report.
  if (progress.attempts !== null) {
    return {
      state: "unknown",
      line: "Last durable progress: " + progress.attempts + " attempt" + (progress.attempts === 1 ? "" : "s") + " recorded; no report yet",
      detail: "No durable progress report was recorded for this attempt; nothing is inferred.",
    };
  }
  return {
    state: "unknown",
    line: "Last durable progress: Unknown",
    detail: "No durable progress report was recorded for this attempt; nothing is inferred.",
  };
}

/** Recovery-row reading: the recorded report summary only (absent when none). */
export function durableProgressSummary(progress: SessionDurableProgress | null | undefined): string | null {
  return progress?.summary?.trim() || null;
}

export interface SessionStatRow {
  key: "steps" | "cache" | "speed" | "model" | "effort";
  label: string;
  value: string;
  /** True when the value is Unknown, so callers can style/annotate honestly. */
  unknown: boolean;
  /** Honest reason shown under an Unknown value; absent when recorded. */
  detail: string | null;
}

const EFFORT_LABEL: Record<string, string> = {
  low: "Low",
  medium: "Medium",
  high: "High",
  xhigh: "Extra high",
  extra_high: "Extra high",
  "extra high": "Extra high",
  max: "Max",
  default: "Default",
};

/** Known effort ids get their display label; other recorded values are shown verbatim. */
export function sessionEffortLabel(value: string | null): string {
  if (!value) return "Unknown";
  return EFFORT_LABEL[value.trim().toLowerCase()] ?? value.trim();
}

/** 85.87 → `85.87%`; 0 is a real measured hit rate only when the backend reported it. */
export function sessionCacheHitLabel(percent: number | null): string {
  if (percent === null) return "Unknown";
  return Number(percent.toFixed(2)) + "%";
}

/** 65 → `~65 tok/s`; 4.5 → `~4.5 tok/s`; null is Unknown (never 0). */
export function sessionSpeedLabel(value: number | null): string {
  if (value === null) return "Unknown";
  const shown = value >= 10 ? Math.round(value) : Number(value.toFixed(1));
  return "~" + shown + " tok/s";
}

/** Core can lack a cumulative token total while still recording individual counts and rates. */
export function sessionStatsStateOf(stats: SessionStatsView | null) {
  if (!stats) return "absent";
  if (stats.unknown && stats.steps_completed == null && stats.cache_hit_percent == null && stats.tokens_per_second == null) return "unknown";
  return stats.measured_zero ? "measured_zero" : "recorded";
}

/**
 * The S4 rows shared by the worker detail and the selected-thread Session stats section.
 * W10 exposes `turns` too, but the S10/S4 layout (W6/W9/QA) keeps these five bars; no step total exists
 * in the read model, so `Completed steps` shows the completed count only (never "N of M").
 */
export function sessionStatsRows(stats: SessionStatsView | null): SessionStatRow[] {
  const zero = stats?.measured_zero === true && !stats.unknown;
  const count = (value: number | null): string => {
    if (zero) return value !== null ? String(value) : "0";
    return value !== null ? value.toLocaleString("en-US") : "Unknown";
  };
  const steps = count(stats?.steps_completed ?? null);
  const cache = sessionCacheHitLabel(stats?.cache_hit_percent ?? null);
  const speed = sessionSpeedLabel(stats?.tokens_per_second ?? null);
  const model = stats?.effective_model ?? null;
  const effort = stats?.effective_effort ?? null;
  const attemptDetail = "not reported for this attempt";
  return [
    { key: "steps", label: "Completed steps", value: steps, unknown: steps === "Unknown", detail: steps === "Unknown" ? attemptDetail : null },
    { key: "cache", label: "Cache hit", value: cache, unknown: cache === "Unknown", detail: cache === "Unknown" ? attemptDetail : null },
    { key: "speed", label: "Tokens/sec", value: speed, unknown: speed === "Unknown", detail: speed === "Unknown" ? attemptDetail : null },
    { key: "model", label: "Effective model", value: model ?? "Unknown", unknown: model === null, detail: model === null ? "not reported" : null },
    { key: "effort", label: "Effort", value: sessionEffortLabel(effort), unknown: effort === null, detail: effort === null ? "not reported" : null },
  ];
}
