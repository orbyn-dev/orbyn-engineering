import { useMemo } from "react";
import type { ThreadLog } from "../../../product/timeline/types";
import { elapsed } from "../../../lib/format";
import { useNow } from "../../../lib/useNow";
import { useWorkspace } from "../../../product/state/workspace";
import { EngineGlyph } from "../../../product/ui/badges";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { formatHeartbeatStatus } from "../../../product/timeline/backgroundTasks";
import { isLiveRun, liveRunTools, type ActiveRun } from "../../../product/timeline/liveRunTools";

function liveHeartbeat(log: ThreadLog, run: NonNullable<ActiveRun>) {
  const beat = log.toolHeartbeat;
  if (!beat || beat.inFlight <= 0) return null;
  // A heartbeat can outlive its run in the projection. Its wire envelope
  // carries the identity, while older snapshots may have only a timestamp.
  const wire = log.events.findLast(({ event, ts }) =>
    ts === beat.at && event.type === "CUSTOM" && event.name === "tool.heartbeat");
  if (wire && (wire.thread_id !== run.thread_id || wire.run_id !== run.id)) return null;
  const at = Date.parse(beat.at);
  if (at < Date.parse(run.started_at) || at < Date.parse(log.runs[run.id]?.startedAt ?? "")) return null;
  return beat;
}

export function hasLiveRunWork(log: ThreadLog, run: ActiveRun): boolean {
  return isLiveRun(log, run) && (!!liveHeartbeat(log, run) || liveRunTools(log, run, run.thread_id).length > 0);
}

/** The tool calls running now in this thread's run, newest first; nothing when none run. */
export function ThisRun({ threadId }: { threadId: string }) {
  const active = useWorkspace((state) => {
    const thread = state.threads[threadId];
    return thread?.id === threadId ? thread.active_run : undefined;
  });
  const log = useThreadLogs((state) => state.logs[threadId]);
  const { tools, heartbeat } = useMemo(() => {
    if (!log || !isLiveRun(log, active) || active.thread_id !== threadId) return { tools: [], heartbeat: null };
    return {
      tools: liveRunTools(log, active, threadId),
      heartbeat: liveHeartbeat(log, active),
    };
  }, [log, active, threadId]);
  const now = useNow(tools.length > 0);
  if (tools.length === 0 && !heartbeat) return null;
  const count = tools.length > 0 ? tools.length : (heartbeat?.inFlight ?? 0);
  return (
    <section className="this-run" aria-label="This run">
      <div className="details-head">
        <span>This run · {count} running</span>
      </div>
      {heartbeat ? (
        <p className="detail-heartbeat" role="status">
          {formatHeartbeatStatus(heartbeat)}
        </p>
      ) : null}
      {tools.length > 0 ? (
        <ul className="detail-running">
          {[...tools].reverse().map((tool) => (
            <li key={tool.key}>
              <EngineGlyph name={tool.name} />
              <span>{tool.name}</span>
              <span className="detail-age">{elapsed(tool.ts, now)}</span>
            </li>
          ))}
        </ul>
      ) : null}
    </section>
  );
}
