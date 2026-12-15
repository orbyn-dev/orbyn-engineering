// @vitest-environment node
import { expect, it } from "vitest";
import { invoiceOutcomeLog } from "../../../../mock/fixtures";
import type { AgUiEvent, JsonValue, WireThreadEvent } from "../../../api/types";
import { applyEvents, emptyLog } from "../../../product/timeline/projection";
import { groupOverview, overviewOutcome } from "./activityOverview";
import { activityRows } from "./activityView";

function fixture() {
  const events: WireThreadEvent[] = [];
  function add(event: AgUiEvent, run = "r") {
    const seq = events.length + 1;
    events.push({ seq, ts: new Date(seq * 100).toISOString(), thread_id: "t", run_id: run, event });
  }
  function start(runId = "r") {
    add({ type: "RUN_STARTED", threadId: "t", runId }, runId);
  }
  function read(toolCallId: string, path = "src/invoices.csv", outcome = "success", run = "r") {
    add({ type: "TOOL_CALL_START", toolCallId, toolCallName: "Read" }, run);
    add({ type: "TOOL_CALL_ARGS", toolCallId, delta: JSON.stringify({ path }) }, run);
    add({ type: "TOOL_CALL_RESULT", toolCallId, messageId: toolCallId, role: null, content: "retained" }, run);
    add({ type: "CUSTOM", name: "tool.outcome", value: { toolCallId, outcome } }, run);
  }
  function project() {
    const log = applyEvents("t", emptyLog, events);
    const rows = activityRows(log);
    return { rows, groups: groupOverview(rows, log.events), events: log.events };
  }
  start();
  return { events, add, start, read, project };
}

it("preserves each exact attempt and timestamp, including duplicated transport delivery", () => {
  const f = fixture();
  f.read("a");
  f.read("b");
  f.read("c");
  f.events.push(...f.events);
  const { groups, rows } = f.project();
  expect(groups.map((group) => group.length)).toEqual([1, 3]);
  expect(groups.flat()).toEqual(rows);
  const reverse = groupOverview([...rows].reverse(), f.project().events);
  expect(reverse.map((group) => group.length)).toEqual([3, 1]);
  expect(reverse.flat()).toEqual([...rows].reverse());
  expect(groups[1]!.map((row) => row.entry.ts)).toEqual([2, 6, 10].map((seq) => new Date(seq * 100).toISOString()));
});

it.each(["parallel", "subagent", "decision", "output", "gap", "backward", "missing", "unknown", "partial",
  "actor", "same basename", "reused id", "missing result", "dropped", "error"])("keeps reads separate across %s", (kind) => {
  const f = fixture();
  if (kind === "parallel") f.add({ type: "TOOL_CALL_START", toolCallId: "pending", toolCallName: "Read" });
  if (kind === "subagent") f.add({ type: "CUSTOM", name: "subagent.activity", value: {} });
  f.read("a");
  if (kind === "decision") f.add({ type: "CUSTOM", name: "approval", value: {} });
  if (kind === "output") f.add({ type: "CUSTOM", name: "tool.output", value: { toolCallId: "a", delta: "x" } });
  f.read(kind === "reused id" ? "a" : "b", kind === "same basename" ? "other/invoices.csv" : undefined,
    kind === "error" ? "failure" : "success");
  if (kind === "gap") for (const wire of f.events.slice(5)) wire.ts = new Date(60_000 + wire.seq).toISOString();
  if (kind === "backward") f.events[5]!.ts = new Date(0).toISOString();
  if (kind === "missing") for (const wire of f.events.slice(5)) wire.seq++;
  if (kind === "unknown") f.events.pop();
  if (kind === "partial") f.events.shift();
  if (kind === "actor") f.events[5]!.thread_id = "other";
  if (kind === "missing result") f.events.splice(7, 1);
  if (kind === "dropped") {
    const result = f.events[7]!.event;
    if (result.type === "TOOL_CALL_RESULT") result.content = "[output not kept]";
  }
  expect(f.project().groups.every((group) => group.length === 1)).toBe(true);
});

it("never interprets later finishes as recovery and scopes failures to their run", () => {
  const f = fixture();
  f.read("a", undefined, "failure");
  f.read("b", undefined, "failure");
  f.add({ type: "RUN_FINISHED", threadId: "t", runId: "r", outcome: { type: "success" } });
  f.start("other");
  f.add({ type: "RUN_FINISHED", threadId: "t", runId: "other", outcome: { type: "interrupt" } }, "other");
  const { rows, events } = f.project();
  expect(overviewOutcome(rows, events)).toEqual({ latestRunId: "other", status: "interrupted", failures: rows.slice(1, 3) });
  expect(overviewOutcome(rows, events, "other").failures).toEqual([]);
  expect(overviewOutcome(rows, events, "r").status).toBe("finished");
  f.add({ type: "CUSTOM", name: "thread.rewound", value: { through: 1 } });
  const next = f.project();
  expect(overviewOutcome(next.rows, next.events)).toEqual({ latestRunId: "r", status: "started", failures: [] });
});

