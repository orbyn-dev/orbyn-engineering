import { describe, expect, it } from "vitest";
import type { AgUiEvent, JsonValue, WireThreadEvent } from "../../api/types";
import { applyEvents, emptyLog } from "./projection";
import { isCompactingThread } from "./compaction";
import { arrangeTimeline } from "./timeline";
import { toolFailed, traceTool } from "./toolTrace";

const ev = (seq: number, event: AgUiEvent): WireThreadEvent => ({
  seq,
  thread_id: "t",
  run_id: "r",
  ts: "2026-10-31T10:00:00Z",
  event,
});

const text = (seq: number, delta: string) =>
  ev(seq, { type: "TEXT_MESSAGE_CONTENT", messageId: "m", delta });
const start = (seq: number) =>
  ev(seq, { type: "TEXT_MESSAGE_START", messageId: "m", role: "assistant" });

describe("applyEvents", () => {
  it("accumulates streamed text", () => {
    const log = applyEvents("t", emptyLog, [start(1), text(2, "Hel"), text(3, "lo")]);
    expect(log.items).toHaveLength(1);
    expect(log.items[0]).toMatchObject({ kind: "message", text: "Hello", done: false });
    expect(log.lastSeq).toBe(3);
  });

  it("drops replayed seqs and returns the same log when nothing is new", () => {
    const first = applyEvents("t", emptyLog, [start(1), text(2, "a")]);
    const replay = applyEvents("t", first, [start(1), text(2, "a")]);
    expect(replay).toBe(first);
    const more = applyEvents("t", first, [text(2, "a"), text(3, "b")]);
    expect(more.items[0]).toMatchObject({ text: "ab" });
  });

  it("orders an out-of-order batch by seq", () => {
    const log = applyEvents("t", emptyLog, [text(3, "b"), start(1), text(2, "a")]);
    expect(log.items[0]).toMatchObject({ text: "ab" });
  });

  it("rebuilds when a late seq arrives behind the head", () => {
    const head = applyEvents("t", emptyLog, [start(1), text(3, "b")]);
    const late = applyEvents("t", head, [text(2, "a")]);
    expect(late.items[0]).toMatchObject({ text: "ab" });
    expect(late.lastSeq).toBe(3);
  });

  it("keeps a reused id apart per run", () => {
    const inRun = (seq: number, runId: string, event: AgUiEvent): WireThreadEvent => ({ ...ev(seq, event), run_id: runId });
    const turn = (at: number, runId: string, delta: string) => [
      inRun(at, runId, { type: "TEXT_MESSAGE_START", messageId: "msg1", role: "assistant" }),
      inRun(at + 1, runId, { type: "TEXT_MESSAGE_CONTENT", messageId: "msg1", delta }),
      inRun(at + 2, runId, { type: "TEXT_MESSAGE_END", messageId: "msg1" }),
      inRun(at + 3, runId, { type: "REASONING_MESSAGE_START", messageId: "rs1", role: "reasoning" }),
      inRun(at + 4, runId, { type: "TOOL_CALL_START", toolCallId: "c1", toolCallName: "Read" }),
    ];
    const log = applyEvents("t", emptyLog, [...turn(1, "a", "first"), ...turn(6, "b", "second")]);
    expect(log.items.map((item) => [item.runId, item.kind])).toEqual([
      ["a", "message"],
      ["a", "reasoning"],
      ["a", "tool"],
      ["b", "message"],
      ["b", "reasoning"],
      ["b", "tool"],
    ]);
    expect(log.items[0]).toMatchObject({ text: "first" });
    expect(log.items[3]).toMatchObject({ text: "second" });
  });

  it("joins tool arguments and results", () => {
    const log = applyEvents("t", emptyLog, [
      ev(1, { type: "TOOL_CALL_START", toolCallId: "c", toolCallName: "Read" }),
      ev(2, { type: "TOOL_CALL_ARGS", toolCallId: "c", delta: '{"a"' }),
      ev(3, { type: "TOOL_CALL_ARGS", toolCallId: "c", delta: ":1}" }),
      ev(4, { type: "TOOL_CALL_END", toolCallId: "c" }),
      ev(5, {
        type: "TOOL_CALL_RESULT",
        messageId: "x",
        toolCallId: "c",
        content: "ok",
        role: "tool",
      }),
    ]);
    expect(log.items[0]).toMatchObject({ kind: "tool", args: '{"a":1}', result: "ok", done: true });
  });

  it("accumulates streamed tool output until the result arrives", () => {
    const log = applyEvents("t", emptyLog, [
      ev(1, { type: "TOOL_CALL_START", toolCallId: "c", toolCallName: "Bash" }),
      ev(2, { type: "CUSTOM", name: "tool.output", value: { toolCallId: "c", delta: "line 1\n" } }),
      ev(3, { type: "CUSTOM", name: "tool.output", value: { toolCallId: "c", delta: "line 2" } }),
    ]);
    expect(log.items[0]).toMatchObject({ output: "line 1\nline 2", result: null, done: false });
  });

  it("replaces an approval snapshot in place, keeping its position", () => {
    const snapshot = (seq: number, state: string) =>
      ev(seq, {
        type: "ACTIVITY_SNAPSHOT",
        messageId: "a",
        activityType: "approval",
        content: { id: "ap1", summary: "Run tests", state },
        replace: true,
      });
    const log = applyEvents("t", emptyLog, [
      snapshot(1, "pending"),
      start(2),
      snapshot(3, "allowed"),
    ]);
    expect(log.items[0]).toMatchObject({ kind: "approval" });
    expect(log.items[0]?.kind === "approval" && log.items[0].approval.state).toBe("allowed");
    expect(log.items).toHaveLength(2);
  });

  it("keeps the existing activity when replace is false", () => {
    const log = applyEvents("t", emptyLog, [
      ev(1, {
        type: "ACTIVITY_SNAPSHOT",
        messageId: "p",
        activityType: "plan",
        content: { steps: ["One"] },
        replace: null,
      }),
      ev(2, {
        type: "ACTIVITY_SNAPSHOT",
        messageId: "p",
        activityType: "plan",
        content: { steps: ["Two"] },
        replace: false,
      }),
    ]);
    expect(log.items[0]).toMatchObject({ steps: [{ text: "One" }] });
  });

  it("shows run errors and cancellation as notices", () => {
    const log = applyEvents("t", emptyLog, [
      { ...ev(1, { type: "RUN_ERROR", message: "Engine exited", code: "engine_exit" }), run_id: "r1" },
      {
        ...ev(2, {
          type: "RUN_FINISHED",
          threadId: "t",
          runId: "r2",
          outcome: { type: "cancelled" },
        }),
        run_id: "r2",
      },
    ]);
    expect(log.items.map((item) => item.kind === "notice" && item.text)).toEqual([
      "Engine exited",
      "Stopped",
    ]);
    expect(log.timeline.at(0)).toMatchObject({ tone: "error" });
  });

  it("ignores late or duplicate events for a closed run_id", () => {
    const closed = applyEvents("t", emptyLog, [
      { ...ev(1, { type: "RUN_STARTED", threadId: "t", runId: "r1" }), run_id: "r1", ts: "2026-01-01T00:00:01Z" },
      { ...ev(2, { type: "TEXT_MESSAGE_START", messageId: "m1", role: "assistant" }), run_id: "r1", ts: "2026-01-01T00:00:02Z" },
      { ...ev(3, { type: "TEXT_MESSAGE_CONTENT", messageId: "m1", delta: "Done." }), run_id: "r1", ts: "2026-01-01T00:00:03Z" },
      { ...ev(4, { type: "RUN_FINISHED", threadId: "t", runId: "r1", outcome: { type: "cancelled" } }), run_id: "r1", ts: "2026-01-01T00:00:04Z" },
    ]);
    const afterLate = applyEvents("t", closed, [
      { ...ev(5, { type: "RUN_STARTED", threadId: "t", runId: "r1" }), run_id: "r1", ts: "2026-01-01T00:00:05Z" },
      { ...ev(6, { type: "TEXT_MESSAGE_CONTENT", messageId: "m1", delta: " zombie" }), run_id: "r1", ts: "2026-01-01T00:00:06Z" },
      { ...ev(7, { type: "TOOL_CALL_START", toolCallId: "tc1", toolCallName: "Bash" }), run_id: "r1", ts: "2026-01-01T00:00:07Z" },
    ]);
    expect(afterLate.runs.r1).toEqual({
      startedAt: "2026-01-01T00:00:01Z",
      endedAt: "2026-01-01T00:00:04Z",
      outcome: "cancelled",
    });
    const msg = afterLate.items.find((item) => item.kind === "message");
    expect(msg?.kind === "message" ? msg.text : null).toBe("Done.");
    expect(afterLate.items.some((item) => item.kind === "tool")).toBe(false);
  });

  it("keeps a reused activity id separate per run", () => {
    const plan = (seq: number, run: string, step: string): WireThreadEvent => ({
      ...ev(seq, {
        type: "ACTIVITY_SNAPSHOT",
        messageId: "plan",
        activityType: "plan",
        content: { steps: [step] },
        replace: true,
      }),
      run_id: run,
    });
    const log = applyEvents("t", emptyLog, [plan(1, "r1", "A"), plan(2, "r1", "B"), plan(3, "r2", "C")]);
    expect(log.items).toHaveLength(2);
    expect(log.items[0]).toMatchObject({ steps: [{ text: "B" }] });
  });

  it("shows the unmanaged notice from a terminal run", () => {
    const log = applyEvents("t", emptyLog, [
      ev(1, {
        type: "ACTIVITY_SNAPSHOT",
        messageId: "unmanaged",
        activityType: "unmanaged",
        content: { message: "Orbyn cannot review its actions." },
        replace: true,
      }),
    ]);
    expect(log.items[0]).toMatchObject({ kind: "notice", text: "Orbyn cannot review its actions." });
  });

  it("ignores content for a message that never started", () => {
    const log = applyEvents("t", emptyLog, [text(1, "orphan")]);
    expect(log.items).toHaveLength(0);
    expect(log.lastSeq).toBe(1);
  });

  it("attaches what a user message carried, before or after its start", () => {
    const files = [{ id: "a1", name: "notes.txt", mime: "text/plain", size: 5 }];
    const sent = (seq: number, value: JsonValue) => ({
      ...ev(seq, { type: "CUSTOM", name: "user.attachments", value }),
    });
    const startUser = (seq: number) =>
      ev(seq, { type: "TEXT_MESSAGE_START", messageId: "u1", role: "user" });

    const before = applyEvents("t", emptyLog, [
      sent(1, { attachments: files }),
      startUser(2),
      ev(3, { type: "TEXT_MESSAGE_CONTENT", messageId: "u1", delta: "read it" }),
    ]);
    expect(before.items[0]).toMatchObject({ role: "user", attachments: files });

    const after = applyEvents("t", emptyLog, [startUser(1), sent(2, { attachments: files })]);
    expect(after.items[0]).toMatchObject({ role: "user", attachments: files });

    const first = applyEvents("t", emptyLog, [sent(1, { attachments: files })]);
    const next = applyEvents("t", first, [startUser(2)]);
    expect(next.items[0]).toMatchObject({ role: "user", attachments: files });
  });

  it("keeps a Snap Shot's source on the sent attachment", () => {
    const source = { kind: "snap_shot", captured_at: "2026-11-22T14:32:08Z", app_name: "Safari", window_title: "Acme · Sign in" };
    const log = applyEvents("t", emptyLog, [
      ev(1, {
        type: "CUSTOM",
        name: "user.attachments",
        value: { attachments: [{ id: "a1", name: "Snap Shot.png", mime: "image/png", size: 5, source }] },
      }),
      ev(2, { type: "TEXT_MESSAGE_START", messageId: "u1", role: "user" }),
    ]);
    expect(log.items[0]).toMatchObject({ attachments: [{ id: "a1", source }] });
  });

  it("ignores malformed attachment entries", () => {
    const log = applyEvents("t", emptyLog, [
      ev(1, {
        type: "CUSTOM",
        name: "user.attachments",
        value: { attachments: [{ id: 1 }, { id: "a", name: "n", mime: "m", size: 1 }] },
      }),
      ev(2, { type: "TEXT_MESSAGE_START", messageId: "u1", role: "user" }),
    ]);
    expect(log.items[0]).toMatchObject({ attachments: [{ id: "a", name: "n", mime: "m", size: 1 }] });
  });

  it("renders an unknown activity type without crashing", () => {
    const log = applyEvents("t", emptyLog, [
      ev(1, {
        type: "ACTIVITY_SNAPSHOT",
        messageId: "x",
        activityType: "search",
        content: { q: "a" },
        replace: true,
      }),
    ]);
    expect(log.items[0]).toMatchObject({ kind: "activity", activityType: "search" });
  });
});

