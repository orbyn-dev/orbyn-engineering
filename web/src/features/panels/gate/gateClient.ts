import { useCallback, useEffect, useRef, useState } from "react";
import { api, type ApiFailure } from "../../../api/client";
import type { GateHistorySummary as WireGateHistorySummary } from "../../../generated/GateHistorySummary";
import { toFailure } from "../../../lib/useAsync";
import type { GateHistorySummary, ThreadGateApi, ThreadGateState } from "./gateTypes";

function formatWhenLabel(createdAtUnix: number, nowMs = Date.now()): string {
  const diffSeconds = Math.max(0, Math.floor(nowMs / 1000 - createdAtUnix));
  if (diffSeconds < 60) return "Just now";
  const minutes = Math.floor(diffSeconds / 60);
  if (minutes < 60) return `${minutes}m ago`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return `${hours}h ago`;
  return `${Math.floor(hours / 24)}d ago`;
}

/** Converts a `/api/gate/history` wire payload to the page's display shape. */
export function fromWireGateHistory(wire: WireGateHistorySummary, nowMs = Date.now()): GateHistorySummary {
  return {
    periodLabel: wire.period_label,
    counts: {
      reviews: wire.counts.reviews,
      passed: wire.counts.passed,
      blocked: wire.counts.blocked,
      overridden: wire.counts.overridden,
    },
    entries: wire.entries.map((entry) => ({
      id: entry.id,
      title: entry.title,
      branch: entry.branch,
      whenLabel: formatWhenLabel(entry.created_at_unix, nowMs),
      outcome: entry.outcome,
      ...(entry.exit_code !== undefined ? { exitCode: entry.exit_code } : {}),
      ...(entry.log !== undefined ? { log: entry.log } : {}),
      ...(entry.thread_id !== undefined ? { threadId: entry.thread_id } : {}),
    })),
    ...(wire.error_notice !== undefined
      ? {
          errorNotice: {
            message: wire.error_notice.message,
            canOpenProviders: wire.error_notice.can_open_providers,
          },
        }
      : {}),
  };
}

/**
 * Per-thread gate read (`read`) remains provisional until `/api/threads/{id}/gate` lands; standalone history
 * (`readHistory`) reads live from `GET /api/gate/history`. Tests and dev previews install overrides via `setGateApi`.
 */
const provisionalGateApi: ThreadGateApi = {
  read: async () => null,
  readHistory: async (signal) => fromWireGateHistory(await api.gateHistory(signal)),
};

let current: ThreadGateApi = provisionalGateApi;
let version = 0;
const listeners = new Set<() => void>();

export const gateApi = (): ThreadGateApi => current;

/** Installs a client for tests or dev previews; `null` restores the provisional no-op client. */
export function setGateApi(next: ThreadGateApi | null): void {
  current = next ?? provisionalGateApi;
  version += 1;
  for (const listener of listeners) listener();
}

export function notifyGateChanged(): void {
  version += 1;
  for (const listener of listeners) listener();
}

function useGateVersion(): number {
  const [seen, setSeen] = useState(version);
  useEffect(() => {
    const listener = () => setSeen(version);
    listeners.add(listener);
    listener();
    return () => {
      listeners.delete(listener);
    };
  }, []);
  return seen;
}

/** True while the thread has an active or completed gate payload to display in the panel strip and launcher. */
export function useGateOffered(threadId: string): boolean {
  const { gate } = useThreadGate(threadId);
  return gate !== null;
}

/** Reads the thread's gate state and exposes guarded one-click actions (never automatic retries). */
export function useThreadGate(threadId: string): {
  gate: ThreadGateState | null;
  busyAction: string | null;
  actionError: string | null;
  runAction(name: string, fn: (() => Promise<void>) | undefined): Promise<void>;
  reload(): void;
} {
  const seen = useGateVersion();
  const [localTick, setLocalTick] = useState(0);
  const [gateEntry, setGateEntry] = useState<{ threadId: string; value: ThreadGateState | null }>({ threadId, value: null });
  const [busyEntry, setBusyEntry] = useState<{ threadId: string; value: string | null }>({ threadId, value: null });
  const [errorEntry, setErrorEntry] = useState<{ threadId: string; value: string | null }>({ threadId, value: null });
  const pending = useRef(false);
  const activeThreadRef = useRef(threadId);
  activeThreadRef.current = threadId;

  const reload = useCallback(() => setLocalTick((value) => value + 1), []);

  useEffect(() => {
    pending.current = false;
    setGateEntry({ threadId, value: null });
    setBusyEntry({ threadId, value: null });
    setErrorEntry({ threadId, value: null });
  }, [threadId]);

  useEffect(() => {
    const controller = new AbortController();
    void gateApi()
      .read(threadId, controller.signal)
      .then(
        (next) => {
          if (!controller.signal.aborted && activeThreadRef.current === threadId) {
            setGateEntry({ threadId, value: next });
          }
        },
        () => {
          if (!controller.signal.aborted && activeThreadRef.current === threadId) {
            setGateEntry({ threadId, value: null });
          }
        },
      );
    return () => controller.abort();
  }, [threadId, seen, localTick]);

  const runAction = useCallback(async (name: string, fn: (() => Promise<void>) | undefined) => {
    if (!fn || pending.current) return;
    const startedThread = activeThreadRef.current;
    pending.current = true;
    setBusyEntry({ threadId: startedThread, value: name });
    setErrorEntry({ threadId: startedThread, value: null });
    try {
      await fn();
      if (activeThreadRef.current !== startedThread) return;
      notifyGateChanged();
    } catch (failure) {
      if (activeThreadRef.current !== startedThread) return;
      setErrorEntry({ threadId: startedThread, value: toFailure(failure).message });
    } finally {
      if (activeThreadRef.current === startedThread) {
        pending.current = false;
        setBusyEntry({ threadId: startedThread, value: null });
      }
    }
  }, []);

  return {
    gate: gateEntry.threadId === threadId ? gateEntry.value : null,
    busyAction: busyEntry.threadId === threadId ? busyEntry.value : null,
    actionError: errorEntry.threadId === threadId ? errorEntry.value : null,
    runAction,
    reload,
  };
}

/** Reads the standalone review gate history (`t-gate-log`); resets cleanly and aborts stale reads on unmount or changes. */
export function useGateHistory(): {
  history: GateHistorySummary | null;
  loading: boolean;
  error: ApiFailure | null;
  reload(): void;
} {
  const seen = useGateVersion();
  const [localTick, setLocalTick] = useState(0);
  const [history, setHistory] = useState<GateHistorySummary | null>(null);
  const [loading, setLoading] = useState(() => Boolean(gateApi().readHistory));
  const [error, setError] = useState<ApiFailure | null>(null);

  const reload = useCallback(() => setLocalTick((value) => value + 1), []);

  useEffect(() => {
    const controller = new AbortController();
    setHistory(null);
    setError(null);
    const readHistory = gateApi().readHistory;
    if (!readHistory) {
      setLoading(false);
      return () => controller.abort();
    }
    setLoading(true);
    void readHistory(controller.signal).then(
      (next) => {
        if (!controller.signal.aborted) {
          setHistory(next);
          setError(null);
          setLoading(false);
        }
      },
      (failure) => {
        if (!controller.signal.aborted) {
          setHistory(null);
          setError(toFailure(failure));
          setLoading(false);
        }
      },
    );
    return () => controller.abort();
  }, [seen, localTick]);

  return { history, loading, error, reload };
}
