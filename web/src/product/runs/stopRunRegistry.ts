import { useSyncExternalStore } from "react";

export type RunStopStatus = "idle" | "stopping" | "stopped";

export type StopRunTicket = {
  complete(): void;
  fail(): void;
};

const MAX_STOPPED_RUNS = 128;

const inFlight = new Set<string>();
const stopped = new Set<string>();
const listeners = new Set<() => void>();
let generation = 0;

function emit() {
  for (const listener of [...listeners]) listener();
}

function subscribe(listener: () => void) {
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
  if (inFlight.has(runId) || stopped.has(runId)) return null;
  const token = generation;
  let settled = false;
  inFlight.add(runId);
  emit();
  return {
    complete() {
      if (settled) return;
      settled = true;
      if (token !== generation) return;
      inFlight.delete(runId);
      rememberStopped(runId);
      emit();
    },
    fail() {
      if (settled) return;
      settled = true;
      if (token !== generation) return;
      inFlight.delete(runId);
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
  if (inFlight.size === 0 && stopped.size === 0) return;
  inFlight.clear();
  stopped.clear();
  emit();
}