describe("thread.rewound", () => {
  const say = (at: number, id: string, role: "user" | "assistant", text: string): WireThreadEvent[] => [
    ev(at, { type: "TEXT_MESSAGE_START", messageId: id, role }),
    ev(at + 1, { type: "TEXT_MESSAGE_CONTENT", messageId: id, delta: text }),
    ev(at + 2, { type: "TEXT_MESSAGE_END", messageId: id }),
  ];
  const rewound = (seq: number, value: JsonValue): WireThreadEvent =>
    ev(seq, { type: "CUSTOM", name: "thread.rewound", value });

  const first = say(1, "a", "user", "first");
  const removed = say(4, "b", "assistant", "removed");
  const rewind = rewound(7, { through: 3 });
  const kept = say(8, "c", "assistant", "kept");
  const all = [...first, ...removed, rewind, ...kept];

  it("hides what a rewind removed and keeps what came after it", () => {
    const log = applyEvents("t", emptyLog, all);
    expect(log.items.map((item) => item.kind === "message" || item.kind === "notice" ? item.text : null)).toEqual([
      "first",
      "Continued from before this message in a new session. The engine was given the earlier conversation as text, not its own history.",
      "kept",
    ]);
    // The log itself stays whole; only the view leaves the removed events out.
    expect(log.events).toHaveLength(all.length);
    expect(log.timeline.some((entry) => entry.seq === 7)).toBe(true);
  });

  it("gives the same view however the batches split", () => {
    const oneShot = applyEvents("t", emptyLog, all);
    const rewindLast = applyEvents("t", applyEvents("t", emptyLog, [...first, ...removed, ...kept]), [rewind]);
    const rewindFirst = applyEvents(
      "t",
      applyEvents("t", applyEvents("t", applyEvents("t", emptyLog, [rewind]), first), removed),
      kept,
    );
    expect(rewindLast.items).toEqual(oneShot.items);
    expect(rewindFirst.items).toEqual(oneShot.items);
    expect(rewindLast.lastSeq).toBe(oneShot.lastSeq);
    expect(rewindFirst.lastSeq).toBe(oneShot.lastSeq);
  });

  it("drops every item and usage the removed events produced", () => {
    const log = applyEvents("t", emptyLog, [
      ...first,
      ev(4, { type: "REASONING_MESSAGE_START", messageId: "rs", role: "reasoning" }),
      ev(5, { type: "TOOL_CALL_START", toolCallId: "c", toolCallName: "Bash" }),
      ev(6, {
        type: "ACTIVITY_SNAPSHOT",
        messageId: "ap",
        activityType: "approval",
        content: { id: "ap1", summary: "Run tests", state: "pending" },
        replace: true,
      }),
      ev(7, { type: "CUSTOM", name: "usage", value: { input: 9 } }),
      rewound(9, { through: 3 }),
      ev(10, { type: "CUSTOM", name: "usage", value: { input: 3 } }),
    ]);
    expect(log.items.map((item) => item.kind)).toEqual(["message", "notice"]);
    expect(log.usage).toEqual({ input: 3 });
  });

  it("hides nothing when through is missing or not a finite number", () => {
    const values: JsonValue[] = [{}, { through: null }, { through: "3" }, { through: Number.NaN }];
    for (const value of values) {
      const log = applyEvents("t", emptyLog, [...first, ...removed, rewound(7, value), ...kept]);
      expect(log.items.flatMap((item) => item.kind === "message" ? [item.text] : [])).toEqual([
        "first",
        "removed",
        "kept",
      ]);
    }
  });

  it("says went back only for a native rewind, naming the engine", () => {
    const native = applyEvents("t", emptyLog, [rewound(1, { through: 0, native: true })], "Claude Code");
    expect(native.items[0]).toMatchObject({
      kind: "notice",
      text: "Went back to before this message. Claude Code continues in its own session from there.",
    });

    const handoff = applyEvents("t", emptyLog, [rewound(1, { through: 0 })], "Claude Code");
    expect(handoff.items[0]).toMatchObject({
      kind: "notice",
      text: "Continued from before this message in a new session. Claude Code was given the earlier conversation as text, not its own history.",
    });

    const notNative = applyEvents("t", emptyLog, [rewound(1, { through: 0, native: "true" })], "Claude Code");
    expect(notNative.items[0]).toMatchObject({
      kind: "notice",
      text: "Continued from before this message in a new session. Claude Code was given the earlier conversation as text, not its own history.",
    });

    const unnamed = applyEvents("t", emptyLog, [rewound(1, { through: 0, native: true })]);
    expect(unnamed.items[0]).toMatchObject({
      kind: "notice",
      text: "Went back to before this message. The engine continues in its own session from there.",
    });
  });
});

