import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { ApiFailure } from "../../../../api/client";
import type { BackgroundTaskState } from "../../../../product/timeline/types";
import { useConnectionKind } from "../../../../product/state/connection";
import {
  JOB_LOG_COPY,
  JOB_LOG_POLL_MS,
  mergeJobLogText,
  type CrewJobLog,
  type JobLogPhase,
} from "./jobLog";
import type { JobRow } from "./sessionRows";
import { isPendingStop, jobStopKey, runPendingStop, usePendingStopsRevision } from "../../../crew";
import { getCrewJobLog, stopBackgroundJob } from "./sessionViewApi";
import { findThreadFallback, focusIfDropped } from "../../focus/focusRestore";

/**
 * One job's recorded log tail: polls the Local job-log read (~1s) while the job runs and the tab
 * is visible, appends cursor deltas, replaces the buffer on a skip/reset, stops on ended or
 * unavailable, and keeps a bounded 64 KiB view. It never reads a client path: the read names the
 * selected thread and the job id only.
 */
function JobLogTail({ threadId, jobId, title, onClose }: { threadId: string; jobId: string; title: string; onClose(hadFocus: boolean): void }) {
  const [phase, setPhase] = useState<JobLogPhase>("loading");
  const [text, setText] = useState("");
  const [skipped, setSkipped] = useState(false);
  const [trimmed, setTrimmed] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [copied, setCopied] = useState<"idle" | "ok" | "failed">("idle");
  const [running, setRunning] = useState(true);
  const textRef = useRef("");
  const cursorRef = useRef<number | null>(null);
  const preRef = useRef<HTMLPreElement>(null);
  const stopBtnRef = useRef<HTMLButtonElement>(null);
  const resumeBtnRef = useRef<HTMLButtonElement>(null);
  const closeBtnRef = useRef<HTMLButtonElement>(null);
  const pendingFocusRef = useRef<"resume" | "stop" | null>(null);
  const followRef = useRef(true);
  const copyTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);

  useEffect(() => () => clearTimeout(copyTimer.current), []);
  useEffect(() => { pendingFocusRef.current = null; }, [threadId, jobId]);

  useLayoutEffect(() => {
    const target = pendingFocusRef.current;
    if (!target) return;
    if (target === "resume" && phase !== "stopped" && phase !== "error") return;
    if (target === "stop" && (phase === "stopped" || phase === "error")) return;
    pendingFocusRef.current = null;
    focusIfDropped(target === "resume" ? resumeBtnRef.current ?? closeBtnRef.current : stopBtnRef.current ?? closeBtnRef.current);
  }, [phase]);

  useEffect(() => {
    if (!running) return;
    let cancelled = false;
    let done = false;
    let inFlight = false;
    let timer: number | null = null;
    let controller: AbortController | null = null;

    const apply = (chunk: CrewJobLog) => {
      cursorRef.current = chunk.next_cursor;
      if (!chunk.available) {
        textRef.current = "";
        setText("");
        setSkipped(false);
        setTrimmed(false);
        setPhase("unavailable");
        setRunning(false);
        done = true;
        return;
      }
      const merged = mergeJobLogText(textRef.current, chunk);
      textRef.current = merged.text;
      setText(merged.text);
      if (chunk.truncated) {
        setSkipped(true);
        setTrimmed(merged.trimmed);
      } else if (merged.trimmed) {
        setTrimmed(true);
      }
      setError(null);
      if (chunk.ended) {
        setPhase("ended");
        setRunning(false);
        done = true;
        return;
      }
      setPhase("tailing");
    };

    const schedule = () => {
      if (cancelled || done || document.visibilityState === "hidden") return;
      timer = window.setTimeout(() => {
        timer = null;
        void tick();
      }, JOB_LOG_POLL_MS);
    };

    const tick = async () => {
      if (cancelled || done || inFlight || document.visibilityState === "hidden") return;
      inFlight = true;
      controller = new AbortController();
      try {
        const chunk = await getCrewJobLog(threadId, jobId, cursorRef.current, controller.signal);
        if (cancelled || controller.signal.aborted) return;
        apply(chunk);
        if (!done) schedule();
      } catch (failure) {
        if (cancelled || controller.signal.aborted) return;
        if (failure instanceof DOMException && failure.name === "AbortError") return;
        done = true;
        const message = failure instanceof ApiFailure ? failure.message : "Couldn't reach the Orbyn service.";
        setError(message);
        setPhase("error");
        setRunning(false);
      } finally {
        inFlight = false;
      }
    };

    const onVisibility = () => {
      if (cancelled || done) return;
      if (document.visibilityState === "hidden") {
        if (timer !== null) {
          window.clearTimeout(timer);
          timer = null;
        }
      } else if (timer === null && !inFlight) {
        void tick();
      }
    };

    document.addEventListener("visibilitychange", onVisibility);
    void tick();
    return () => {
      cancelled = true;
      if (timer !== null) window.clearTimeout(timer);
      controller?.abort();
      document.removeEventListener("visibilitychange", onVisibility);
    };
  }, [threadId, jobId, running]);

  useEffect(() => {
    const node = preRef.current;
    if (node && followRef.current) node.scrollTop = node.scrollHeight;
  }, [text]);

  const stop = () => {
    if (document.activeElement === stopBtnRef.current) pendingFocusRef.current = "resume";
    setRunning(false);
    setPhase("stopped");
  };
  const resume = () => {
    if (document.activeElement === resumeBtnRef.current) pendingFocusRef.current = "stop";
    setError(null);
    setPhase("loading");
    setRunning(true);
  };
  const copy = async () => {
    clearTimeout(copyTimer.current);
    try {
      await navigator.clipboard.writeText(textRef.current);
      setCopied("ok");
    } catch {
      setCopied("failed");
    }
    copyTimer.current = setTimeout(() => setCopied("idle"), 1500);
  };
  const onScroll = () => {
    const node = preRef.current;
    if (node) followRef.current = node.scrollHeight - node.scrollTop - node.clientHeight < 24;
  };

  const status = phase === "error"
    ? "Couldn't read this job's log · " + (error ?? "The service didn't answer.") + (error ? "" : " Retry when the service is reachable.")
    : JOB_LOG_COPY[phase];
  const canStop = phase === "loading" || phase === "tailing";

  return (
    <div className="crew-sp-job-log" role="group" aria-label={"Job log · " + title}>
      <div className="crew-sp-log-head">
        <p className="crew-sp-log-status" role="status" aria-live="polite">{status}</p>
        <span className="crew-sp-log-actions">
          {text ? (
            <button type="button" className="crew-sp-link" onClick={() => void copy()}>
              {copied === "ok" ? JOB_LOG_COPY.copied : JOB_LOG_COPY.copy}
            </button>
          ) : null}
          {canStop ? (
            <button ref={stopBtnRef} type="button" className="crew-sp-link" onClick={stop}>{JOB_LOG_COPY.stop}</button>
          ) : null}
          {phase === "stopped" || phase === "error" ? (
            <button ref={resumeBtnRef} type="button" className="crew-sp-link" onClick={resume}>
              {phase === "error" ? JOB_LOG_COPY.retry : JOB_LOG_COPY.resume}
            </button>
          ) : null}
          <button ref={closeBtnRef} type="button" className="crew-sp-link" onClick={() => onClose(document.activeElement === closeBtnRef.current)}>{JOB_LOG_COPY.close}</button>
        </span>
      </div>
      {phase === "unavailable" || phase === "error" ? null : text ? (
        <pre
          ref={preRef}
          className="crew-sp-output crew-sp-log-output"
          tabIndex={0}
          aria-label={"Log of " + title}
          onScroll={onScroll}
        >
          {text}
        </pre>
      ) : phase === "ended" ? (
        <p className="crew-sp-note">{JOB_LOG_COPY.emptyEnded}</p>
      ) : phase === "tailing" || phase === "loading" ? (
        <p className="crew-sp-note">{JOB_LOG_COPY.emptyTailing}</p>
      ) : null}
      {phase !== "unavailable" && phase !== "error" ? <p className="crew-sp-note">{JOB_LOG_COPY.redacted}</p> : null}
      {skipped ? <p className="crew-sp-note">{JOB_LOG_COPY.skipped}</p> : null}
      {trimmed ? <p className="crew-sp-note">{JOB_LOG_COPY.trimmed}</p> : null}
      {copied === "failed" ? <p className="crew-sp-note" role="alert">{JOB_LOG_COPY.copyFailed}</p> : null}
    </div>
  );
}

