import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "../../api";
import type { Thread } from "../../../../api/types";
import { toFailure } from "../../../../lib/useAsync";
import { useWorkspace } from "../../../../product/state/workspace";

type StopTarget = { threadId: string; runId: string };

const targetKey = (threadId: string, runId: string) => `${threadId}:${runId}`;

const matchesTarget = (target: StopTarget | null, threadId: string, runId: string | null) =>
  runId !== null && target !== null && target.threadId === threadId && target.runId === runId;

/** Stops the thread's active run and remembers which one, for the notice that follows. */
export function useStopRun(thread: Thread, setError: (message: string | null) => void) {
  const [stoppingKeys, setStoppingKeys] = useState<ReadonlySet<string>>(() => new Set());
  const [stoppedTarget, setStoppedTarget] = useState<StopTarget | null>(null);
  const refreshAll = useWorkspace((state) => state.refreshAll);
  const runId = thread.active_run?.id ?? null;

  const currentRef = useRef({ threadId: thread.id, runId });
  currentRef.current = { threadId: thread.id, runId };
  const epochRef = useRef(0);
  const inFlightRef = useRef(new Set<string>());
  const stoppedRef = useRef<StopTarget | null>(null);

  useEffect(() => {
    epochRef.current += 1;
    if (stoppedRef.current && !matchesTarget(stoppedRef.current, thread.id, runId)) {
      stoppedRef.current = null;
      setStoppedTarget(null);
    }
  }, [thread.id, runId]);

  const stop = useCallback(async () => {
    const { threadId, runId: activeRunId } = currentRef.current;
    if (!activeRunId) return;
    const key = targetKey(threadId, activeRunId);
    if (inFlightRef.current.has(key) || matchesTarget(stoppedRef.current, threadId, activeRunId)) {
      return;
    }
    const target: StopTarget = { threadId, runId: activeRunId };
    const epoch = epochRef.current;
    inFlightRef.current.add(key);
    setStoppingKeys((current) => {
      const next = new Set(current);
      next.add(key);
      return next;
    });
    setError(null);
    try {
      await api.cancelRun(activeRunId);
      if (epochRef.current !== epoch) {
        void refreshAll();
        return;
      }
      stoppedRef.current = target;
      setStoppedTarget(target);
      void refreshAll();
    } catch (failure) {
      if (epochRef.current !== epoch) return;
      setError(`Couldn't stop the run. ${toFailure(failure).message}`);
    } finally {
      inFlightRef.current.delete(key);
      setStoppingKeys((current) => {
        if (!current.has(key)) return current;
        const next = new Set(current);
        next.delete(key);
        return next;
      });
    }
  }, [refreshAll, setError]);

  const stoppedRun = matchesTarget(stoppedTarget, thread.id, runId) ? runId : null;
  const stopping = (runId !== null && stoppingKeys.has(targetKey(thread.id, runId))) || stoppedRun !== null;

  return { stopping, stoppedRun, stop };
}
