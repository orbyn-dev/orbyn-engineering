import { useSyncExternalStore } from "react";

const pending = new Set<string>();
const listeners = new Set<() => void>();
let version = 0;

function emit(): void {
  version += 1;
  let firstError: unknown;
  let hasError = false;
  for (const listener of [...listeners]) {
    try {
      listener();
    } catch (error) {
      if (!hasError) {
        firstError = error;
        hasError = true;
      }
    }
  }
  if (hasError) throw firstError;
}

export const botStopKey = (threadId: string, botId: string): string => JSON.stringify(["bot", threadId, botId]);
export const botAllStopKey = (threadId: string): string => JSON.stringify(["bot-all", threadId]);
export const jobStopKey = (threadId: string, taskId: string): string => JSON.stringify(["job", threadId, taskId]);
export const goalStopKey = (goalId: string): string => JSON.stringify(["goal", goalId]);

export function isPending(key: string): boolean {
  return pending.has(key);
}

export function subscribePendingStops(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function usePendingStop(key: string | null | undefined): boolean {
  return useSyncExternalStore(
    subscribePendingStops,
    () => (key ? pending.has(key) : false),
    () => false,
  );
}

export function usePendingStopsRevision(): number {
  return useSyncExternalStore(
    subscribePendingStops,
    () => version,
    () => 0,
  );
}

/**
 * Runs a stop write at most once per scope key across remounts and hook instances.
 * Returns `false` (no-op) if `key` is already in flight; always releases the slot in `finally`.
 */
export function runPendingStop<T>(key: string, fn: () => Promise<T> | T): Promise<T> | false {
  if (!key || pending.has(key)) return false;
  pending.add(key);
  let task: Promise<T>;
  try {
    emit();
    task = Promise.resolve(fn());
  } catch (error) {
    pending.delete(key);
    try { emit(); } catch { /* keep original error */ }
    return Promise.reject(error);
  }
  return task.finally(() => {
    if (pending.delete(key)) {
      try { emit(); } catch { /* key already released */ }
    }
  });
}

export function resetPendingStopsForTests(): void {
  if (pending.size === 0) return;
  pending.clear();
  emit();
}
