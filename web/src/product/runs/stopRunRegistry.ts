import { useSyncExternalStore } from "react";

export type RunStopStatus = "idle" | "stopping" | "stopped";

export type StopRunTicket = {
  complete(): void;
  fail(): void;
};

export const STOP_RUNS_CHANNEL = "orbyn:stop-runs";

type StopRunMessage =
  | { type: "begin"; runId: string }
  | { type: "complete"; runId: string }
  | { type: "fail"; runId: string };

const MAX_STOPPED_RUNS = 128;

const inFlight = new Set<string>();
const stopped = new Set<string>();
const listeners = new Set<() => void>();
let generation = 0;
let channel: BroadcastChannel | null = null;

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

function ensureChannel(): BroadcastChannel | null {
  if (channel !== null) return channel;
  if (typeof BroadcastChannel === "undefined") return null;
  try {
    const ch = new BroadcastChannel(STOP_RUNS_CHANNEL);
    ch.onmessage = (event: MessageEvent<unknown>) => {
      const data = event.data as Partial<StopRunMessage> | null | undefined;
      if (!data || typeof data !== "object" || typeof data.runId !== "string" || !data.runId) return;
      if (data.type === "begin") {
        if (!inFlight.has(data.runId) && !stopped.has(data.runId)) {
          inFlight.add(data.runId);
          emitSafe();
        }
      } else if (data.type === "complete") {
        const hadInFlight = inFlight.delete(data.runId);
        const alreadyStopped = stopped.has(data.runId);
        rememberStopped(data.runId);
        if (hadInFlight || !alreadyStopped) emitSafe();
      } else if (data.type === "fail") {
        if (inFlight.delete(data.runId)) emitSafe();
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
  if (inFlight.has(runId)) return "stopping";
  if (stopped.has(runId)) return "stopped";
  return "idle";
}

/** Claims an in-flight cancel for `runId`, returning null if already stopping or stopped. */
export function beginStopRun(runId: string): StopRunTicket | null {
  ensureChannel();
  if (inFlight.has(runId) || stopped.has(runId)) return null;
  const token = generation;
  let settled = false;
  inFlight.add(runId);
  broadcastRunStop({ type: "begin", runId });
  emit();
  return {
    complete() {
      if (settled) return;
      settled = true;
      if (token !== generation) return;
      inFlight.delete(runId);
      rememberStopped(runId);
      broadcastRunStop({ type: "complete", runId });
      emit();
    },
    fail() {
      if (settled) return;
      settled = true;
      if (token !== generation) return;
      inFlight.delete(runId);
      broadcastRunStop({ type: "fail", runId });
      emit();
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
  generation += 1;
  if (channel) {
    try { channel.close(); } catch { /* ignore */ }
    channel = null;
  }
  if (inFlight.size === 0 && stopped.size === 0) return;
  inFlight.clear();
  stopped.clear();
  emit();
}
