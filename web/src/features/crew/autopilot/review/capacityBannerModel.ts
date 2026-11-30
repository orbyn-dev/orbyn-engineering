import type { CapacityState } from "../../../../generated/CapacityState";

/** What the Review tab says about capacity: over its limit, or resumed after its paused starts began. */
export type CapacityBanner =
  | { kind: "over"; waiting: number; limit: number }
  | { kind: "resumed"; waiting: number; limit: number; began: number; at: number };

/** How close to the newest resumed start another one must be to count in the same resumption. */
const TOGETHER_SECONDS = 60;

/** The one device setting: the newest started_unix of the resumed banner a person dismissed here. */
export const RESUMED_DISMISSED_KEY = "orbyn.crew.capacityResumedDismissed";

/** The resume this device dismissed, or null when none is stored, its value is not a moment, or storage is unavailable. */
export function dismissedResumedAt(): number | null {
  try {
    const stored = globalThis.localStorage.getItem(RESUMED_DISMISSED_KEY);
    if (stored === null || stored.trim() === "") return null;
    const at = Number(stored);
    return Number.isSafeInteger(at) && at >= 0 ? at : null;
  } catch {
    return null;
  }
}

/**
 * Remembers the resumed banner for `at` as dismissed on this device. Storage that refuses the write changes nothing on screen:
 * the component's own state still hides this resume for the session.
 */
export function dismissResumedAt(at: number): void {
  try {
    globalThis.localStorage.setItem(RESUMED_DISMISSED_KEY, String(at));
  } catch {
    // A device without storage shows it again next time; this session still hides it through the component's state.
  }
}

/**
 * The banner the capacity read draws on the Review tab, or null when there is nothing to say: the queue is not paused and no
 * paused start has begun. A start still held is not a resumption.
 */
export function capacityBannerOf(state: CapacityState): CapacityBanner | null {
  if (state.paused) return { kind: "over", waiting: state.paused.waiting, limit: state.paused.limit };
  if (!state.pause_enabled) return null;
  const began = state.held.flatMap((row) =>
    row.state === "started" && typeof row.started_unix === "number" ? [row.started_unix] : [],
  );
  if (began.length === 0) return null;
  const at = Math.max(...began);
  return {
    kind: "resumed",
    waiting: state.waiting,
    limit: state.limit,
    began: began.filter((unix) => at - unix <= TOGETHER_SECONDS).length,
    at,
  };
}
