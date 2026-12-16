import { useState } from "react";
import type { BackgroundTaskState } from "../../../../product/timeline/types";
import { useConnectionKind } from "../../../../product/state/connection";
import type { JobRow } from "./sessionRows";
import { stopBackgroundJob } from "./sessionViewApi";

/** Background jobs: status and duration without a stream; output and Stop only when they can work. */
export function JobSection({
  rows,
  threadId,
  threadTasks,
  onRefresh,
}: {
  rows: readonly JobRow[];
  threadId: string;
  /** Background tasks for the selected thread's own events; a worker job's output is not in this map. */
  threadTasks: Readonly<Record<string, BackgroundTaskState>>;
  onRefresh: () => void;
}) {
  const [openId, setOpenId] = useState<string | null>(null);
  const [stopping, setStopping] = useState<Record<string, boolean>>({});
  const [errors, setErrors] = useState<Record<string, string | null>>({});
  const connection = useConnectionKind();
  const stop = async (row: JobRow) => {
    const job = row.job;
    setStopping((previous) => ({ ...previous, [job.task_id]: true }));
    setErrors((previous) => ({ ...previous, [job.task_id]: null }));
    try {
      await stopBackgroundJob(job.worker_thread_id ?? threadId, job.task_id);
      onRefresh();
    } catch (failure) {
      setErrors((previous) => ({
        ...previous,
        [job.task_id]: failure instanceof Error && failure.message ? failure.message : "Couldn't stop this job.",
      }));
    } finally {
      setStopping((previous) => ({ ...previous, [job.task_id]: false }));
    }
  };
  return (
    <div className="crew-sp-rows" role="list" aria-label="Background jobs">
      {rows.map((row) => {
        const job = row.job;
        const open = openId === job.task_id;
        const canStop = job.stoppable && job.state === "running";
        const busy = Boolean(stopping[job.task_id]);
        const error = errors[job.task_id];
        const task = job.worker_thread_id ? undefined : threadTasks[job.task_id];
        const tail = row.outputTail ?? (job.worker_thread_id ? null : task?.outputTail?.trim() ?? null);
        const logPath = task?.logPath ?? null;
        const outputAvailable = row.outputAvailable;
        return (
          <div key={job.task_id} role="listitem" className="crew-sp-job">
            <div className="crew-sp-row crew-sp-job-row">
              <span className={"crew-sp-dot " + (row.tone === "good" ? "good" : row.tone === "bad" ? "bad" : row.tone === "info" ? "info" : "muted")} aria-hidden="true" />
              <span className="crew-sp-main">
                <b title={row.title}>{row.title}</b>
                <small>{row.detail}{job.kind ? " · " + job.kind : ""}</small>
              </span>
              <span className="crew-sp-meta">
                <span className={"crew-sp-pill " + (row.tone === "good" ? "good" : row.tone === "bad" ? "bad" : row.tone === "info" ? "info" : "muted")}>{row.meta}</span>
                {canStop ? (
                  <button
                    type="button"
                    className="crew-sp-stop"
                    disabled={busy || connection === "offline"}
                    onClick={() => void stop(row)}
                  >
                    {busy ? "Stopping…" : "Stop"}
                  </button>
                ) : null}
                <button
                  type="button"
                  className="crew-sp-link"
                  aria-expanded={open}
                  onClick={() => setOpenId(open ? null : job.task_id)}
                >
                  {open ? "Hide output" : "Show output"}
                </button>
              </span>
            </div>
            {error ? <p className="crew-sp-error" role="alert">{error}</p> : null}
            {open ? (
              <div className="crew-sp-job-output">
                {row.exitCode !== null ? (
                  <p className="crew-sp-note">
                    Exit code {row.exitCode}
                    {row.failureReason ? " · " + row.failureReason : ""}
                  </p>
                ) : row.failureReason ? (
                  <p className="crew-sp-note">Failure: {row.failureReason}</p>
                ) : null}
                {outputAvailable === false ? (
                  <p className="crew-sp-note">
                    Output unavailable · the service recorded no output preview or log reference for this job. This is not an empty output; open Activity for the job's record.
                  </p>
                ) : outputAvailable === true || tail ? (
                  tail ? (
                    <>
                      <pre className="crew-sp-output" tabIndex={0} aria-label={"Output of " + row.title}>{tail}</pre>
                      <p className="crew-sp-note">
                        {outputAvailable === true
                          ? "Redacted, shortened preview from the service. Opening the full log is on demand in Activity; missing lines are not reconstructed."
                          : "Captured output tail. Missing lines are not reconstructed and gaps are not inferred."}
                      </p>
                      {logPath ? <p className="crew-sp-note">Log: {logPath}</p> : null}
                    </>
                  ) : (
                    <p className="crew-sp-note">
                      Output was recorded, but no preview is available in the session view. Open Activity for the full log.
                    </p>
                  )
                ) : job.worker_thread_id ? (
                  <p className="crew-sp-note">
                    Reported by {row.sourceLabel}. Its output stays in that worker's conversation and Activity; the session view carries no preview for older jobs.
                  </p>
                ) : (
                  <p className="crew-sp-note">
                    No output preview is recorded in the session view yet. Opening the full log is on demand in Activity; the session view does not stream logs.
                  </p>
                )}
              </div>
            ) : null}
          </div>
        );
      })}
    </div>
  );
}
