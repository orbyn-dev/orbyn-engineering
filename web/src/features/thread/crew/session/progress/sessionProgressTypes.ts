/** Round-21 S10/S4 wire types (W10 generated) and the UI-normalized stats view. */
import type { SessionStats } from "../../../../../generated/SessionStats";

export type { SessionDurableProgress } from "../../../../../generated/SessionDurableProgress";
export type { SessionProgressCheckpoint } from "../../../../../generated/SessionProgressCheckpoint";
export type { SessionStats } from "../../../../../generated/SessionStats";

/**
 * The subset of `SessionStats` the S10/S4 bars read; cache token sums are not shown here and stay
 * on the wire type. Absent/malformed values normalize to null, never 0.
 */
export type SessionStatsView = Pick<
  SessionStats,
  "turns" | "steps_completed" | "cache_hit_percent" | "tokens_per_second" | "effective_model" | "effective_effort" | "measured_zero" | "unknown"
>;
