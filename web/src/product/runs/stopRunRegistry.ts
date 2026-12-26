import { useSyncExternalStore } from "react";

export type RunStopStatus = "idle" | "stopping" | "stopped";

export type StopRunTicket = {
  complete(): void;
  /** False when another window already confirmed the stop or ownership changed. */
  fail(): boolean;
};

export const STOP_RUNS_CHANNEL = "orbyn:stop-runs";
export const REMOTE_STOP_TTL_MS = 15_000;

type StopRunMessage =
  | { type: "begin"; runId: string }
  | { type: "complete"; runId: string }
  | { type: "fail"; runId: string };

const MAX_STOPPED_RUNS = 128;

const localInFlight = new Map<string, symbol>();
const remoteInFlight = new Map<string, ReturnType<typeof setTimeout>>();
const stopped = new Set<string>();
const listeners = new Set<() => void>();
let channel: BroadcastChannel | null = null;
let pagehideBound = false;

function emit() {
  for (const listener of [...listeners]) listener();
}

function emitSafe() {
  try {
    emit();
  } catch {
    /* ignore listener error on remote sync */
  }
}

function setRemoteInFlight(runId: string) {
  if (stopped.has(runId)) return;
  const existing = remoteInFlight.get(runId);
  if (existing !== undefined) clearTimeout(existing);
  const timer = setTimeout(() => {
    remoteInFlight.delete(runId);
    if (!localInFlight.has(runId)) emitSafe();
  }, REMOTE_STOP_TTL_MS);
  remoteInFlight.set(runId, timer);
  if (existing === undefined && !localInFlight.has(runId)) {
    emitSafe();
  }
}

function clearRemoteInFlight(runId: string): boolean {
  const timer = remoteInFlight.get(runId);
  if (timer === undefined) return false;
  clearTimeout(timer);
  remoteInFlight.delete(runId);
  return true;
}

function handlePagehide() {
  for (const runId of localInFlight.keys()) {
    broadcastRunStop({ type: "fail", runId });
  }
}

function ensurePagehide() {
  if (pagehideBound || typeof window === "undefined") return;
  window.addEventListener("pagehide", handlePagehide);
  pagehideBound = true;
}

function ensureChannel(): BroadcastChannel | null {
  ensurePagehide();
  if (channel !== null) return channel;
  if (typeof BroadcastChannel === "undefined") return null;
  try {
    const ch = new BroadcastChannel(STOP_RUNS_CHANNEL);
    ch.onmessage = (event: MessageEvent<unknown>) => {
      const data = event.data as Partial<StopRunMessage> | null | undefined;
      if (!data || typeof data !== "object" || typeof data.runId !== "string" || !data.runId) return;
      if (data.type === "begin") {
        setRemoteInFlight(data.runId);
      } else if (data.type === "complete") {
        // A sibling confirmed cancellation. Release this request even if it never settles.
        localInFlight.delete(data.runId);
        const hadRemote = clearRemoteInFlight(data.runId);
        const alreadyStopped = stopped.has(data.runId);
        rememberStopped(data.runId);
        if (hadRemote || !alreadyStopped) emitSafe();
      } else if (data.type === "fail") {
        if (clearRemoteInFlight(data.runId) && !localInFlight.has(data.runId)) {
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

function broadcastRunStop(msg: StopRunMessage) {
  const ch = ensureChannel();
  if (!ch) return;
  try {
    ch.postMessage(msg);
  } catch {
    /* cross-window sync is best-effort */
  }
}

function subscribe(listener: () => void) {
  ensureChannel();
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

function rememberStopped(runId: string) {
  stopped.delete(runId);
  stopped.add(runId);
  while (stopped.size > MAX_STOPPED_RUNS) {
    const oldest = stopped.values().next().value;
    if (oldest === undefined) break;
    stopped.delete(oldest);
  }
}

export function getRunStopStatus(runId: string | null): RunStopStatus {
  if (runId === null) return "idle";
  if (localInFlight.has(runId) || remoteInFlight.has(runId)) return "stopping";
  if (stopped.has(runId)) return "stopped";
  return "idle";
}

/** Claims an in-flight cancel for `runId`, returning null if already stopping or stopped. */
export function beginStopRun(runId: string): StopRunTicket | null {
  ensureChannel();
  if (localInFlight.has(runId) || remoteInFlight.has(runId) || stopped.has(runId)) return null;
  const token = Symbol();
  localInFlight.set(runId, token);
  broadcastRunStop({ type: "begin", runId });
  emit();
  return {
    complete() {
      if (localInFlight.get(runId) !== token) return;
      localInFlight.delete(runId);
      clearRemoteInFlight(runId);
      rememberStopped(runId);
      broadcastRunStop({ type: "complete", runId });
      emit();
    },
    fail() {
      if (localInFlight.get(runId) !== token) return false;
      localInFlight.delete(runId);
      broadcastRunStop({ type: "fail", runId });
      emit();
      return true;
    },
  };
}

/** Subscribes a component to the shared stop status of `runId`. */
export function useRunStopStatus(runId: string | null): RunStopStatus {
  return useSyncExternalStore(
    subscribe,
    () => getRunStopStatus(runId),
    () => "idle",
  );
}

/** Clears shared stop-run tracking between tests. */
export function resetStopRunRegistry(): void {
  if (channel) {
    try { channel.close(); } catch { /* ignore */ }
    channel = null;
  }
  if (pagehideBound && typeof window !== "undefined") {
    window.removeEventListener("pagehide", handlePagehide);
    pagehideBound = false;
  }
  const hadEntries = localInFlight.size > 0 || remoteInFlight.size > 0 || stopped.size > 0;
  for (const timer of remoteInFlight.values()) clearTimeout(timer);
  remoteInFlight.clear();
  localInFlight.clear();
  stopped.clear();
  if (hadEntries) emit();
}
