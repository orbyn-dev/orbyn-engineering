import { useCallback, useEffect, useRef } from "react";
import { api } from "../../api";
import type { Thread } from "../../../../api/types";
import { toFailure } from "../../../../lib/useAsync";
import { beginStopRun, useRunStopStatus } from "../../../../product/runs/stopRunRegistry";
import { useWorkspace } from "../../../../product/state/workspace";

/** Stops the thread's active run and remembers which one, for the notice that follows. */
export function useStopRun(thread: Thread, setError: (message: string | null) => void) {
  const refreshAll = useWorkspace((state) => state.refreshAll);
  const runId = thread.active_run?.id ?? null;
  const status = useRunStopStatus(runId);

  const currentRef = useRef({ threadId: thread.id, runId });
  currentRef.current = { threadId: thread.id, runId };
  const epochRef = useRef(0);

  useEffect(() => {
    epochRef.current += 1;
    return () => {
      epochRef.current += 1;
    };
  }, [thread.id, runId]);

  const stop = useCallback(async () => {
    const { threadId, runId: activeRunId } = currentRef.current;
    if (!activeRunId) return;
    const ticket = beginStopRun(activeRunId);
    if (!ticket) return;
    const epoch = epochRef.current;
    setError(null);
    try {
      await api.cancelRun(activeRunId);
      ticket.complete();
      void refreshAll();
    } catch (failure) {
      if (!ticket.fail()) return;
      if (
        epochRef.current === epoch &&
        currentRef.current.threadId === threadId &&
        currentRef.current.runId === activeRunId
      ) {
        setError(`Couldn't stop the run. ${toFailure(failure).message}`);
      }
    }
  }, [refreshAll, setError]);

  const stoppedRun = status === "stopped" ? runId : null;
  const stopping = status !== "idle";

  return { stopping, stoppedRun, stop };
}