describe("background.stopped", () => {
  const stopped = (seq: number, value: JsonValue, runId = "r"): WireThreadEvent => ({
    ...ev(seq, { type: "CUSTOM", name: "background.stopped", value }),
    run_id: runId,
  });

  it("gathers one run's stopped tasks into one item, in arrival order", () => {
    const log = applyEvents("t", emptyLog, [
      stopped(1, { taskId: "s1", taskType: "local_bash", description: "pnpm dev --port 5173" }),
      stopped(2, { taskId: "a1", taskType: "local_agent", description: "Review callers of after()" }),
      stopped(3, { taskId: "c1", taskType: "codex_subagent", description: "Reviewer" }),
      stopped(4, { taskId: "w1", taskType: "local_workflow", description: "probe" }),
    ]);
    expect(log.items).toHaveLength(1);
    expect(log.items[0]).toMatchObject({
      kind: "stopped",
      key: "stopped:r",
      runId: "r",
      tasks: [
        { taskId: "s1", taskType: "local_bash", description: "pnpm dev --port 5173" },
        { taskId: "a1", taskType: "local_agent", description: "Review callers of after()" },
        { taskId: "c1", taskType: "codex_subagent", description: "Reviewer" },
      ],
    });
  });

  it("gives a workflow no stopped row", () => {
    const log = applyEvents("t", emptyLog, [stopped(1, { taskId: "w1", taskType: "local_workflow", description: "probe" })]);
    expect(log.items).toHaveLength(0);
  });

  it("keeps each run's stopped tasks under that run", () => {
    const log = applyEvents("t", emptyLog, [
      stopped(1, { taskId: "s1", taskType: "local_bash", description: "pnpm dev" }, "r1"),
      stopped(2, { taskId: "s2", taskType: "local_bash", description: "npm test" }, "r2"),
    ]);
    expect(log.items.map((item) => item.kind)).toEqual(["stopped", "stopped"]);
    expect(log.items[0]).toMatchObject({ key: "stopped:r1", runId: "r1", tasks: [{ taskId: "s1" }] });
    expect(log.items[1]).toMatchObject({ key: "stopped:r2", runId: "r2", tasks: [{ taskId: "s2" }] });
  });

  it("ignores a stopped event with no task id", () => {
    const log = applyEvents("t", emptyLog, [stopped(1, { taskType: "local_agent" })]);
    expect(log.items).toHaveLength(0);
  });

  it("ignores a custom event with another name", () => {
    const log = applyEvents("t", emptyLog, [
      ev(1, { type: "CUSTOM", name: "background.started", value: { taskId: "s1", taskType: "local_bash" } }),
    ]);
    expect(log.items).toHaveLength(0);
  });
});

