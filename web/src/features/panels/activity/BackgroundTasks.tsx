import { Square } from "lucide-react";
import { useMemo, useState } from "react";
import { elapsed } from "../../../lib/format";
import { useNow } from "../../../lib/useNow";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { backgroundTaskTitle } from "../../../product/timeline/backgroundTasks";
import type { BackgroundTaskKind, BackgroundTaskState, BackgroundTaskStatus, ThreadLog } from "../../../product/timeline/types";
import { isPendingStop, jobStopKey, runPendingStop, usePendingStopsRevision } from "../../crew";
import { stopBackgroundTask } from "../api";

const NO_TASKS: ThreadLog["backgroundTasks"] = {};

const KIND_LABEL: Record<BackgroundTaskKind, string> = {
  shell: "Shell",
  agent: "Agent",
  workflow: "Workflow",
};

const STATE_LABEL: Record<BackgroundTaskStatus, string> = {
  running: "Running",
  finished: "Finished",
  failed: "Failed",
  stopped: "Stopped",
};

function formatSeconds(seconds: number): string {
  const s = Math.max(0, Math.round(seconds));
  if (s < 60) return `${s}s`;
  const m = Math.floor(s / 60);
  if (m < 60) return `${m}m ${String(s % 60).padStart(2, "0")}s`;
  return `${Math.floor(m / 60)}h ${String(m % 60).padStart(2, "0")}m`;
}

function durationOf(task: BackgroundTaskState, now: number): string {
  if (task.state === "running") {
    const live = elapsed(task.startedAt, now);
    if (live) return live;
    return task.elapsedSecs !== undefined ? formatSeconds(task.elapsedSecs) : "";
  }
  if (task.endedAt) {
    const endedMs = Date.parse(task.endedAt);
    if (!Number.isNaN(endedMs)) {
      const done = elapsed(task.startedAt, endedMs);
      if (done) return done;
    }
  }
  return task.elapsedSecs !== undefined ? formatSeconds(task.elapsedSecs) : "";
}

function sortTasks(tasks: readonly BackgroundTaskState[]): BackgroundTaskState[] {
  return [...tasks].sort((a, b) => {
    const aRunning = a.state === "running" ? 0 : 1;
    const bRunning = b.state === "running" ? 0 : 1;
    if (aRunning !== bRunning) return aRunning - bRunning;
    const aTime = Date.parse(a.endedAt ?? a.startedAt) || 0;
    const bTime = Date.parse(b.endedAt ?? b.startedAt) || 0;
    return bTime - aTime;
  });
}

/** Active and recent background tasks for this thread, with per-task stop controls. */
export function BackgroundTasks({ threadId }: { threadId: string }) {
  const byId = useThreadLogs((state) => state.logs[threadId]?.backgroundTasks ?? NO_TASKS);
  const tasks = useMemo(() => sortTasks(Object.values(byId)), [byId]);
  const runningCount = useMemo(() => tasks.filter((task) => task.state === "running").length, [tasks]);
  const now = useNow(runningCount > 0);
  const [errors, setErrors] = useState<Record<string, string>>({});
  usePendingStopsRevision();

  if (tasks.length === 0) return null;

  const handleStop = async (taskId: string) => {
    const key = jobStopKey(threadId, taskId);
    if (isPendingStop(key)) return;
    setErrors((prev) => {
      if (!(taskId in prev)) return prev;
      const next = { ...prev };
      delete next[taskId];
      return next;
    });
    const pending = runPendingStop(key, () => stopBackgroundTask(threadId, taskId));
    if (pending === false) return;
    try {
      await pending;
    } catch (error) {
      const message = error instanceof Error && error.message ? error.message : "Could not stop background task.";
      setErrors((prev) => ({ ...prev, [taskId]: message }));
    }
  };

  return (
    <section className="bg-tasks" aria-label="Background tasks">
      <div className="details-head">
        <span>
          Background tasks · {runningCount > 0 ? `${runningCount} running` : tasks.length}
        </span>
      </div>
      <ul className="bg-task-list">
        {tasks.map((task) => {
          const title = backgroundTaskTitle(task);
          const dur = durationOf(task, now);
          const canStop = task.stoppable && task.state === "running";
          const busy = isPendingStop(jobStopKey(threadId, task.taskId));
          const err = errors[task.taskId];
          return (
            <li key={task.taskId} className="bg-task-row" data-state={task.state}>
              <div className="bg-task-top">
                <span className="bg-task-title" title={title}>
                  {title}
                </span>
                <span className="bg-task-kind">{KIND_LABEL[task.kind]}</span>
                <span className="bg-task-state" data-state={task.state}>
                  {STATE_LABEL[task.state]}
                </span>
                {dur ? <span className="detail-age">{dur}</span> : null}
                {canStop ? (
                  <button
                    type="button"
                    className="bg-task-stop"
                    disabled={busy}
                    aria-label={busy ? `Stopping ${title}` : `Stop ${title}`}
                    onClick={() => void handleStop(task.taskId)}
                  >
                    <Square size={10} aria-hidden />
                    <span>{busy ? "Stopping…" : "Stop"}</span>
                  </button>
                ) : null}
              </div>
              {task.cwd ? (
                <div className="bg-task-meta">
                  <span className="bg-task-cwd" title={task.cwd}>
                    {task.cwd}
                  </span>
                </div>
              ) : null}
              {task.reason ? (
                <p className="bg-task-reason" data-state={task.state}>
                  {task.reason}
                </p>
              ) : null}
              {task.outputTail ? (
                <pre className="bg-task-tail">{task.outputTail}</pre>
              ) : null}
              {task.logPath ? (
                <p className="bg-task-log" title={task.logPath}>
                  Log: {task.logPath}
                </p>
              ) : null}
              {err ? (
                <p className="bg-task-error" role="alert">
                  {err}
                </p>
              ) : null}
            </li>
          );
        })}
      </ul>
    </section>
  );
}
