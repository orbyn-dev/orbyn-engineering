import { useCallback, useEffect, useState } from "react";
import { ApiFailure, api } from "../../api/client";
import type { EngineControlMatrixEntry } from "../../generated/EngineControlMatrixEntry";
import type { ProviderReadiness } from "../../generated/ProviderReadiness";
import type { ReadinessStep } from "../../generated/ReadinessStep";

/** One shared record, one in-flight read and one error per engine: every picker, Settings view and Crew setup see the same answer. */
interface EngineEntry {
  readiness: ProviderReadiness | null;
  loading: boolean;
  error: string | null;
  unsupported: boolean;
  listeners: Set<() => void>;
  pending: Promise<ProviderReadiness | null> | null;
  pendingRefresh: boolean;
  sequence: number;
}

const entries = new Map<string, EngineEntry>();
/** Engines whose refresh was started in this task; another consumer asking together joins that one probe. */
const forcedBatch = new Set<string>();
let matrixPromise: Promise<EngineControlMatrixEntry[]> | null = null;

/** Clear memoized 404 readiness states (for tests). */
export function resetEngineReadiness404Cache(): void {
  for (const target of entries.values()) target.unsupported = false;
}

function messageOf(cause: unknown): string {
  return cause instanceof Error && cause.message ? cause.message : "Couldn't read provider readiness.";
}

function entry(engine: string): EngineEntry {
  let found = entries.get(engine);
  if (!found) {
    found = { readiness: null, loading: false, error: null, unsupported: false, listeners: new Set(), pending: null, pendingRefresh: false, sequence: 0 };
    entries.set(engine, found);
  }
  return found;
}

function publish(engine: string, patch: Partial<Pick<EngineEntry, "readiness" | "loading" | "error">>): void {
  const target = entry(engine);
  Object.assign(target, patch);
  for (const listener of [...target.listeners]) listener();
}

/** One shared read. A newer read supersedes an older one; an older answer never commits to the shared record or error. */
function startRead(engine: string, refreshProbe: boolean): Promise<ProviderReadiness | null> {
  const target = entry(engine);
  target.sequence += 1;
  const sequence = target.sequence;
  publish(engine, { loading: true, error: null });
  const started: Promise<ProviderReadiness | null> = api.readiness(engine, undefined, refreshProbe).then(
    (record) => {
      if (target.sequence === sequence) {
        target.unsupported = false;
        publish(engine, { readiness: record, loading: false, error: null });
      }
      return record;
    },
    (cause) => {
      if (target.sequence === sequence) {
        target.unsupported = cause instanceof ApiFailure && cause.status === 404;
        publish(engine, { loading: false, error: messageOf(cause) });
      }
      return null;
    },
  ).finally(() => {
    if (target.pending === started) {
      target.pending = null;
      target.pendingRefresh = false;
    }
  });
  target.pending = started;
  target.pendingRefresh = refreshProbe;
  return started;
}

function markForced(engine: string): void {
  if (forcedBatch.has(engine)) return;
  forcedBatch.add(engine);
  // Cleared after the synchronous effect flush, so a Recheck all (or a row and its card) asks once per engine.
  queueMicrotask(() => forcedBatch.delete(engine));
}

/** Ask for a fresh probe. Consumers asking in the same task share it; a newer task supersedes any probe in flight. */
function requestRefresh(engine: string): Promise<ProviderReadiness | null> {
  const target = entry(engine);
  if (forcedBatch.has(engine) && target.pending && target.pendingRefresh) return target.pending;
  markForced(engine);
  return startRead(engine, true);
}

/** A manual Recheck for one provider: always issue a fresh probe, superseding any probe that started before the click. */
export function refreshEngineReadiness(engine: string): Promise<ProviderReadiness | null> {
  markForced(engine);
  return startRead(engine, true);
}

function ensureLoaded(engine: string): void {
  const target = entry(engine);
  if (target.pending || target.loading || target.unsupported) return;
  void startRead(engine, false);
}

export interface EngineReadinessState {
  readiness: ProviderReadiness | null;
  loading: boolean;
  error: string | null;
  refresh: () => void;
}

/**
 * The shared readiness state for one engine. Every mounted consumer subscribes to the same record, loading flag and
 * error: a refresh started by one view (or `refreshEngineReadiness` for a setup card) updates all of them. A second
 * consumer mounting while a read is in flight joins it, and a cached record stays visible while a fresh probe runs.
 */
export function useEngineReadiness(
  engine: string | null,
  options?: { skipInitialLoad?: boolean },
): EngineReadinessState {
  const skipInitialLoad = options?.skipInitialLoad === true;
  const [, setRevision] = useState(0);
  useEffect(() => {
    if (!engine) return;
    const target = entry(engine);
    const bump = () => setRevision((value) => value + 1);
    target.listeners.add(bump);
    if (!skipInitialLoad || (!target.readiness && !target.error)) ensureLoaded(engine);
    // Pick up a load or record published between this render and the subscription.
    bump();
    return () => { target.listeners.delete(bump); };
  }, [engine, skipInitialLoad]);
  const refresh = useCallback(() => { if (engine) void requestRefresh(engine); }, [engine]);
  if (!engine) return { readiness: null, loading: false, error: null, refresh };
  const target = entry(engine);
  return { readiness: target.readiness, loading: target.loading, error: target.error, refresh };
}

