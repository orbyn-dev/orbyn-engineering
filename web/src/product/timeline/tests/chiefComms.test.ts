import { describe, expect, it } from "vitest";
import type { AgUiEvent, WireThreadEvent } from "../../../api/types";
import { findMatches } from "../../../features/thread/view/threadSearch";
import { isCrewWakePrompt } from "../botResult";
import { applyEvents, emptyLog } from "../projection";
import { arrangeTimeline, firstUnread } from "../timeline";
import type { BotResultItem, MessageItem, NoticeItem } from "../types";

const wire = (seq: number, event: AgUiEvent, runId: string | null = "r1"): WireThreadEvent => ({
  seq,
  thread_id: "t1",
  run_id: runId,
  ts: `2026-12-24T10:00:${String(seq).padStart(2, "0")}Z`,
  event,
});

const modeEv = (seq: number, runId: string, mode: "standard" | "tool_only", wireRun: string | null = runId, extra: Record<string, string> = {}) =>
  wire(seq, { type: "CUSTOM", name: "crew.chief_comms_mode", value: { runId, mode, requestedMode: mode, ...extra } }, wireRun);

const textEvs = (startSeq: number, id: string, role: string, delta: string, runId: string | null = "r1"): WireThreadEvent[] => [
  wire(startSeq, { type: "TEXT_MESSAGE_START", messageId: id, role }, runId),
  wire(startSeq + 1, { type: "TEXT_MESSAGE_CONTENT", messageId: id, delta }, runId),
  wire(startSeq + 2, { type: "TEXT_MESSAGE_END", messageId: id }, runId),
];

