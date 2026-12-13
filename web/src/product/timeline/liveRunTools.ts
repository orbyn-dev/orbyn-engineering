import type { Thread } from "../../api/types";
import type { ThreadLog, ToolItem } from "./types";
import { runningTools } from "./timeline";

export type ActiveRun = Thread["active_run"] | undefined;

export function isLiveRun(log: ThreadLog, run: ActiveRun): run is NonNullable<ActiveRun> {
  return !!run?.id?.trim() && !!run.thread_id && !run.ended_at && !log.runs[run.id]?.endedAt &&
    ["admitted", "starting", "running", "awaiting_approval"].includes(run.state);
}

/** The thread can also contain unfinished tools from earlier, interrupted runs. */
export function liveRunTools(log: ThreadLog | undefined, run: ActiveRun, threadId: string): ToolItem[] {
  if (!log || !isLiveRun(log, run) || run.thread_id !== threadId) return [];
  return runningTools(log.items).filter((tool) => tool.runId === run.id);
}
