/**
 * Wire shape approved with W10 for `GET /api/crew/threads/{id}/jobs/{job_id}/log?cursor=<byte offset>`:
 * `text` is redacted UTF-8 and is the delta since the cursor (first poll = bounded tail window),
 * `truncated` means earlier bytes were skipped (replace the buffer), `available:false` means there is
 * no readable log for this job (clear the buffer; honest unavailable state), `ended` means the job
 * finished (stop polling). `job_id` is never echoed.
 *
 * Local wire type until W10 lands the Rust contract and `web/src/generated/CrewJobLog.ts`; once it is
 * merged, replace this interface with `import type { CrewJobLog } from "../../../../generated/CrewJobLog";
 * export type { CrewJobLog };` so there is one source of truth.
 */
export interface CrewJobLog {
  text: string;
  next_cursor: number;
  truncated: boolean;
  ended: boolean;
  available: boolean;
}

/** How often the tail polls while a job runs and the panel is visible. */
export const JOB_LOG_POLL_MS = 1000;

/** The client keeps a bounded view too: the last 64 KiB of characters. */
export const JOB_LOG_BUFFER_LIMIT = 64 * 1024;

/** Exact copy and state names for the job-log tail (shared with W6 for the design frame). */
export const JOB_LOG_COPY = {
  affordance: "Log",
  hide: "Hide log",
  loading: "Loading log…",
  tailing: "Tailing log · live",
  ended: "Log ended · the job finished; no more lines will arrive.",
  unavailable: "Log unavailable · no log is recorded for this job, or the recorded log is missing or expired.",
  stopped: "Tailing stopped.",
  redacted: "Secrets are redacted.",
  skipped: "Earlier log lines were skipped · showing the last 64 KiB.",
  trimmed: "This view keeps only the last 64 KiB of log.",
  emptyTailing: "No log output yet.",
  emptyEnded: "The job finished without writing log output.",
  copy: "Copy log",
  copied: "Copied",
  copyFailed: "Couldn’t copy the log.",
  stop: "Stop tailing",
  resume: "Resume tailing",
  retry: "Retry",
  close: "Close log",
} as const;

/** The visible states of one tail; `truncated`/local trimming are note flags on top of these. */
export type JobLogPhase = "loading" | "tailing" | "ended" | "unavailable" | "stopped" | "error";

/**
 * Applies one poll answer to the bounded buffer. `truncated:true` replaces the buffer (earlier
 * bytes were skipped or the file reset); otherwise the delta appends. `available:false` clears it.
 * When the merged text passes the 64 KiB client cap, only the tail is kept and `trimmed` is true.
 */
export function mergeJobLogText(previous: string, chunk: CrewJobLog): { text: string; trimmed: boolean } {
  if (!chunk.available) return { text: "", trimmed: false };
  const merged = (chunk.truncated ? "" : previous) + chunk.text;
  if (merged.length > JOB_LOG_BUFFER_LIMIT) {
    return { text: merged.slice(merged.length - JOB_LOG_BUFFER_LIMIT), trimmed: true };
  }
  return { text: merged, trimmed: false };
}

/** The path for one poll: no cursor on the first poll, then the absolute byte cursor the service returned. */
export function jobLogPath(threadId: string, jobId: string, cursor: number | null): string {
  const query = cursor === null ? "" : `?cursor=${encodeURIComponent(String(cursor))}`;
  return `/api/crew/threads/${encodeURIComponent(threadId)}/jobs/${encodeURIComponent(jobId)}/log${query}`;
}