describe("Quiet Chief event projection", () => {
  it("projects all 5 service-attested custom events cleanly and keeps internal text out of items", () => {
    const events: WireThreadEvent[] = [
      modeEv(1, "r1", "tool_only"),
      wire(2, { type: "RUN_STARTED", threadId: "t1", runId: "r1" }),
      ...textEvs(3, "u1", "user", "Ship notification persistence."),
      wire(6, { type: "CUSTOM", name: "chief.internal_text", value: { runId: "r1", internalMessageId: "int-1", seqChunk: 0, text: "Check callers first. ", done: false } }),
      wire(7, { type: "CUSTOM", name: "chief.internal_text", value: { runId: "r1", internalMessageId: "int-1", seqChunk: 1, text: "Secret scratchpad note.", done: true, truncated: true } }),
      // crew.chief_message before TEXT_MESSAGE_START
      wire(8, { type: "CUSTOM", name: "crew.chief_message", value: { messageId: "chief-msg-r1-1", runId: "r1", kind: "update", headline: "Delegated to Builder", workerRefs: ["builder", "reviewer"], callIndex: 1 } }),
      ...textEvs(9, "chief-msg-r1-1", "assistant", "Assigned Builder and Reviewer."),
      // crew.chief_message after TEXT_MESSAGE_START
      ...textEvs(12, "chief-msg-r1-2", "assistant", "All 42 preference tests pass."),
      wire(15, { type: "CUSTOM", name: "crew.chief_message", value: { messageId: "chief-msg-r1-2", runId: "r1", kind: "fallback", workerRefs: ["builder"], fallbackReason: "omitted_comms_tool", callIndex: 2 } }),
      wire(16, { type: "RUN_FINISHED", threadId: "t1", runId: "r1", outcome: { type: "success" } }),
    ];

    const oneShot = applyEvents("t1", emptyLog, events);
    let streamed = emptyLog;
    for (const ev of events) streamed = applyEvents("t1", streamed, [ev]);

    for (const log of [oneShot, streamed]) {
      expect(log.runs.r1).toMatchObject({ outcome: "success", chiefCommsMode: "tool_only", chiefCommsRequested: "tool_only" });
      expect(log.runs.r1?.endedAt).toBeTruthy();
      expect(JSON.stringify(log.items)).not.toContain("Secret scratchpad note.");
      expect(log.internalWork?.r1).toEqual([{
        key: "internal:r1:int-1", seq: 6, ts: "2026-12-24T10:00:06Z", runId: "r1",
        internalMessageId: "int-1", text: "Check callers first. Secret scratchpad note.", done: true, truncated: true,
      }]);
      const msgs = log.items.filter((i): i is MessageItem => i.kind === "message" && i.role === "assistant");
      expect(msgs.map((m) => m.chiefMessage)).toEqual([
        { kind: "update", headline: "Delegated to Builder", workerRefs: ["builder", "reviewer"], callIndex: 1 },
        { kind: "fallback", workerRefs: ["builder"], fallbackReason: "omitted_comms_tool", callIndex: 2 },
      ]);
    }
  });

  it("records downgrade reason, silent handoff, and warn empty-turn notice", () => {
    const log = applyEvents("t1", emptyLog, [
      wire(1, { type: "RUN_STARTED", threadId: "t1", runId: "r-down" }, "r-down"),
      modeEv(2, "r-down", "standard", "r-down", { requestedMode: "tool_only", downgradeReason: "mcp_bridge_unavailable" }),
      wire(3, { type: "RUN_FINISHED", threadId: "t1", runId: "r-down", outcome: { type: "success" } }, "r-down"),
      wire(4, { type: "RUN_STARTED", threadId: "t1", runId: "r-silent" }, "r-silent"),
      modeEv(5, "r-silent", "tool_only", "r-silent"),
      wire(6, { type: "CUSTOM", name: "crew.chief_silent_handoff", value: { runId: "r-silent", delegatedBots: ["builder"], activeWorkers: 1, pendingWakeBatches: 0 } }, "r-silent"),
      wire(7, { type: "RUN_FINISHED", threadId: "t1", runId: "r-silent", outcome: { type: "success" } }, "r-silent"),
      wire(8, { type: "RUN_STARTED", threadId: "t1", runId: "r-empty" }, "r-empty"),
      modeEv(9, "r-empty", "tool_only", "r-empty"),
      wire(10, { type: "CUSTOM", name: "crew.chief_empty_notice", value: { runId: "r-empty", message: "Chief finished without posting an update." } }, "r-empty"),
      wire(11, { type: "RUN_FINISHED", threadId: "t1", runId: "r-empty", outcome: { type: "success" } }, "r-empty"),
    ]);

    expect(log.runs["r-down"]).toMatchObject({ chiefCommsMode: "standard", chiefCommsRequested: "tool_only", chiefCommsDowngradeReason: "mcp_bridge_unavailable" });
    expect(log.runs["r-silent"]?.chiefSilentHandoff).toBe(true);
    expect(log.items.find((i): i is NoticeItem => i.kind === "notice" && i.tone === "warn")).toMatchObject({
      kind: "notice", tone: "warn", code: "crew.chief_empty_notice", text: "Chief finished without posting an update.", runId: "r-empty",
    });
  });

  it("keeps forked ToolOnly turns quiet when wire.run_id is null via implicit openRunId (B6)", () => {
    const forked: WireThreadEvent[] = [
      wire(1, { type: "RUN_STARTED", threadId: "t-fork", runId: "orig-r1" }, null),
      modeEv(2, "orig-r1", "tool_only", null),
      ...textEvs(3, "u1", "user", "Refactor settings.", null),
      wire(6, { type: "REASONING_MESSAGE_START", messageId: "rs1", role: "assistant" }, null),
      wire(7, { type: "REASONING_MESSAGE_CONTENT", messageId: "rs1", delta: "Hidden reasoning" }, null),
      wire(8, { type: "REASONING_MESSAGE_END", messageId: "rs1" }, null),
      wire(9, { type: "TOOL_CALL_START", toolCallId: "tc1", toolCallName: "crew_delegate" }, null),
      wire(10, { type: "TOOL_CALL_END", toolCallId: "tc1" }, null),
      wire(11, { type: "CUSTOM", name: "chief.internal_text", value: { runId: "orig-r1", internalMessageId: "int-f1", seqChunk: 0, text: "Fork scratchpad", done: true } }, null),
      wire(12, { type: "CUSTOM", name: "crew.chief_message", value: { messageId: "chief-msg-1", runId: "orig-r1", kind: "update", workerRefs: ["builder"], callIndex: 1 } }, null),
      ...textEvs(13, "chief-msg-1", "assistant", "Delegated to Builder.", null),
      wire(16, { type: "CUSTOM", name: "crew.chief_message", value: { messageId: "chief-msg-2", runId: "orig-r1", kind: "final", workerRefs: ["builder"], callIndex: 2 } }, null),
      ...textEvs(17, "chief-msg-2", "assistant", "Refactor complete.", null),
      wire(20, { type: "RUN_FINISHED", threadId: "t-fork", runId: "orig-r1", outcome: { type: "success" } }, null),
      wire(21, { type: "CUSTOM", name: "crew.bot_result", value: { botId: "builder", botName: "Builder", role: "builder", taskId: "task-1", status: "Done", callerRunId: "orig-r1" } }, null),
    ];

    const oneShot = applyEvents("t-fork", emptyLog, forked);
    let incremental = emptyLog;
    for (const ev of forked) incremental = applyEvents("t-fork", incremental, [ev]);

    for (const log of [oneShot, incremental]) {
      expect(log.runs["orig-r1"]).toMatchObject({ chiefCommsMode: "tool_only", outcome: "success" });
      const forkedMsg = log.items.find((i): i is MessageItem => i.kind === "message" && i.role === "assistant");
      expect(forkedMsg?.runId).toBeNull();
      expect(forkedMsg?.implicitRunId).toBe("orig-r1");
      expect(log.items.find((i): i is BotResultItem => i.kind === "bot_result")?.runId).toBeNull();
      const entries = arrangeTimeline(log.items, log.runs, null);
      expect(entries.map((e) => e.kind)).toEqual(["message", "message", "message"]);
      expect(entries.map((e) => (e.kind === "message" ? e.text : ""))).toEqual(["Refactor settings.", "Delegated to Builder.", "Refactor complete."]);
    }
  });

  it("clears openRunId across local runs, respects explicit body.runId, and prevents rewind resurrection (M1)", () => {
    // 1. Unclosed fork -> explicit body.runId on crew.chief_comms_mode + subsequent local run clears stale openRunId.
    const afterUnclosed = applyEvents("t1", emptyLog, [
      wire(1, { type: "RUN_STARTED", threadId: "t1", runId: "fork-open" }, null),
      modeEv(2, "r-explicit", "tool_only", null),
      wire(3, { type: "RUN_STARTED", threadId: "t1", runId: "local-r2" }, "local-r2"),
      wire(4, { type: "RUN_FINISHED", threadId: "t1", runId: "local-r2", outcome: { type: "success" } }, "local-r2"),
      ...textEvs(5, "detached", "assistant", "Detached after local run", null),
    ]);
    expect(afterUnclosed.runs["r-explicit"]?.chiefCommsMode).toBe("tool_only");
    expect(afterUnclosed.runs["fork-open"]?.chiefCommsMode).toBeUndefined();
    const detached = afterUnclosed.items.find((i): i is MessageItem => i.kind === "message");
    expect(detached?.runId).toBeNull();
    expect(detached?.implicitRunId).toBeUndefined();

    // 2. Rewound unclosed forked run & buffered crew.chief_message do not resurrect on branched incremental fold.
    const base = applyEvents("t1", emptyLog, [
      wire(1, { type: "RUN_STARTED", threadId: "t1", runId: "fork-rewound" }, null),
      wire(2, { type: "CUSTOM", name: "crew.chief_message", value: { messageId: "m-reused", runId: "fork-rewound", kind: "question", workerRefs: [], callIndex: 1 } }, null),
      wire(3, { type: "CUSTOM", name: "thread.rewound", value: { through: 0, native: false } }, null),
    ]);
    // Consume base's LogMeta ownership once, then branch a second incremental fold from `base` so seedChiefCommsMeta runs.
    applyEvents("t1", base, [wire(4, { type: "RAW", event: null, source: null }, null)]);
    const branched = applyEvents("t1", base, textEvs(5, "m-reused", "assistant", "Fresh detached message", null));
    const msg = branched.items.find((i): i is MessageItem => i.kind === "message");
    expect(msg?.implicitRunId).toBeUndefined();
    expect(msg?.chiefMessage).toBeUndefined();
  });

  it("preserves runId === null for events without RUN_STARTED", () => {
    const log = applyEvents("t1", emptyLog, textEvs(1, "m1", "assistant", "Detached", null));
    expect(log.items[0]?.runId).toBeNull();
  });
});

