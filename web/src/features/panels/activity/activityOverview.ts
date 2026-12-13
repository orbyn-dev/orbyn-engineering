import { outcomeType } from "../../../product/timeline/snapshots";
import { callOutcome, parsed, paths } from "../../../product/timeline/toolTrace";
import type { ThreadLog } from "../../../product/timeline/types";
import type { ActivityRow } from "./activityRow";

type Events = ThreadLog["events"];
type Wire = Events[number];
type Status = "finished" | "error" | "started" | "unknown" | "cancelled" | "interrupted";

// Accepted thread events are ordered and unique. A reverse minimum applies all
// rewind ranges, including nested rewinds, without searching ranges per event.
function visibleEvents(events: Events) {
  let through = Infinity;
  const visible: Wire[] = [];
  for (let i = events.length - 1; i >= 0; i--) {
    const wire = events[i]!;
    if (wire.seq <= through) visible.push(wire);
    const event = wire.event;
    if (event.type === "CUSTOM" && event.name === "thread.rewound") {
      const body = event.value;
      if (body && typeof body === "object" && !Array.isArray(body) &&
          typeof body.through === "number" && Number.isFinite(body.through) && body.through < wire.seq) {
        through = Math.min(through, body.through);
      }
    }
  }
  return visible.reverse();
}

/** A finish is a lifecycle record, never proof that an earlier failure was fixed. */
export function overviewOutcome(rows: readonly ActivityRow[], events: Events, runId?: string | null) {
  const visible = visibleEvents(events);
  // A run can first appear at its terminal event in a partial log. Once a
  // newer ID appears, late events from an earlier run cannot make it latest.
  const seen = new Set<string>();
  let latestRunId = runId || null;
  let status: Status = "unknown";
  const present = new Set<number>();
  for (const { seq, run_id, thread_id, event } of visible) {
    present.add(seq);
    if (!run_id?.trim() || (event.type === "CUSTOM" && event.name === "thread.rewound")) continue;
    if (!runId && !seen.has(run_id)) {
      seen.add(run_id);
      latestRunId = run_id;
      status = "unknown";
    }
    if (run_id !== latestRunId) continue;
    if (event.type === "RUN_ERROR") status = event.code === "interrupted" ? "interrupted" : "error";
    if (event.type !== "RUN_STARTED" && event.type !== "RUN_FINISHED") continue;
    if (event.runId !== run_id || event.threadId !== thread_id) status = "unknown";
    else if (event.type === "RUN_STARTED") status = "started";
    else {
      const outcome = outcomeType(event.outcome);
      // Older AG-UI finish records omit the optional outcome. A supplied
      // value with an unfamiliar shape has no established meaning.
      if (event.outcome == null || outcome === "success") status = "finished";
      else if (outcome === "cancelled") status = "cancelled";
      else if (outcome === "interrupt") status = "interrupted";
      else status = "unknown";
    }
  }
  const failures = rows.filter((row) => row.failed && (!runId || row.runId === runId) && present.has(row.entry.seq));
  return { latestRunId, status, failures };
}

