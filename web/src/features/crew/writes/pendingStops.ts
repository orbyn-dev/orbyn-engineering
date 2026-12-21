import { useSyncExternalStore } from "react";

export const PENDING_STOPS_CHANNEL = "orbyn:pending-stops";

type PendingStopMessage =
  | { type: "start"; key: string }
  | { type: "end"; key: string };

const pending = new Set<string>();
const listeners = new Set<() => void>();
let version = 0;
let channel: BroadcastChannel | null = null;

function emitSafe(): void {
  try {
    emit();
  } catch {
    /* ignore listener error on remote sync */
  }
}

function ensureChannel(): BroadcastChannel | null {
  if (channel !== null) return channel;
  if (typeof BroadcastChannel === "undefined") return null;
  try {
    const ch = new BroadcastChannel(PENDING_STOPS_CHANNEL);
    ch.onmessage = (event: MessageEvent<unknown>) => {
      const data = event.data as Partial<PendingStopMessage> | null | undefined;
      if (!data || typeof data !== "object" || typeof data.key !== "string" || !data.key) return;
      if (data.type === "start") {
        if (!pending.has(data.key)) {
          pending.add(data.key);
          emitSafe();
        }
      } else if (data.type === "end") {
        if (pending.delete(data.key)) {
          emitSafe();
        }
      }
    };
    channel = ch;
    return ch;
  } catch {
    return null;
  }
}

function broadcastStop(msg: PendingStopMessage): void {
  const ch = ensureChannel();
  if (!ch) return;
  try {
    ch.postMessage(msg);
  } catch {
    /* cross-window sync is best-effort */
  }
}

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
  ensureChannel();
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
  ensureChannel();
  if (!key || pending.has(key)) return false;
  pending.add(key);
  broadcastStop({ type: "start", key });
  let task: Promise<T>;
  try {
    emit();
    task = Promise.resolve(fn());
  } catch (error) {
    pending.delete(key);
    broadcastStop({ type: "end", key });
    try { emit(); } catch { /* keep original error */ }
    return Promise.reject(error);
  }
  return task.finally(() => {
    if (pending.delete(key)) {
      broadcastStop({ type: "end", key });
      try { emit(); } catch { /* key already released */ }
    }
  });
}

export function resetPendingStopsForTests(): void {
  if (channel) {
    try { channel.close(); } catch { /* ignore */ }
    channel = null;
  }
  if (pending.size === 0) return;
  pending.clear();
  emit();
}