describe("pi.notify", () => {
  it("projects Pi extension notifications into the work log and activity timeline without marking the run failed", () => {
    const log = applyEvents("t", emptyLog, [
      ev(1, { type: "RUN_STARTED", threadId: "t", runId: "r" }),
      ev(2, { type: "CUSTOM", name: "pi.notify", value: { message: "MCP unavailable", level: "warning" } }),
      ev(3, { type: "CUSTOM", name: "pi.notify", value: { title: "Lint", message: "2 issues", level: "error" } }),
      ev(4, { type: "CUSTOM", name: "pi.notify", value: { message: "Synced", notifyType: "info" } }),
      ev(5, { type: "TEXT_MESSAGE_START", messageId: "m1", role: "assistant" }),
      ev(6, { type: "TEXT_MESSAGE_CONTENT", messageId: "m1", delta: "Done" }),
      ev(7, { type: "TEXT_MESSAGE_END", messageId: "m1" }),
      ev(8, { type: "RUN_FINISHED", threadId: "t", runId: "r", outcome: { type: "success" } }),
    ]);

    expect(log.items.filter((item) => item.kind === "notice")).toEqual([
      { key: "notice:2", seq: 2, ts: "2026-10-31T10:00:00Z", runId: "r", kind: "notice", tone: "neutral", text: "MCP unavailable", code: null },
      { key: "notice:3", seq: 3, ts: "2026-10-31T10:00:00Z", runId: "r", kind: "notice", tone: "neutral", text: "Lint: 2 issues", code: null },
      { key: "notice:4", seq: 4, ts: "2026-10-31T10:00:00Z", runId: "r", kind: "notice", tone: "neutral", text: "Synced", code: null },
    ]);
    expect(log.timeline.slice(1, 4)).toEqual([
      { seq: 2, ts: "2026-10-31T10:00:00Z", label: "Extension warning", detail: "MCP unavailable", tone: "attention" },
      { seq: 3, ts: "2026-10-31T10:00:00Z", label: "Extension error", detail: "Lint: 2 issues", tone: "error" },
      { seq: 4, ts: "2026-10-31T10:00:00Z", label: "Extension notice", detail: "Synced", tone: "neutral" },
    ]);

    // While live, notices sit in the live work log; once finished, they fold into the turn's work log.
    const live = arrangeTimeline(log.items, { r: { startedAt: "2026-10-31T10:00:00Z", endedAt: null, outcome: null } }, "r");
    expect(live.some((entry) => entry.kind === "notice" && entry.text === "MCP unavailable")).toBe(true);

    const finished = arrangeTimeline(log.items, log.runs, null);
    expect(finished.map((entry) => entry.kind)).toEqual(["fold", "message"]);
    const fold = finished[0];
    expect(fold?.kind === "fold" ? fold.entries.map((entry) => entry.kind === "notice" ? entry.text : null) : []).toEqual([
      "MCP unavailable",
      "Lint: 2 issues",
      "Synced",
    ]);
  });

  it("surfaces engine.warning as a visible notice and attention work-log entry", () => {
    const log = applyEvents("t", emptyLog, [
      ev(1, { type: "RUN_STARTED", threadId: "t", runId: "r" }),
      ev(2, { type: "CUSTOM", name: "engine.warning", value: { message: "retired-model is not available, so this turn runs on fallback-model." } }),
      ev(3, { type: "CUSTOM", name: "engine.warning", value: {} }),
      ev(4, { type: "RUN_FINISHED", threadId: "t", runId: "r", outcome: { type: "success" } }),
    ]);
    expect(log.items.filter((item) => item.kind === "notice")).toEqual([
      { key: "notice:2", seq: 2, ts: "2026-10-31T10:00:00Z", runId: "r", kind: "notice", tone: "neutral", text: "retired-model is not available, so this turn runs on fallback-model.", code: "engine_warning" },
      { key: "notice:3", seq: 3, ts: "2026-10-31T10:00:00Z", runId: "r", kind: "notice", tone: "neutral", text: "The engine reported a warning.", code: "engine_warning" },
    ]);
    expect(log.timeline.filter((entry) => entry.label === "Engine warning")).toEqual([
      { seq: 2, ts: "2026-10-31T10:00:00Z", label: "Engine warning", detail: "retired-model is not available, so this turn runs on fallback-model.", tone: "attention" },
      { seq: 3, ts: "2026-10-31T10:00:00Z", label: "Engine warning", detail: "The engine reported a warning.", tone: "attention" },
    ]);
    // Unlike routine notices, a fallback warning stays readable after the turn rather than folding away.
    const finished = arrangeTimeline(log.items, log.runs, null);
    expect(finished.filter((entry) => entry.kind === "notice").map((entry) => entry.kind === "notice" ? entry.text : null)).toEqual([
      "retired-model is not available, so this turn runs on fallback-model.",
      "The engine reported a warning.",
    ]);
  });

  it("ignores empty or missing pi.notify messages", () => {
    const log = applyEvents("t", emptyLog, [
      ev(1, { type: "CUSTOM", name: "pi.notify", value: {} }),
      ev(2, { type: "CUSTOM", name: "pi.notify", value: { message: "   " } }),
      ev(3, { type: "CUSTOM", name: "pi.notify", value: null }),
    ]);
    expect(log.items).toHaveLength(0);
    expect(log.timeline).toHaveLength(0);
  });
});

