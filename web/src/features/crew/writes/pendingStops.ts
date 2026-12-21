import { useSyncExternalStore } from "react";

export const PENDING_STOPS_CHANNEL = "orbyn:pending-stops";
export const REMOTE_STOP_TTL_MS = 15_000;

type PendingStopMessage =
  | { type: "start"; key: string }
  | { type: "end"; key: string };

const localPending = new Set<string>();
const remotePending = new Map<string, ReturnType<typeof setTimeout>>();
const listeners = new Set<() => void>();
let version = 0;
let channel: BroadcastChannel | null = null;
let pagehideBound = false;

function hasPending(key: string): boolean {
  return localPending.has(key) || remotePending.has(key);
}

function emitSafe(): void {
  try {
    emit();
  } catch {
    /* ignore listener error on remote sync */
  }
}

function setRemotePending(key: string): void {
  const existing = remotePending.get(key);
  if (existing !== undefined) clearTimeout(existing);
  const timer = setTimeout(() => {
    remotePending.delete(key);
    if (!localPending.has(key)) emitSafe();
  }, REMOTE_STOP_TTL_MS);
  remotePending.set(key, timer);
  if (existing === undefined && !localPending.has(key)) {
    emitSafe();
  }
}

function clearRemotePending(key: string): void {
  const timer = remotePending.get(key);
  if (timer === undefined) return;
  clearTimeout(timer);
  remotePending.delete(key);
  if (!localPending.has(key)) {
    emitSafe();
  }
}

function handlePagehide(): void {
  for (const key of localPending) {
    broadcastStop({ type: "end", key });
  }
}

function ensurePagehide(): void {
  if (pagehideBound || typeof window === "undefined") return;
  window.addEventListener("pagehide", handlePagehide);
  pagehideBound = true;
}

function ensureChannel(): BroadcastChannel | null {
  ensurePagehide();
  if (channel !== null) return channel;
  if (typeof BroadcastChannel === "undefined") return null;
  try {
    const ch = new BroadcastChannel(PENDING_STOPS_CHANNEL);
    ch.onmessage = (event: MessageEvent<unknown>) => {
      const data = event.data as Partial<PendingStopMessage> | null | undefined;
      if (!data || typeof data !== "object" || typeof data.key !== "string" || !data.key) return;
      if (data.type === "start") {
        setRemotePending(data.key);
      } else if (data.type === "end") {
        clearRemotePending(data.key);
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
  return hasPending(key);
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
    () => (key ? hasPending(key) : false),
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
  if (!key || hasPending(key)) return false;
  localPending.add(key);
  broadcastStop({ type: "start", key });
  let task: Promise<T>;
  try {
    emit();
    task = Promise.resolve(fn());
  } catch (error) {
    localPending.delete(key);
    broadcastStop({ type: "end", key });
    try { emit(); } catch { /* keep original error */ }
    return Promise.reject(error);
  }
  return task.finally(() => {
    if (localPending.delete(key)) {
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
  if (pagehideBound && typeof window !== "undefined") {
    window.removeEventListener("pagehide", handlePagehide);
    pagehideBound = false;
  }
  const hadEntries = localPending.size > 0 || remotePending.size > 0;
  for (const timer of remotePending.values()) clearTimeout(timer);
  remotePending.clear();
  localPending.clear();
  if (hadEntries) emit();
}
