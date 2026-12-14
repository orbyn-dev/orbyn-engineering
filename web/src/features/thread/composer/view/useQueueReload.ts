import { useEffect, useRef } from "react";
import { useThreadLogs } from "../../../../product/state/threadLogs";

/** Reads the queued messages again after an engine refused a steer or a run changes, without duplicating the initial read. */
export function useQueueReload(threadId: string, runId: string | null, reload: () => void): void {
  const version = useThreadLogs((state) => state.queueVersion[threadId] ?? 0);
  const seen = useRef({ threadId, version, runId });
  useEffect(() => {
    const previous = seen.current;
    seen.current = { threadId, version, runId };
    if (previous.threadId === threadId && (previous.version !== version || previous.runId !== runId)) reload();
  }, [threadId, version, runId, reload]);
}