describe("context.compacted", () => {
  it("preserves code context.compacted, formats token deltas, and resets stale usage", () => {
    const log = applyEvents("t", emptyLog, [
      ev(1, { type: "CUSTOM", name: "usage", value: { total_tokens: 185_000, context_window: 200_000 } }),
      ev(2, { type: "CUSTOM", name: "context.compacted", value: null }),
    ]);
    expect(log.items).toEqual([
      {
        key: "notice:2",
        seq: 2,
        ts: "2026-10-31T10:00:00Z",
        runId: "r",
        kind: "notice",
        tone: "neutral",
        text: "Conversation compacted",
        code: "context.compacted",
      },
    ]);
    expect(log.usage).toBeNull();

    const withCounts = applyEvents("t", emptyLog, [
      ev(1, { type: "CUSTOM", name: "usage", value: { total_tokens: 185_000, context_window: 200_000 } }),
      ev(2, { type: "CUSTOM", name: "context.compacted", value: { before_tokens: 180_000, after_tokens: 40_000 } }),
    ]);
    expect(withCounts.items[0]).toMatchObject({
      kind: "notice",
      code: "context.compacted",
      text: "Conversation compacted · 180,000 → 40,000 tokens",
    });
    expect(withCounts.usage).toEqual({ total_tokens: 40_000, context_window: 200_000 });

    const camelCounts = applyEvents("t", emptyLog, [
      ev(1, { type: "CUSTOM", name: "usage", value: { total_tokens: 150_000, context_window: 200_000 } }),
      ev(2, { type: "CUSTOM", name: "context.compacted", value: { beforeTokenCount: 150_000, afterTokenCount: 25_000 } }),
    ]);
    expect(camelCounts.items[0]).toMatchObject({
      kind: "notice",
      code: "context.compacted",
      text: "Conversation compacted · 150,000 → 25,000 tokens",
    });
    expect(camelCounts.usage).toEqual({ total_tokens: 25_000, context_window: 200_000 });
  });

  it("keeps context.compacted notices and context-compaction activities visible outside collapsed folds", () => {
    const log = applyEvents("t", emptyLog, [
      ev(1, { type: "RUN_STARTED", threadId: "t", runId: "r" }),
      ev(2, { type: "TEXT_MESSAGE_START", messageId: "u1", role: "user" }),
      ev(3, { type: "TEXT_MESSAGE_CONTENT", messageId: "u1", delta: "Continue" }),
      ev(4, { type: "TEXT_MESSAGE_END", messageId: "u1" }),
      ev(5, { type: "TOOL_CALL_START", toolCallId: "c1", toolCallName: "Read" }),
      ev(6, { type: "TOOL_CALL_END", toolCallId: "c1" }),
      ev(7, { type: "CUSTOM", name: "context.compacted", value: null }),
      ev(8, {
        type: "ACTIVITY_SNAPSHOT",
        messageId: "cmp1",
        activityType: "context-compaction",
        content: { status: "completed", before_tokens: 120_000, after_tokens: 30_000 },
        replace: true,
      }),
      ev(9, { type: "TEXT_MESSAGE_START", messageId: "a1", role: "assistant" }),
      ev(10, { type: "TEXT_MESSAGE_CONTENT", messageId: "a1", delta: "Done" }),
      ev(11, { type: "TEXT_MESSAGE_END", messageId: "a1" }),
      ev(12, { type: "RUN_FINISHED", threadId: "t", runId: "r", outcome: { type: "success" } }),
    ]);
    const entries = arrangeTimeline(log.items, log.runs, null);
    expect(entries.map((entry) => entry.kind)).toEqual(["message", "fold", "notice", "activity", "message"]);
    const fold = entries[1];
    expect(fold?.kind === "fold" ? fold.entries.some((entry) => entry.kind === "notice" || entry.kind === "activity") : true).toBe(false);
  });

  it("projects context.compacting -> context.compacted with beforeTokens/afterTokens, resets usage, and removes the running placeholder", () => {
    const initial = applyEvents("t", emptyLog, [
      ev(1, { type: "CUSTOM", name: "usage", value: { total_tokens: 184_000, context_window: 200_000 } }),
      ev(2, { type: "CUSTOM", name: "context.compacting", value: { trigger: "auto", compactionId: "cmp-1" } }),
    ]);

    expect(initial.items).toEqual([
      {
        key: "compacting:r:cmp-1",
        seq: 2,
        ts: "2026-10-31T10:00:00Z",
        runId: "r",
        kind: "activity",
        activityType: "context-compaction",
        content: { status: "running", trigger: "auto", compactionId: "cmp-1" },
      },
    ]);
    expect(isCompactingThread(null, initial.items, undefined)).toBe(true);

    const settled = applyEvents("t", initial, [
      ev(3, {
        type: "CUSTOM",
        name: "context.compacted",
        value: { trigger: "auto", beforeTokens: 184_000, afterTokens: 19_000 },
      }),
    ]);

    expect(settled.items).toEqual([
      {
        key: "notice:3",
        seq: 3,
        ts: "2026-10-31T10:00:00Z",
        runId: "r",
        kind: "notice",
        tone: "neutral",
        text: "Conversation compacted · 184,000 → 19,000 tokens",
        code: "context.compacted",
      },
    ]);
    expect(settled.usage).toEqual({ total_tokens: 19_000, context_window: 200_000 });
    expect(isCompactingThread(null, settled.items, undefined)).toBe(false);

    const clearedUsage = applyEvents("t", initial, [
      ev(3, {
        type: "CUSTOM",
        name: "context.compacted",
        value: { trigger: "manual", beforeTokens: null, afterTokens: null, summary: null },
      }),
    ]);
    expect(clearedUsage.items).toHaveLength(1);
    expect(clearedUsage.items[0]).toMatchObject({ kind: "notice", code: "context.compacted", text: "Conversation compacted" });
    expect(clearedUsage.usage).toBeNull();
  });

  it("projects context.compacting -> context.compaction_failed, preserves usage, removes the running placeholder, and settles manual/auto compaction", () => {
    const baseEvents: WireThreadEvent[] = [
      ev(1, { type: "RUN_STARTED", threadId: "t", runId: "r" }),
      ev(2, { type: "TEXT_MESSAGE_START", messageId: "u1", role: "user" }),
      ev(3, { type: "TEXT_MESSAGE_CONTENT", messageId: "u1", delta: "/compact" }),
      ev(4, { type: "TEXT_MESSAGE_END", messageId: "u1" }),
      ev(5, { type: "CUSTOM", name: "usage", value: { total_tokens: 184_000, context_window: 200_000 } }),
      ev(6, { type: "CUSTOM", name: "context.compacting", value: { trigger: "manual" } }),
    ];
    const compacting = applyEvents("t", emptyLog, baseEvents);
    expect(isCompactingThread({ id: "r" }, compacting.items, undefined)).toBe(true);
    expect(isCompactingThread(null, compacting.items, undefined)).toBe(true);

    const failed = applyEvents("t", compacting, [
      ev(7, { type: "CUSTOM", name: "context.compaction_failed", value: { trigger: "manual", message: "timed out", cancelled: false } }),
      ev(8, { type: "RUN_FINISHED", threadId: "t", runId: "r", outcome: { type: "success" } }),
    ]);

    expect(failed.items.filter((item) => item.kind === "activity")).toHaveLength(0);
    expect(failed.items.filter((item) => item.kind === "notice")).toEqual([
      {
        key: "notice:7",
        seq: 7,
        ts: "2026-10-31T10:00:00Z",
        runId: "r",
        kind: "notice",
        tone: "error",
        text: "Context compaction failed · timed out",
        code: "context.compaction_failed",
      },
    ]);
    expect(failed.usage).toEqual({ total_tokens: 184_000, context_window: 200_000 });
    expect(isCompactingThread({ id: "r" }, failed.items, undefined)).toBe(false);
    expect(arrangeTimeline(failed.items, failed.runs, null).map((entry) => entry.kind)).toEqual(["message", "notice"]);

    const stopped = applyEvents("t", compacting, [
      ev(7, { type: "CUSTOM", name: "context.compaction_failed", value: { trigger: "manual", message: "", cancelled: true } }),
      ev(8, { type: "RUN_FINISHED", threadId: "t", runId: "r", outcome: { type: "success" } }),
    ]);

    expect(stopped.items.filter((item) => item.kind === "activity")).toHaveLength(0);
    expect(stopped.items.filter((item) => item.kind === "notice")).toEqual([
      {
        key: "notice:7",
        seq: 7,
        ts: "2026-10-31T10:00:00Z",
        runId: "r",
        kind: "notice",
        tone: "neutral",
        text: "Compaction stopped",
        code: "context.compaction_stopped",
      },
    ]);
    expect(stopped.usage).toEqual({ total_tokens: 184_000, context_window: 200_000 });
    expect(isCompactingThread({ id: "r" }, stopped.items, undefined)).toBe(false);
    expect(arrangeTimeline(stopped.items, stopped.runs, null).map((entry) => entry.kind)).toEqual(["message", "notice"]);

    const failedNoMsg = applyEvents("t", compacting, [
      ev(7, { type: "CUSTOM", name: "context.compaction_failed", value: { trigger: "auto" } }),
    ]);
    expect(failedNoMsg.items.at(-1)).toMatchObject({
      kind: "notice",
      tone: "error",
      code: "context.compaction_failed",
      text: "Context compaction failed",
    });
    expect(failedNoMsg.usage).toEqual({ total_tokens: 184_000, context_window: 200_000 });

    const foldedTurn = applyEvents("t", emptyLog, [
      ev(1, { type: "RUN_STARTED", threadId: "t", runId: "r" }),
      ev(2, { type: "TEXT_MESSAGE_START", messageId: "u1", role: "user" }),
      ev(3, { type: "TEXT_MESSAGE_CONTENT", messageId: "u1", delta: "Continue" }),
      ev(4, { type: "TEXT_MESSAGE_END", messageId: "u1" }),
      ev(5, { type: "TOOL_CALL_START", toolCallId: "c1", toolCallName: "Read" }),
      ev(6, { type: "TOOL_CALL_END", toolCallId: "c1" }),
      ev(7, { type: "CUSTOM", name: "context.compaction_failed", value: { trigger: "auto", message: "timed out", cancelled: false } }),
      ev(8, { type: "CUSTOM", name: "context.compaction_failed", value: { trigger: "auto", message: "", cancelled: true } }),
      ev(9, { type: "RUN_FINISHED", threadId: "t", runId: "r", outcome: { type: "success" } }),
    ]);
    const foldedEntries = arrangeTimeline(foldedTurn.items, foldedTurn.runs, null);
    expect(foldedEntries.map((entry) => entry.kind)).toEqual(["message", "fold", "notice", "notice"]);
  });

  it("projects crew.bot_result into a single BotResultItem and suppresses its paired synthetic assistant message", () => {
    const withExplicitId = applyEvents("t", emptyLog, [
      ev(1, {
        type: "CUSTOM",
        name: "crew.bot_result",
        value: {
          botId: "review",
          botName: "Reviewer",
          role: "reviewer",
          taskId: "task-r1",
          workerThreadId: "child-1",
          worktree: "/tmp/wt/crew-bot-review",
          status: "Done",
          summary: "No blocking defects found.",
          error: null,
          messageId: "crew-bot-msg1",
        },
      }),
      ev(2, { type: "TEXT_MESSAGE_START", messageId: "crew-bot-msg1", role: "assistant" }),
      ev(3, {
        type: "TEXT_MESSAGE_CONTENT",
        messageId: "crew-bot-msg1",
        delta: "**Reviewer** (`@review`, `task-r1`) — Done:\n\nNo blocking defects found.",
      }),
      ev(4, { type: "TEXT_MESSAGE_END", messageId: "crew-bot-msg1" }),
      ev(5, {
        type: "CUSTOM",
        name: "crew.bot_result",
        value: { broken: true },
      }),
    ]);

    expect(withExplicitId.items).toHaveLength(1);
    const item = withExplicitId.items[0];
    expect(item?.kind).toBe("bot_result");
    if (item?.kind === "bot_result") {
      expect(item.botId).toBe("review");
      expect(item.botName).toBe("Reviewer");
      expect(item.status).toBe("Done");
      expect(item.summary).toBe("No blocking defects found.");
      expect(item.fallbackMessageId).toBe("crew-bot-msg1");
    }

    // Legacy logs without `messageId` on `crew.bot_result` still suppress the paired `crew-bot-*` fallback.
    const legacy = applyEvents("t", emptyLog, [
      ev(1, {
        type: "CUSTOM",
        name: "crew.bot_result",
        value: {
          botId: "build",
          botName: "Builder",
          role: "builder",
          taskId: "task-legacy-1",
          status: "Failed",
          error: "build failed",
        },
      }),
      ev(2, { type: "TEXT_MESSAGE_START", messageId: "crew-bot-old", role: "assistant" }),
      ev(3, {
        type: "TEXT_MESSAGE_CONTENT",
        messageId: "crew-bot-old",
        delta: "**Builder** (`@build`, `task-legacy-1`) — Failed: build failed",
      }),
      ev(4, { type: "TEXT_MESSAGE_END", messageId: "crew-bot-old" }),
    ]);
    expect(legacy.items).toHaveLength(1);
    expect(legacy.items[0]?.kind).toBe("bot_result");

    // Multi-batch incremental SSE delivery suppresses fallback message arriving in a later batch.
    const batch1 = applyEvents("t", emptyLog, [
      ev(1, {
        type: "CUSTOM",
        name: "crew.bot_result",
        value: {
          botId: "review",
          botName: "Reviewer",
          role: "reviewer",
          taskId: "task-inc-1",
          status: "Done",
          summary: "Incremental summary.",
          messageId: "crew-bot-inc1",
        },
      }),
    ]);
    const batch2 = applyEvents("t", batch1, [
      ev(2, { type: "TEXT_MESSAGE_START", messageId: "crew-bot-inc1", role: "assistant" }),
      ev(3, { type: "TEXT_MESSAGE_CONTENT", messageId: "crew-bot-inc1", delta: "duplicate text" }),
      ev(4, { type: "TEXT_MESSAGE_END", messageId: "crew-bot-inc1" }),
    ]);
    expect(batch2.items).toHaveLength(1);
    expect(batch2.items[0]?.kind).toBe("bot_result");
  });

  it("projects subagent.activity metadata (model, effort, toolCount, transcriptPath, recentText) across harnesses", () => {
    const log = applyEvents("t", emptyLog, [
      ev(1, { type: "TOOL_CALL_START", toolCallId: "toolu_1", toolCallName: "Agent" }),
      ev(2, {
        type: "CUSTOM",
        name: "subagent.activity",
        value: {
          parentToolCallId: "toolu_1",
          model: "claude-haiku-4-5-20251001",
          toolCount: 2,
          tools: ["Read", "Grep"],
          tool: "Grep",
          text: "Scanning auth files",
          status: "running",
        },
      }),
      ev(3, {
        type: "CUSTOM",
        name: "subagent.activity",
        value: {
          parentToolCallId: "toolu_1",
          toolCount: 1,
          tools: ["Bash"],
          tool: "Bash",
          status: "running",
        },
      }),
      ev(4, { type: "TOOL_CALL_RESULT", messageId: "m1", toolCallId: "toolu_1", content: "4 files", role: "tool" }),
      ev(5, {
        type: "CUSTOM",
        name: "subagent.activity",
        value: {
          id: "codex-sub-1",
          tool: "spawn_agent",
          status: "inProgress",
          agentPath: "root/reviewer",
          model: "gpt-5.4-mini",
          reasoningEffort: "high",
        },
      }),
      ev(6, {
        type: "CUSTOM",
        name: "subagent.activity",
        value: {
          id: "cursor-sub-1",
          parentToolCallId: "cursor-call-1",
          agentPath: "Read package.json",
          kind: "tool-call-started",
          tool: "read",
          status: "running",
          model: "claude-4.5-haiku",
          transcriptPath: "/tmp/cursor/agent-1.jsonl",
        },
      }),
      ev(7, {
        type: "CUSTOM",
        name: "subagent.activity",
        value: {
          id: "cursor-sub-1",
          parentToolCallId: "cursor-call-1",
          kind: "text-delta",
          tool: "text",
          status: "running",
          text: "Reading package.json",
        },
      }),
    ]);

    expect(log.subagents).toEqual([
      {
        id: "toolu_1",
        parentToolCallId: "toolu_1",
        tool: "Bash",
        status: "completed",
        agentPath: null,
        model: "claude-haiku-4-5-20251001",
        toolCount: 3,
        recentTools: ["Read", "Grep", "Bash"],
        recentText: "Scanning auth files",
      },
      {
        id: "codex-sub-1",
        tool: "spawn_agent",
        status: "inProgress",
        agentPath: "root/reviewer",
        model: "gpt-5.4-mini",
        effort: "high",
      },
      {
        id: "cursor-sub-1",
        parentToolCallId: "cursor-call-1",
        tool: "text",
        status: "running",
        agentPath: "Read package.json",
        model: "claude-4.5-haiku",
        toolCount: 1,
        recentTools: ["read"],
        transcriptPath: "/tmp/cursor/agent-1.jsonl",
        recentText: "Reading package.json",
      },
    ]);
  });

  it("replaces complete JSON object tool args on update while preserving streaming partial JSON chunks", () => {
    const replaced = applyEvents("t", emptyLog, [
      ev(1, { type: "TOOL_CALL_START", toolCallId: "shell-1", toolCallName: "shell" }),
      ev(2, { type: "TOOL_CALL_ARGS", toolCallId: "shell-1", delta: '{"cwd":"/repo"}' }),
      ev(3, { type: "TOOL_CALL_ARGS", toolCallId: "shell-1", delta: '{"command":"cargo test","cwd":"/repo"}' }),
      ev(4, { type: "TOOL_CALL_END", toolCallId: "shell-1" }),
      ev(5, { type: "CUSTOM", name: "tool.finished", value: { toolCallId: "shell-1", exitCode: 101 } }),
      ev(6, { type: "CUSTOM", name: "tool.outcome", value: { toolCallId: "shell-1", outcome: "failure" } }),
      ev(7, { type: "TOOL_CALL_RESULT", messageId: "m1", toolCallId: "shell-1", content: "test failed", role: "tool" }),
    ]);
    const tool = replaced.items[0];
    expect(tool?.kind).toBe("tool");
    if (tool?.kind === "tool") {
      expect(tool.args).toBe('{"command":"cargo test","cwd":"/repo"}');
      expect(traceTool(tool)).toEqual({ action: "command", label: "cargo test", command: "cargo test" });
      expect(tool.exitCode).toBe(101);
      expect(tool.outcome).toBe("failure");
      expect(toolFailed(tool)).toBe(true);
    }

    // Streaming partial JSON chunks still concatenate normally, even when a nested object chunk is valid JSON.
    const streamed = applyEvents("t", emptyLog, [
      ev(1, { type: "TOOL_CALL_START", toolCallId: "stream-1", toolCallName: "shell" }),
      ev(2, { type: "TOOL_CALL_ARGS", toolCallId: "stream-1", delta: '{"a"' }),
      ev(3, { type: "TOOL_CALL_ARGS", toolCallId: "stream-1", delta: ':1,"nested":' }),
      ev(4, { type: "TOOL_CALL_ARGS", toolCallId: "stream-1", delta: '{"b":2}' }),
      ev(5, { type: "TOOL_CALL_ARGS", toolCallId: "stream-1", delta: "}" }),
    ]);
    const streamedTool = streamed.items[0];
    expect(streamedTool?.kind).toBe("tool");
    if (streamedTool?.kind === "tool") {
      expect(streamedTool.args).toBe('{"a":1,"nested":{"b":2}}');
      expect(JSON.parse(streamedTool.args)).toEqual({ a: 1, nested: { b: 2 } });
    }
  });

  it("projects CUSTOM permission.denied into a timeline notice and log entry even when the run completes", () => {
    const log = applyEvents("t", emptyLog, [
      ev(1, { type: "RUN_STARTED", threadId: "t", runId: "r" }),
      ev(2, { type: "TOOL_CALL_START", toolCallId: "c1", toolCallName: "Edit" }),
      ev(3, {
        type: "CUSTOM",
        name: "permission.denied",
        value: { toolCallId: "c1", reason: "Refused by N1: changing account, device or sign-in state" },
      }),
      ev(4, { type: "TEXT_MESSAGE_START", messageId: "a1", role: "assistant" }),
      ev(5, { type: "TEXT_MESSAGE_CONTENT", messageId: "a1", delta: "I skipped that action." }),
      ev(6, { type: "TEXT_MESSAGE_END", messageId: "a1" }),
      ev(7, { type: "RUN_FINISHED", threadId: "t", runId: "r", outcome: { type: "success" } }),
    ]);
    expect(log.items.filter((item) => item.kind === "notice")).toEqual([
      {
        key: "notice:3",
        seq: 3,
        ts: "2026-10-31T10:00:00Z",
        runId: "r",
        kind: "notice",
        tone: "neutral",
        text: "Permission denied: Refused by N1: changing account, device or sign-in state",
        code: "permission.denied",
      },
    ]);
    expect(log.timeline).toContainEqual({
      seq: 3,
      ts: "2026-10-31T10:00:00Z",
      label: "Permission denied",
      detail: "Refused by N1: changing account, device or sign-in state",
      tone: "attention",
      call: "tool:r:c1",
    });
  });
});

