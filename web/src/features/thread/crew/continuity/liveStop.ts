import { useSyncExternalStore } from "react";

// S2: a human stop observed live in this client (never inferred from free text or a reload).
// P0 emits `stopped_by_you` only for goal attempts with human-stop evidence; direct-bot stops
// generally read back as `stopped`/null, so the live label is backed by this in-session record.
const liveStops = new Set<string>();
const listeners = new Set<() => void>();

const keyOf = (threadId: string, botId: string): string => `${threadId}:${botId}`;

function emit(): void { for (const listener of listeners) listener(); }

export function markLiveHumanStop(threadId: string, botId: string): void {
  if (!threadId || !botId) return;
  const key = keyOf(threadId, botId);
  if (liveStops.has(key)) return;
  liveStops.add(key);
  emit();
}

export function markAllLiveHumanStops(threadId: string, botIds: readonly string[]): void {
  for (const botId of botIds) markLiveHumanStop(threadId, botId);
}

export function liveHumanStopOf(threadId: string, botId: string): boolean {
  return liveStops.has(keyOf(threadId, botId));
}

export function subscribeLiveHumanStops(listener: () => void): () => void {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

/** Test-only reset; the live record is intentionally not persisted across reloads. */
export function clearLiveHumanStopsForTest(): void {
  liveStops.clear();
  emit();
}

export function useLiveHumanStop(threadId: string, botId: string): boolean {
  return useSyncExternalStore(
    subscribeLiveHumanStops,
    () => liveHumanStopOf(threadId, botId),
    () => false,
  );
}
