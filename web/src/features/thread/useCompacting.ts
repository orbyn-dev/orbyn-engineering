import { useMemo } from "react";
import type { Thread } from "../../api/types";
import { useThreadLogs } from "../../product/state/threadLogs";
import { isCompactingThread } from "../../product/timeline/compaction";

/** A run whose prompt is the compact command, or an active context-compaction activity, while it runs. */
export function useCompacting(thread: Thread | undefined): boolean {
  const items = useThreadLogs((state) => (thread ? state.logs[thread.id]?.items : undefined));
  const prompts = useThreadLogs((state) => (thread ? state.prompts[thread.id] : undefined));
  return useMemo(
    () => (thread ? isCompactingThread(thread.active_run, items, prompts) : false),
    [thread, items, prompts],
  );
}