/** Background jobs: status and duration without a stream; output, on-demand log tail and Stop when they can work. */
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
  const [openLogId, setOpenLogId] = useState<string | null>(null);
  const [errors, setErrors] = useState<Record<string, string | null>>({});
  const listRef = useRef<HTMLDivElement>(null);
  const stopBtnRefs = useRef(new Map<string, HTMLButtonElement>());
  const outputBtnRefs = useRef(new Map<string, HTMLButtonElement>());
  const logBtnRefs = useRef(new Map<string, HTMLButtonElement>());
  const pendingFocusRef = useRef<{ threadId: string; taskId: string; kind: "stop" | "closeLog" } | null>(null);
  usePendingStopsRevision();
  const connection = useConnectionKind();

  const bindRef = (map: Map<string, HTMLButtonElement>, id: string) => (node: HTMLButtonElement | null) => { if (node) map.set(id, node); else map.delete(id); };
  useEffect(() => { pendingFocusRef.current = null; }, [threadId]);
  useLayoutEffect(() => {
    const pending = pendingFocusRef.current;
    if (!pending) return;
    if (pending.threadId !== threadId) { pendingFocusRef.current = null; return; }
    if (pending.kind === "closeLog") {
      if (openLogId === pending.taskId) return;
      pendingFocusRef.current = null;
      focusIfDropped(logBtnRefs.current.get(pending.taskId));
      return;
    }
    const current = rows.find((row) => row.job.task_id === pending.taskId);
    if (current && current.job.stoppable && current.job.state === "running") return;
    pendingFocusRef.current = null;
    focusIfDropped(outputBtnRefs.current.get(pending.taskId) ?? logBtnRefs.current.get(pending.taskId) ?? listRef.current?.querySelector<HTMLElement>("button:not(:disabled)") ?? findThreadFallback(listRef.current));
  }, [rows, openLogId, threadId]);

  const stop = async (row: JobRow) => {
    const job = row.job;
    const targetThreadId = job.worker_thread_id ?? threadId;
    const key = jobStopKey(targetThreadId, job.task_id);
    if (isPendingStop(key)) return;
    const hadFocus = document.activeElement === stopBtnRefs.current.get(job.task_id);
    setErrors((previous) => ({ ...previous, [job.task_id]: null }));
    const pending = runPendingStop(key, async () => {
      await stopBackgroundJob(targetThreadId, job.task_id);
      onRefresh();
    });
    if (pending === false) return;
    if (hadFocus) pendingFocusRef.current = { threadId, taskId: job.task_id, kind: "stop" };
    try {
      await pending;
    } catch (failure) {
      if (pendingFocusRef.current?.kind === "stop" && pendingFocusRef.current.taskId === job.task_id) {
        pendingFocusRef.current = null;
      }
      setErrors((previous) => ({
        ...previous,
        [job.task_id]: failure instanceof Error && failure.message ? failure.message : "Couldn't stop this job.",
      }));
    }
  };
  return (
    <div ref={listRef} className="crew-sp-rows" role="list" aria-label="Background jobs">
      {rows.map((row) => {
        const job = row.job;
        const open = openId === job.task_id;
        const logOpen = openLogId === job.task_id;
        const canStop = job.stoppable && job.state === "running";
        const busy = isPendingStop(jobStopKey(job.worker_thread_id ?? threadId, job.task_id));
        const error = errors[job.task_id];
        const task = job.worker_thread_id ? undefined : threadTasks[job.task_id];
        const tail = row.outputTail ?? (job.worker_thread_id ? null : task?.outputTail?.trim() ?? null);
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
                    ref={bindRef(stopBtnRefs.current, job.task_id)}
                    type="button"
                    className="crew-sp-stop"
                    aria-label={`${busy ? "Stopping…" : "Stop"} ${row.title}`}
                    disabled={busy || connection === "offline"}
                    onClick={() => void stop(row)}
                  >
                    {busy ? "Stopping…" : "Stop"}
                  </button>
                ) : null}
                <button
                  ref={bindRef(outputBtnRefs.current, job.task_id)}
                  type="button"
                  className="crew-sp-link"
                  aria-label={`${open ? "Hide output" : "Show output"}: ${row.title}`}
                  aria-expanded={open}
                  onClick={() => setOpenId(open ? null : job.task_id)}
                >
                  {open ? "Hide output" : "Show output"}
                </button>
                <button
                  ref={bindRef(logBtnRefs.current, job.task_id)}
                  type="button"
                  className="crew-sp-link"
                  aria-label={`${logOpen ? JOB_LOG_COPY.hide : JOB_LOG_COPY.affordance}: ${row.title}`}
                  aria-expanded={logOpen}
                  onClick={() => setOpenLogId(logOpen ? null : job.task_id)}
                >
                  {logOpen ? JOB_LOG_COPY.hide : JOB_LOG_COPY.affordance}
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
                          ? "Redacted, shortened preview from the service. Use Log for the recorded log tail on demand. Missing lines are not reconstructed and gaps are not inferred."
                          : "Captured output tail. Missing lines are not reconstructed and gaps are not inferred."}
                      </p>
                    </>
                  ) : (
                    <p className="crew-sp-note">
                      Output was recorded, but no preview is available in the session view. Use Log for the recorded log tail on demand.
                    </p>
                  )
                ) : job.worker_thread_id ? (
                  <p className="crew-sp-note">
                    Reported by {row.sourceLabel}. Its output stays in that worker's conversation and Activity; use Log to read the recorded job log on demand.
                  </p>
                ) : (
                  <p className="crew-sp-note">
                    No output preview is recorded in the session view yet. Use Log to read the recorded job log on demand; the session view does not stream logs.
                  </p>
                )}
              </div>
            ) : null}
            {logOpen ? (
              <JobLogTail threadId={threadId} jobId={job.task_id} title={row.title}
                onClose={(hadFocus) => { if (hadFocus) pendingFocusRef.current = { threadId, taskId: job.task_id, kind: "closeLog" }; setOpenLogId(null); }} />
            ) : null}
          </div>
        );
      })}
    </div>
  );
}