function readCandidate(row: ActivityRow, wire: Wire) {
  const { tool } = row;
  const event = wire.event;
  if (event.type !== "TOOL_CALL_START" || !tool || row.failed || row.action !== "read" ||
      row.runId !== wire.run_id || tool.runId !== wire.run_id || tool.seq !== wire.seq ||
      row.entry.call !== tool.key || tool.callId !== event.toolCallId || !tool.callId.trim() ||
      tool.name !== event.toolCallName || !/^(read|read_file)$/i.test(tool.name) ||
      tool.output || tool.workflow || tool.app || callOutcome(tool) !== "success" ||
      !tool.result?.trim() || /\[output not kept|\[truncated/i.test(tool.result) ||
      tool.ts !== wire.ts || row.entry.ts !== wire.ts) return false;
  const files = paths(parsed(tool.args));
  return files.length === 1 && !!files[0]?.trim() && !/[\r\n]/.test(files[0]);
}

// Only a complete, uninterrupted call envelope can join the previous read.
// A result belongs to the call. Streamed output and all other events are barriers.
function readEnd(events: Events, start: number, row: ActivityRow) {
  const first = events[start]!;
  if (!readCandidate(row, first)) return null;
  const tool = row.tool!;
  let result = false;
  let success = false;
  let ended = false;
  let args = "";
  let time = Date.parse(first.ts);
  if (!Number.isFinite(time)) return null;
  let i = start + 1;
  for (; i < events.length; i++) {
    const wire = events[i]!;
    const event = wire.event;
    if (event.type === "TOOL_CALL_START" || event.type === "RUN_FINISHED") break;
    const next = Date.parse(wire.ts);
    if (wire.thread_id !== first.thread_id || wire.run_id !== first.run_id ||
        wire.seq !== events[i - 1]!.seq + 1 || !Number.isFinite(next) || next < time) return null;
    time = next;
    if (event.type === "CUSTOM" && event.name === "tool.outcome") {
      const body = event.value;
      if (success || !body || typeof body !== "object" || Array.isArray(body) ||
          body.toolCallId !== tool.callId || body.outcome !== "success") return null;
      success = true;
    } else if ("toolCallId" in event && event.toolCallId === tool.callId) {
      if (event.type === "TOOL_CALL_ARGS" && !ended && !result && !success) args += event.delta;
      else if (event.type === "TOOL_CALL_END" && !ended) ended = true;
      else if (event.type === "TOOL_CALL_RESULT" && !result && event.content === tool.result) result = true;
      else return null;
    } else break;
  }
  return result && success && args === tool.args ? { next: i, time } : null;
}

/** Keep original attempts and timestamps. The actor available on a tool event
 * is the owning thread/run only. Delegation makes that attribution ambiguous. */
export function groupOverview(rows: readonly ActivityRow[], events: Events): ActivityRow[][] {
  const visible = visibleEvents(events);
  const reads = new Map<number, ActivityRow>();
  for (const row of rows) if (row.action === "read") reads.set(row.entry.seq, row);
  const linked = new Map<number, number>();
  const seen = new Set<string>();
  const open = new Set<string>();
  let owner: string | null = null;
  let previous: { row: ActivityRow; next: number; time: number } | null = null;
  const thread = visible[0]?.thread_id;
  for (let i = 0; i < visible.length; i++) {
    const wire = visible[i]!;
    const { event, run_id } = wire;
    if (!thread?.trim() || wire.thread_id !== thread || (i && wire.seq <= visible[i - 1]!.seq)) {
      return rows.map((row) => [row]);
    }
    if (event.type === "RUN_STARTED") {
      owner = event.threadId === thread && event.runId === run_id && run_id?.trim() ? run_id : null;
      previous = null;
      seen.clear();
      open.clear();
    } else if (event.type === "RUN_FINISHED" || event.type === "RUN_ERROR" ||
        (event.type === "CUSTOM" && /^(subagent\.|crew\.|thread\.rewound)/.test(event.name)) ||
        (i && wire.seq !== visible[i - 1]!.seq + 1)) owner = null;
    if (!owner || run_id !== owner) continue;
    if (event.type === "TOOL_CALL_RESULT") open.delete(event.toolCallId);
    if (event.type !== "TOOL_CALL_START") continue;
    const ambiguous = open.size > 0 || seen.has(event.toolCallId);
    open.add(event.toolCallId);
    seen.add(event.toolCallId);
    const row = reads.get(wire.seq);
    const end = row && readEnd(visible, i, row);
    if (!row || !end || ambiguous) {
      previous = null;
      continue;
    }
    if (previous && previous.next === i && previous.row.tool!.name === row.tool!.name &&
        previous.row.tool!.args === row.tool!.args && previous.row.label === row.label) {
      const gap = Date.parse(wire.ts) - previous.time;
      if (gap >= 0 && gap <= 30_000) linked.set(wire.seq, previous.row.entry.seq);
    }
    previous = { row, ...end };
  }
  const groups: ActivityRow[][] = [];
  for (const row of rows) {
    const last = groups.at(-1);
    const adjacent = last?.at(-1)?.entry.seq;
    if (last && adjacent !== undefined && (linked.get(row.entry.seq) === adjacent || linked.get(adjacent) === row.entry.seq)) last.push(row);
    else groups.push([row]);
  }
  return groups;
}
