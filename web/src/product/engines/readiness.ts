import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "../../api/client";
import type { EngineControlMatrixEntry } from "../../generated/EngineControlMatrixEntry";
import type { ProviderReadiness } from "../../generated/ProviderReadiness";
import type { ReadinessStep } from "../../generated/ReadinessStep";

/** One shared record per engine and one in-flight read: every picker and Crew setup see the same answer. */
const records = new Map<string, ProviderReadiness>();
const pending = new Map<string, Promise<ProviderReadiness>>();
/** Whether the in-flight read is a refresh probe; a second refresh joins it instead of superseding it. */
const pendingRefresh = new Map<string, boolean>();
const sequences = new Map<string, number>();
// The sequence a shared in-flight read belongs to, so a second consumer joining it keeps the answer.
const pendingSequences = new Map<string, number>();
let matrixPromise: Promise<EngineControlMatrixEntry[]> | null = null;

function messageOf(cause: unknown): string {
  return cause instanceof Error && cause.message ? cause.message : "Couldn't read provider readiness.";
}

export interface EngineReadinessState {
  readiness: ProviderReadiness | null;
  loading: boolean;
  error: string | null;
  refresh: () => void;
}

/**
 * The shared readiness record for one engine. A second read joins the in-flight one, a cached record
 * answers at once, and an answer for an older request is discarded when a newer one started. A
 * refresh asks the service for a fresh probe (`?refresh=true`) and still keeps the last record visible
 * while it runs.
 */
export function useEngineReadiness(engine: string | null): EngineReadinessState {
  const [readiness, setReadiness] = useState<ProviderReadiness | null>(() => (engine ? records.get(engine) ?? null : null));
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [tick, setTick] = useState(0);
  const force = useRef(false);
  useEffect(() => {
    if (!engine) {
      setReadiness(null);
      setError(null);
      setLoading(false);
      return;
    }
    const cached = records.get(engine);
    if (cached) setReadiness(cached);
    let active = true;
    const wantRefresh = force.current;
    force.current = false;
    setLoading(true);
    // Consumers that join the same in-flight read share its request id; only starting a newer read
    // (such as a refresh of a non-refresh read) makes an older answer stale. A second view asking for the
    // same refresh joins the refresh already in flight, so both settle on the fresh record (a row and its
    // setup card ask together, and the shared record stays one probe).
    let read = pending.get(engine);
    let sequence = pendingSequences.get(engine) ?? sequences.get(engine) ?? 0;
    if (!read || (wantRefresh && !pendingRefresh.get(engine))) {
      sequence = (sequences.get(engine) ?? 0) + 1;
      sequences.set(engine, sequence);
      const started = api.readiness(engine, undefined, wantRefresh).then((record) => {
        // A superseded read never replaces the shared record; only the current sequence writes the cache.
        if (sequences.get(engine) === sequence) records.set(engine, record);
        return record;
      });
      read = started;
      pending.set(engine, started);
      pendingSequences.set(engine, sequence);
      pendingRefresh.set(engine, wantRefresh);
      void started.finally(() => {
        if (pending.get(engine) === started) {
          pending.delete(engine);
          pendingSequences.delete(engine);
          pendingRefresh.delete(engine);
        }
      }).catch(() => undefined);
    }
    // A read superseded by a newer one (for example a refresh that started while a mount read was in flight) follows
    // the newer read instead of settling on a stale answer or staying busy forever.
    const followLatest = (): void => {
      const latest = pending.get(engine);
      if (!latest) {
        const known = records.get(engine);
        if (known) { setReadiness(known); setError(null); }
        setLoading(false);
        return;
      }
      const latestSequence = pendingSequences.get(engine) ?? sequences.get(engine) ?? 0;
      void latest.then((fresh) => {
        if (!active) return;
        if (sequences.get(engine) === latestSequence) { setReadiness(fresh); setError(null); setLoading(false); }
        else followLatest();
      }, (cause) => {
        if (!active) return;
        if (sequences.get(engine) === latestSequence) { setError(messageOf(cause)); setLoading(false); }
        else followLatest();
      });
    };
    read.then((record) => {
      if (!active) return;
      if (sequences.get(engine) !== sequence) { followLatest(); return; }
      setReadiness(record);
      setError(null);
      setLoading(false);
    }).catch((cause) => {
      if (!active) return;
      if (sequences.get(engine) !== sequence) { followLatest(); return; }
      setError(messageOf(cause));
      setLoading(false);
    });
    return () => { active = false; };
  }, [engine, tick]);
  const refresh = useCallback(() => {
    force.current = true;
    setTick((value) => value + 1);
  }, []);
  return { readiness, loading, error, refresh };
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

const STEP_LABELS: Record<ReadinessStep, string> = {
  runtime_installed: "runtime installed",
  runtime_reachable: "runtime reachable",
  authenticated: "signed in",
  model_available: "models available",
  session_startable: "session startable",
};

/** The plain-words name of the readiness stage that failed. */
export function readinessStepLabel(step: ReadinessStep | null | undefined): string {
  return step ? STEP_LABELS[step] ?? step : "not ready";
}

/** The recovery copy for the actions the service offered at the first failing step. */
export function readinessActionHint(record: ProviderReadiness): string | null {
  const actions = record.actions ?? [];
  if (actions.includes("repair")) return "Repair Orbyn from Settings > About and updates.";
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