/** Subscribes to shared readiness records for a dynamic list of engines without breaking hook order. */
export function useEnginesReadiness(engineIds: readonly string[]): Record<string, ProviderReadiness | null> {
  const states = useEnginesReadinessStates(engineIds);
  const snapshot: Record<string, ProviderReadiness | null> = {};
  for (const id of engineIds) snapshot[id] = states[id]?.readiness ?? null;
  return snapshot;
}

/** Subscribes to full shared readiness states (record, loading, error) for a dynamic list of engines. */
export function useEnginesReadinessStates(
  engineIds: readonly string[],
): Record<string, Omit<EngineReadinessState, "refresh">> {
  const [, setRevision] = useState(0);
  const key = engineIds.join("\0");
  useEffect(() => {
    const ids = key ? key.split("\0") : [];
    if (ids.length === 0) return;
    const bump = () => setRevision((value) => value + 1);
    for (const id of ids) {
      entry(id).listeners.add(bump);
      ensureLoaded(id);
    }
    bump();
    return () => {
      for (const id of ids) entry(id).listeners.delete(bump);
    };
  }, [key]);
  const snapshot: Record<string, Omit<EngineReadinessState, "refresh">> = {};
  for (const id of engineIds) {
    const target = entry(id);
    snapshot[id] = { readiness: target.readiness, loading: target.loading, error: target.error };
  }
  return snapshot;
}
export interface EngineCapabilitiesState {
  entry: EngineControlMatrixEntry | null;
  loading: boolean;
  error: string | null;
}

/** The capability matrix row for one engine; one shared read for the whole app. */
export function useEngineCapabilities(engine: string | null): EngineCapabilitiesState {
  const [entry, setEntry] = useState<EngineControlMatrixEntry | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (!engine) {
      setEntry(null);
      setError(null);
      setLoading(false);
      return;
    }
    let active = true;
    setLoading(true);
    if (!matrixPromise) {
      matrixPromise = api.capabilities().then((matrix) => matrix.entries).catch((cause) => {
        matrixPromise = null;
        throw cause;
      });
    }
    matrixPromise.then((entries) => {
      if (!active) return;
      setEntry(entries.find((row) => row.engine === engine) ?? null);
      setError(null);
      setLoading(false);
    }).catch((cause) => {
      if (!active) return;
      setError(messageOf(cause));
      setLoading(false);
    });
    return () => { active = false; };
  }, [engine]);
  return { entry, loading, error };
}

const STEP_FAILURE_LABELS: Record<ReadinessStep, string> = {
  runtime_installed: "not installed",
  runtime_reachable: "unavailable",
  authenticated: "not signed in",
  model_available: "no models available",
  session_startable: "session unavailable",
};

/** The plain-words failure reason for the readiness stage that did not pass. */
export function readinessStepLabel(step: ReadinessStep | null | undefined): string {
  return step ? STEP_FAILURE_LABELS[step] ?? step : "not ready";
}

/** The recovery copy for the actions the service offered at the first failing step. */
export function readinessActionHint(record: ProviderReadiness): string | null {
  const actions = record.actions ?? [];
  if (actions.includes("sign_in")) return "Sign in with the engine's own app or Settings > Providers.";
  if (actions.includes("locate_executable")) return "Locate the executable in Settings > Providers.";
  if (actions.includes("refresh_models")) return "Recheck asks the engine for its model list again.";
  return null;
}

/** Whether only the last stage is unverified: stages 1-4 are ready and session start is Unknown. */
export function sessionUnverified(record: ProviderReadiness): boolean {
  if (record.first_failing_step !== "session_startable") return false;
  const stages = record.stages ?? [];
  const last = stages.find((stage) => stage.step === "session_startable");
  return last?.status === "unknown" && stages.filter((stage) => stage.step !== "session_startable").every((stage) => stage.status === "ready");
}

/** The local HH:MM of the last record, or null when its probe time cannot be read. */
export function lastRecordedTime(record: ProviderReadiness): string | null {
  const at = new Date(record.probed_at);
  if (Number.isNaN(at.getTime())) return null;
  return at.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", hour12: false });
}

/** The failed-Recheck line: the last record stays visible and the line names when it was probed. */
export function recheckFailedLine(record: ProviderReadiness): string {
  const time = lastRecordedTime(record);
  return time
    ? `Couldn’t recheck. Showing the last record from ${time}.`
    : "Couldn’t recheck. Showing the last record.";
}

/** The sentence a picker or Crew setup shows for the first failing stage. */
export function readinessSentence(record: ProviderReadiness): string {
  const step = record.first_failing_step;
  const stage = (record.stages ?? []).find((entry) => entry.step === step);
  if (sessionUnverified(record)) return "Orbyn has not confirmed a session start for this profile yet.";
  return stage?.detail ?? "Recheck to try this provider again.";
}
