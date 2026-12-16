import { useCallback, useEffect, useRef, useState } from "react";
import { api, type ApiFailure } from "../../../api/client";
import type { GateHistorySummary as WireGateHistorySummary } from "../../../generated/GateHistorySummary";
import { useConnection } from "../../../product/state/connection";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { useWorkspace } from "../../../product/state/workspace";
import { readRunEvidence, useRunEvidence } from "./runEvidence";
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

const liveGateApi: ThreadGateApi = {
  read: readRunEvidence,
  readHistory: async (signal) => fromWireGateHistory(await api.gateHistory(signal)),
};

let current: ThreadGateApi = liveGateApi;
let version = 0;
const listeners = new Set<() => void>();

export const gateApi = (): ThreadGateApi => current;

/** Installs a client for tests or dev previews; `null` restores the live client. */
export function setGateApi(next: ThreadGateApi | null): void {
  current = next ?? liveGateApi;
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
  const preview = useConnection((state) => state.crewPreview);
  const offline = useConnection((state) => state.offline || state.serviceDown);
  const thread = useWorkspace((state) => state.threads[threadId]);
  const active = thread?.active_run?.id;
  const trusted = useWorkspace(({ projects }) => !projects.error &&
    projects.data?.some((project) => project.id === thread?.project_id && project.trusted));
  const diff = useThreadLogs((state) => state.diffVersion[threadId] ?? 0);
  const latest = useThreadLogs((state) => {
    if (!preview || active) return undefined;
    const log = state.logs[threadId];
    // The projection already indexes run boundaries. Avoid scanning every token for each mounted gate.
    return (log?.skillEvents ?? log?.events)?.findLast(({ event, thread_id }) =>
      thread_id === threadId && (event.type === "RUN_STARTED" || event.type === "RUN_FINISHED" || event.type === "RUN_ERROR"));
  });
  const live = gateApi() === liveGateApi;
  const runId = live && preview && !offline && trusted && !thread?.project_removed ? active ?? latest?.run_id ?? undefined : undefined;
  const evidence = useRunEvidence(threadId, runId, thread?.project_id, JSON.stringify([seen, localTick, latest?.seq, diff]));
  const scope = JSON.stringify([threadId, live]);
  const [gateEntry, setGateEntry] = useState<{ scope: string; value: ThreadGateState | null }>({ scope, value: null });
  const [busyEntry, setBusyEntry] = useState<{ threadId: string; value: string | null }>({ threadId, value: null });
  const [errorEntry, setErrorEntry] = useState<{ threadId: string; value: string | null }>({ threadId, value: null });
  const pending = useRef(false);
  const activeThreadRef = useRef(threadId);
  activeThreadRef.current = threadId;

  const reload = useCallback(() => setLocalTick((value) => value + 1), []);

  useEffect(() => {
    pending.current = false;
    setBusyEntry({ threadId, value: null });
    setErrorEntry({ threadId, value: null });
  }, [threadId]);

  useEffect(() => {
    if (live) return;
    const controller = new AbortController();
    const receive = (value: ThreadGateState | null) => {
      if (!controller.signal.aborted && activeThreadRef.current === threadId) setGateEntry({ scope, value });
    };
    void gateApi().read(threadId, controller.signal).then(receive, () => receive(null));
    return () => controller.abort();
  }, [threadId, seen, localTick, scope, live]);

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
    gate: live ? evidence : gateEntry.scope === scope ? gateEntry.value : null,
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