describe("background.task.* and tool.heartbeat", () => {
  it("projects background.task.started -> progress -> ended (finished) while preserving start metadata", () => {
    const log = applyEvents("t", emptyLog, [
      ev(1, { type: "RUN_STARTED", threadId: "t", runId: "r" }),
      ev(2, {
        type: "CUSTOM",
        name: "background.task.started",
        value: {
          taskId: "bg-1",
          toolCallId: "tc-1",
          kind: "shell",
          command: "cargo test -p orbyn-core crew::",
          tool: "Bash",
          cwd: "/workspace/repo",
          startedAt: "2026-10-31T10:00:01Z",
          stoppable: true,
        },
      }),
      ev(3, {
        type: "CUSTOM",
        name: "background.task.progress",
        value: {
          taskId: "bg-1",
          outputTail: "running 12 tests\ntest crew::ok ... ok",
          elapsedSecs: 14,
          logPath: "/tmp/bg-1.log",
        },
      }),
      ev(4, {
        type: "CUSTOM",
        name: "background.task.ended",
        value: {
          taskId: "bg-1",
          state: "finished",
          exitCode: 0,
          endedAt: "2026-10-31T10:00:25Z",
        },
      }),
    ]);

    expect(log.backgroundTasks["bg-1"]).toEqual({
      taskId: "bg-1",
      toolCallId: "tc-1",
      kind: "shell",
      command: "cargo test -p orbyn-core crew::",
      tool: "Bash",
      cwd: "/workspace/repo",
      startedAt: "2026-10-31T10:00:01Z",
      endedAt: "2026-10-31T10:00:25Z",
      state: "finished",
      exitCode: 0,
      outputTail: "running 12 tests\ntest crew::ok ... ok",
      logPath: "/tmp/bg-1.log",
      stoppable: true,
      elapsedSecs: 14,
    });
    expect(log.items.filter((item) => item.kind === "notice")).toContainEqual({
      key: "notice:4",
      seq: 4,
      ts: "2026-10-31T10:00:00Z",
      runId: "r",
      kind: "notice",
      tone: "neutral",
      text: "cargo test -p orbyn-core crew:: finished",
      code: "background.task.finished",
    });
    expect(log.timeline).toContainEqual({
      seq: 4,
      ts: "2026-10-31T10:00:00Z",
      label: "Background task finished",
      detail: "cargo test -p orbyn-core crew:: (exit 0)",
      tone: "neutral",
    });
  });

  it("surfaces an orphan-killed background task as a failed notice and error timeline entry", () => {
    const log = applyEvents("t", emptyLog, [
      ev(1, { type: "RUN_STARTED", threadId: "t", runId: "r" }),
      ev(2, {
        type: "CUSTOM",
        name: "background.task.started",
        value: {
          taskId: "bg-orphan",
          kind: "shell",
          command: "gh pr checks 3258 --watch",
          cwd: "/workspace/repo",
          startedAt: "2026-10-31T10:00:01Z",
          stoppable: true,
        },
      }),
      ev(3, {
        type: "CUSTOM",
        name: "background.task.ended",
        value: {
          taskId: "bg-orphan",
          state: "failed",
          reason: "Terminated without result",
          outputTail: "waiting for checks...",
          endedAt: "2026-10-31T10:00:31Z",
        },
      }),
    ]);

    expect(log.backgroundTasks["bg-orphan"]).toMatchObject({
      taskId: "bg-orphan",
      state: "failed",
      reason: "Terminated without result",
      outputTail: "waiting for checks...",
      command: "gh pr checks 3258 --watch",
      cwd: "/workspace/repo",
    });
    expect(log.items.filter((item) => item.kind === "notice")).toContainEqual({
      key: "notice:3",
      seq: 3,
      ts: "2026-10-31T10:00:00Z",
      runId: "r",
      kind: "notice",
      tone: "error",
      text: "gh pr checks 3258 --watch failed: Terminated without result",
      code: "background.task.failed",
    });
    expect(log.timeline).toContainEqual({
      seq: 3,
      ts: "2026-10-31T10:00:00Z",
      label: "Background task failed",
      detail: "gh pr checks 3258 --watch — Terminated without result",
      tone: "error",
    });
  });

  it("tracks tool.heartbeat while tools are in flight and clears it on 0 or RUN_FINISHED", () => {
    const running = applyEvents("t", emptyLog, [
      ev(1, { type: "RUN_STARTED", threadId: "t", runId: "r" }),
      ev(2, {
        type: "CUSTOM",
        name: "tool.heartbeat",
        value: { in_flight: 1, elapsed_secs: 125, tools: ["Bash"] },
      }),
    ]);
    expect(running.toolHeartbeat).toEqual({
      inFlight: 1,
      elapsedSecs: 125,
      tools: ["Bash"],
      at: "2026-10-31T10:00:00Z",
    });

    const cleared = applyEvents("t", running, [
      ev(3, { type: "RUN_FINISHED", threadId: "t", runId: "r", outcome: { type: "success" } }),
    ]);
    expect(cleared.toolHeartbeat).toBeNull();
  });
});
