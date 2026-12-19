import { useSyncExternalStore } from "react";

// S2: a human stop observed live in this client (never inferred from free text or a reload).
// P0 emits `stopped_by_you` only for goal attempts with human-stop evidence; direct-bot stops
// generally read back as `stopped`/null, so the live label is backed by this in-session record.
const liveStops = new Set<string>();
const listeners = new Set<() => void>();
let version = 0;

const keyOf = (threadId: string, botId: string): string => `${threadId}:${botId}`;

function emit(): void {
  version += 1;
  for (const listener of listeners) listener();
}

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

/** Clear one live observation (Continue/new launch/bot-left-stopped); a later automatic stop is then not human. */
export function clearLiveHumanStop(threadId: string, botId: string): void {
  if (!threadId || !botId) return;
  const key = keyOf(threadId, botId);
  if (!liveStops.delete(key)) return;
  emit();
}

export function clearLiveHumanStopsForThread(threadId: string): void {
  let changed = false;
  for (const key of [...liveStops]) {
    if (key.startsWith(threadId + ":")) {
      liveStops.delete(key);
      changed = true;
    }
  }
  if (changed) emit();
}

export function liveHumanStopOf(threadId: string, botId: string): boolean {
  return liveStops.has(keyOf(threadId, botId));
}

export function subscribeLiveHumanStops(listener: () => void): () => void {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

function liveStopsRevision(): number {
  return version;
}

/** Re-renders callers that derive labels for many (thread, bot) pairs from the live-stop store. */
export function useLiveHumanStopsRevision(): number {
  return useSyncExternalStore(subscribeLiveHumanStops, liveStopsRevision, () => 0);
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
