import { useCallback, useEffect, useRef, useState } from "react";
import { toFailure } from "../../../lib/useAsync";
import type { GateHistorySummary, ThreadGateApi, ThreadGateState } from "./gateTypes";

/**
 * PROVISIONAL: there is no `/api/threads/{id}/gate` service route yet. The default client answers `null` and issues
 * no request so existing threads and panel strips stay unchanged. Tests and dev previews install a client via `setGateApi`.
 */
const provisionalGateApi: ThreadGateApi = {
  read: async () => null,
  readHistory: async () => null,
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
  reload(): void;
} {
  const seen = useGateVersion();
  const [localTick, setLocalTick] = useState(0);
  const [history, setHistory] = useState<GateHistorySummary | null>(null);

  const reload = useCallback(() => setLocalTick((value) => value + 1), []);

  useEffect(() => {
    const controller = new AbortController();
    setHistory(null);
    const readHistory = gateApi().readHistory;
    if (!readHistory) {
      return () => controller.abort();
    }
    void readHistory(controller.signal).then(
      (next) => {
        if (!controller.signal.aborted) setHistory(next);
      },
      () => {
        if (!controller.signal.aborted) setHistory(null);
      },
    );
    return () => controller.abort();
  }, [seen, localTick]);

  return { history, reload };
}