it("processes 5,000 events without a per-attempt scan or losing any rows", () => {
  const f = fixture();
  for (let i = 0; i < 1249; i++) f.read(String(i));
  f.add({ type: "TEXT_MESSAGE_START", messageId: "answer", role: "assistant" });
  f.add({ type: "TEXT_MESSAGE_END", messageId: "answer" });
  f.add({ type: "RUN_FINISHED", threadId: "t", runId: "r", outcome: null });
  const { groups, rows, events } = f.project();
  expect(events).toHaveLength(5000);
  expect(groups[1]).toHaveLength(1249);
  expect(groups.flat()).toHaveLength(rows.length);
});

it("resumes grouping after an edit and separates groups at a hidden decision", () => {
  const f = fixture();
  f.add({ type: "TOOL_CALL_START", toolCallId: "edit", toolCallName: "Edit" });
  f.add({ type: "TOOL_CALL_RESULT", toolCallId: "edit", messageId: "edit", role: null, content: "updated" });
  f.read("a");
  f.read("b");
  f.add({ type: "CUSTOM", name: "approval", value: {} });
  f.read("c");
  f.read("d");
  const { rows, events } = f.project();
  const reads = rows.filter((row) => row.action === "read");
  expect(groupOverview(reads, events).map((group) => group.map((row) => row.tool?.callId)))
    .toEqual([["a", "b"], ["c", "d"]]);
});

it("keeps the three invoice reads before the report, with both edit failures visible", () => {
  const log = applyEvents("t-done", emptyLog, invoiceOutcomeLog());
  const rows = activityRows(log).reverse();
  const grouped = groupOverview(rows, log.events).filter((group) => group.length > 1);
  expect(grouped.map((group) => group.map((row) => row.tool?.callId))).toEqual([["third", "second", "first"]]);
  const summary = overviewOutcome(rows, log.events);
  expect(summary.failures.map((row) => row.tool?.callId)).toEqual(["dates-2", "dates-1"]);
  expect(summary.status).toBe("finished");
});

it("uses a later error without a visible start and ignores subsequent events from a known older run", () => {
  const f = fixture();
  f.add({ type: "RUN_FINISHED", threadId: "t", runId: "r", outcome: { type: "success" } });
  f.add({ type: "RUN_ERROR", message: "Launch failed", code: "engine_failed" }, "new");
  const latest = { latestRunId: "new", status: "error", failures: [] };
  expect(overviewOutcome([], f.events)).toEqual(latest);
  f.add({ type: "CUSTOM", name: "tool.heartbeat", value: {} });
  f.add({ type: "RUN_FINISHED", threadId: "t", runId: "r", outcome: { type: "cancelled" } });
  expect(overviewOutcome([], f.events)).toEqual(latest);
  expect(overviewOutcome([], f.events, "r").status).toBe("cancelled");
  f.add({ type: "CUSTOM", name: "thread.rewound", value: { through: 2 } }, "rewind");
  expect(overviewOutcome([], f.events)).toEqual({ latestRunId: "r", status: "finished", failures: [] });
});

it("does not borrow a previous finish for a newly observed run with missing lifecycle history", () => {
  const f = fixture();
  f.add({ type: "RUN_FINISHED", threadId: "t", runId: "r", outcome: null });
  f.add({ type: "TEXT_MESSAGE_START", messageId: "m", role: "assistant" }, "new");
  expect(overviewOutcome([], f.events)).toMatchObject({ latestRunId: "new", status: "unknown" });
  f.add({ type: "RUN_ERROR", code: "interrupted", message: "Interrupted." }, "new");
  expect(overviewOutcome([], f.events).status).toBe("interrupted");
  f.add({ type: "RUN_ERROR", code: null, message: "Older error" });
  expect(overviewOutcome([], f.events)).toMatchObject({ latestRunId: "new", status: "interrupted" });
});

it.each<[JsonValue, string]>([
  [null, "finished"], [{ type: "success" }, "finished"], [{ type: "cancelled" }, "cancelled"],
  [{ type: "interrupt" }, "interrupted"], [{ type: "future" }, "unknown"], [{}, "unknown"], ["success", "unknown"],
])("handles a terminal event without a visible start and outcome %j", (outcome, status) => {
  const f = fixture();
  f.add({ type: "RUN_FINISHED", threadId: "t", runId: "new", outcome }, "new");
  expect(overviewOutcome([], f.events)).toMatchObject({ latestRunId: "new", status });
  expect(overviewOutcome([], f.events, "r").status).toBe("started");
});
