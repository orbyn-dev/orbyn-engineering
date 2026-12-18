// Round-16 mock sample of W5's Chief monitoring notice delivery record: one service-attested
// `crew.monitoring` custom event on the Chief thread plus the matching context.injection row
// carrying the monitoring source. Invented fixture; the shape is W5's documented schema 1.
import type { WireThreadEvent } from "../../src/api/types.ts";

export const MONITORING_BLOCK_DIGEST = "9f2c4d8a1b3e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8";
export const MONITORING_BLOCK_BYTES = 123;
export const MONITORING_SAMPLE_AT = new Date(2026, 11, 16, 10, 40, 0).toISOString();
export const MONITORING_DELIVERY_NOTE = "Delivered to the Chief's run context as data. Nothing was cancelled, stopped, restarted or retried; recorded delivery does not prove the model used it.";
export const MONITORING_RECORD_NOTE = "Delivered to the Chief's run context as data. Nothing was cancelled, stopped, restarted or retried; a monitoring notice never starts work beyond the wake that already happened. Recorded delivery does not prove the model used or acted on it.";
const NOTE = MONITORING_DELIVERY_NOTE;
const RECORD_NOTE = MONITORING_RECORD_NOTE;

/** The delivered and cleared entries of the sample record: one quiet-worker notice delivered, one verification notice cleared. */
export function monitoringSampleEntries(at: string = MONITORING_SAMPLE_AT) {
  return {
    delivered: [{
      key: "monitor:stuck_quiet:build:resume-report",
      code: "stuck_quiet",
      title: "Quiet worker · Builder · Report the resume behaviour",
      reason: "No meaningful result, changed artifact or check progress for 6 min.",
      tone: "warning",
      task_id: "resume-report", attempt_id: "resume-report", bot_id: "build", worker_thread_id: "w-resume-report",
      observed_at: at,
    }],
    cleared: [{
      key: "monitor:verification_unknown:build:resume-trace",
      code: "verification_unknown",
      title: "Completed · Verification unknown · Trace how the event log resumes after reload",
    }],
  };
}

/** Appends the sample `context.injection` (monitoring source) and `crew.monitoring` events after the log's tail. */
export function appendMonitoringSample(events: readonly WireThreadEvent[], threadId: string): WireThreadEvent[] {
  if (events.length === 0) return [...events];
  const last = events[events.length - 1]!;
  const seq = events.reduce((max, event) => Math.max(max, event.seq), 0);
  const at = MONITORING_SAMPLE_AT;
  const runId = last.run_id || "run";
  const { delivered, cleared } = monitoringSampleEntries(at);
  const injection: WireThreadEvent = {
    seq: seq + 1, thread_id: threadId, run_id: runId, ts: at,
    event: {
      type: "CUSTOM", name: "context.injection",
      value: {
        schema: 1, at, attempt: runId, engine: "claude", context_sent: true, after_compaction: false,
        instructions: { complete: true, added: [], changed: [], removed: [], omitted: [] },
        sources: [
          {
            kind: "monitoring", name: "chief_monitoring_notices", origin: "orbyn",
            version: MONITORING_BLOCK_DIGEST, bytes: MONITORING_BLOCK_BYTES, count: delivered.length,
            evidence: "included_by_orbyn", included: true, note: NOTE,
          },
          { kind: "context", name: "orbyn_context", origin: "orbyn", evidence: "included_by_orbyn", included: true },
        ],
        monitoring: {
          schema: 1, at, count: delivered.length,
          delivered: delivered.map((entry) => ({ code: entry.code, title: entry.title, reason: entry.reason, observed_at: entry.observed_at })),
          no_side_effects: true, note: NOTE,
        },
      },
    },
  };
  const record: WireThreadEvent = {
    seq: seq + 2, thread_id: threadId, run_id: runId, ts: at,
    event: {
      type: "CUSTOM", name: "crew.monitoring",
      value: {
        schema: 1, at, block_digest: MONITORING_BLOCK_DIGEST, block_bytes: MONITORING_BLOCK_BYTES,
        delivered, cleared, active: [],
        count: delivered.length, cleared_count: cleared.length, active_count: 0,
        no_side_effects: true, note: RECORD_NOTE,
      },
    },
  };
  return [...events, injection, record];
}