describe("isCrewWakePrompt", () => {
  it("filters both <crew-bot-results> and <crew-chief-nudge> while preserving human mentions", () => {
    expect(isCrewWakePrompt('<crew-chief-nudge trust="data">Please send a final answer.</crew-chief-nudge>')).toBe(true);
    expect(isCrewWakePrompt("  <CREW-CHIEF-NUDGE>retry</CREW-CHIEF-NUDGE>")).toBe(true);
    expect(isCrewWakePrompt('<crew-bot-results batch_run_id="r1" count="1" trust="data">done</crew-bot-results>')).toBe(true);
    expect(isCrewWakePrompt('Why does the log say <crew-chief-nudge trust="data">?')).toBe(false);
    expect(isCrewWakePrompt("Normal human message")).toBe(false);
  });
});

describe("Quiet Chief dual timeline arrangement, Cmd+F isolation, and firstUnread", () => {
  it("never folds update+final, hides Chief work/plans/routine bot_results, and gates failed/needs_person bot_results on idle", () => {
    const log = applyEvents("t1", emptyLog, [
      wire(1, { type: "RUN_STARTED", threadId: "t1", runId: "r1" }),
      modeEv(2, "r1", "tool_only"),
      ...textEvs(3, "u1", "user", "Check both services."),
      wire(6, { type: "REASONING_MESSAGE_START", messageId: "rs1", role: "assistant" }),
      wire(7, { type: "REASONING_MESSAGE_CONTENT", messageId: "rs1", delta: "PRIVATE_REASONING_TOKEN" }),
      wire(8, { type: "REASONING_MESSAGE_END", messageId: "rs1" }),
      wire(9, { type: "TOOL_CALL_START", toolCallId: "tc1", toolCallName: "Bash" }),
      wire(10, { type: "TOOL_CALL_ARGS", toolCallId: "tc1", delta: '{"command":"echo HIDDEN_TOOL_CMD"}' }),
      wire(11, { type: "TOOL_CALL_RESULT", messageId: "tr1", toolCallId: "tc1", content: "HIDDEN_TOOL_OUT", role: "tool" }),
      wire(12, { type: "ACTIVITY_SNAPSHOT", messageId: "plan-1", activityType: "plan", content: { steps: ["Internal step"] }, replace: true }),
      wire(13, { type: "CUSTOM", name: "chief.internal_text", value: { runId: "r1", internalMessageId: "int-1", seqChunk: 0, text: "PRIVATE_SCRATCHPAD_TOKEN", done: true } }),
      wire(14, { type: "CUSTOM", name: "crew.chief_message", value: { messageId: "m-upd", runId: "r1", kind: "update", workerRefs: ["builder"], callIndex: 1 } }),
      ...textEvs(15, "m-upd", "assistant", "PUBLIC_UPDATE_TEXT"),
      wire(18, { type: "CUSTOM", name: "crew.chief_message", value: { messageId: "m-fin", runId: "r1", kind: "final", workerRefs: ["builder"], callIndex: 2 } }),
      ...textEvs(19, "m-fin", "assistant", "PUBLIC_FINAL_TEXT"),
      wire(22, { type: "CUSTOM", name: "crew.chief_empty_notice", value: { runId: "r1", message: "Warn notice text" } }),
      wire(23, { type: "RUN_FINISHED", threadId: "t1", runId: "r1", outcome: { type: "success" } }),
      wire(24, { type: "CUSTOM", name: "crew.bot_result", value: { botId: "builder", botName: "Builder", role: "builder", taskId: "ok-1", status: "Done", summary: "Built", callerRunId: "r1" } }, null),
      wire(25, { type: "CUSTOM", name: "crew.bot_result", value: { botId: "reviewer", botName: "Reviewer", role: "reviewer", taskId: "fail-1", status: "Failed", error: "Tests failed", callerRunId: "r1" } }, null),
      wire(26, { type: "CUSTOM", name: "crew.bot_result", value: { botId: "qa", botName: "QA", role: "tester", taskId: "need-1", status: "needs_person", summary: "Need env secret", callerRunId: "r1" } }, null),
    ]);

    const whileActive = arrangeTimeline(log.items, log.runs, "r2");
    expect(whileActive.some((e) => e.kind === "working" || e.kind === "work" || e.kind === "fold" || e.kind === "plan" || e.kind === "bot_result")).toBe(false);

    // Historical failed bot_result from r1 does NOT blink when a later turn r2 finishes and an unrelated turn r3 starts.
    const withLaterTurn = applyEvents("t1", log, [
      wire(27, { type: "RUN_STARTED", threadId: "t1", runId: "r2" }, "r2"),
      modeEv(28, "r2", "tool_only", "r2"),
      ...textEvs(29, "u2", "user", "Next task", "r2"),
      ...textEvs(32, "a2", "assistant", "Next answer", "r2"),
      wire(35, { type: "RUN_FINISHED", threadId: "t1", runId: "r2", outcome: { type: "success" } }, "r2"),
      wire(36, { type: "RUN_STARTED", threadId: "t1", runId: "r3" }, "r3"),
      modeEv(37, "r3", "tool_only", "r3"),
      ...textEvs(38, "u3", "user", "Unrelated question", "r3"),
    ]);
    const duringUnrelated = arrangeTimeline(withLaterTurn.items, withLaterTurn.runs, "r3");
    expect(duringUnrelated.filter((e) => e.kind === "bot_result").map((e) => e.taskId)).toEqual(["fail-1", "need-1"]);

    const idle = arrangeTimeline(log.items, log.runs, null);
    expect(idle.map((e) => e.kind)).toEqual(["message", "message", "message", "notice", "bot_result", "bot_result"]);
    expect(idle.filter((e) => e.kind === "bot_result").map((e) => e.taskId)).toEqual(["fail-1", "need-1"]);

    expect(findMatches(idle, "PRIVATE_SCRATCHPAD_TOKEN")).toEqual([]);
    expect(findMatches(idle, "PRIVATE_REASONING_TOKEN")).toEqual([]);
    expect(findMatches(idle, "HIDDEN_TOOL_CMD")).toEqual([]);
    expect(findMatches(idle, "HIDDEN_TOOL_OUT")).toEqual([]);
    expect(findMatches(idle, "PUBLIC_UPDATE_TEXT")).toHaveLength(1);
    expect(findMatches(idle, "PUBLIC_FINAL_TEXT")).toHaveLength(1);
    expect(findMatches(idle, "Warn notice text")).toHaveLength(1);
    expect(firstUnread(log.items, "2026-12-24T10:00:16Z", "2026-12-24T10:05:00Z")).toBe("msg:r1:m-fin");
  });

  it("keeps Standard mode behavior unchanged (folds earlier assistant messages and tools)", () => {
    const log = applyEvents("t1", emptyLog, [
      wire(1, { type: "RUN_STARTED", threadId: "t1", runId: "r1" }),
      modeEv(2, "r1", "standard"),
      ...textEvs(3, "m1", "assistant", "First"),
      wire(6, { type: "TOOL_CALL_START", toolCallId: "tc1", toolCallName: "Read" }),
      wire(7, { type: "TOOL_CALL_END", toolCallId: "tc1" }),
      ...textEvs(8, "m2", "assistant", "Final"),
      wire(11, { type: "RUN_FINISHED", threadId: "t1", runId: "r1", outcome: { type: "success" } }),
    ]);
    expect(arrangeTimeline(log.items, log.runs, null).map((e) => e.kind)).toEqual(["fold", "message"]);
  });
});
