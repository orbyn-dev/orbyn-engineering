import { describe, expect, it } from "vitest";
import type { AgUiEvent, WireThreadEvent } from "../../../api/types";
import { readCounterexampleComparison, readCounterexampleFinding } from "../../../product/timeline/botResult";
import { applyEvents, emptyLog } from "../../../product/timeline/projection";
import { arrangeTimeline } from "../../../product/timeline/timeline";

const event = (seq: number, payload: AgUiEvent): WireThreadEvent => ({
  seq,
  thread_id: "t1",
  run_id: null,
  ts: "2026-12-16T01:00:00Z",
  event: payload,
});

const payload = {
  findingId: "f1",
  digest: "a".repeat(64),
  projectId: "p1",
  scenarioId: "s1",
  scenarioVersion: 2,
  runId: "r1",
  title: "Switching reviews keeps the detail",
  summary: "The detail header named #42 while the visible body belonged to #41.",
  violation: "bodyMismatch",
  confidence: "repeatable",
  reducedSteps: 2,
  ownerBotId: null,
  verifierBotId: null,
  messageId: "crew-counterexample-f1",
};

describe("crew.counterexample_finding projection", () => {
  it("reads a valid persisted finding and suppresses its fallback message", () => {
    const afterFinding = applyEvents("t1", emptyLog, [
      event(1, { type: "CUSTOM", name: "crew.counterexample_finding", value: payload }),
    ]);
    expect(afterFinding.items).toHaveLength(1);
    const item = afterFinding.items[0];
    if (item?.kind !== "counterexample_finding") throw new Error("missing finding item");
    expect(item.findingId).toBe("f1");
    expect(item.projectId).toBe("p1");
    expect(item.scenarioId).toBe("s1");
    expect(item.scenarioVersion).toBe(2);
    // The finding's own run id is kept apart from the thread run: ItemBase.runId stays the thread's.
    expect(item.runId).toBeNull();
    expect(item.counterexampleRunId).toBe("r1");
    expect(item.confidence).toBe("repeatable");
    expect(item.fallbackMessageId).toBe("crew-counterexample-f1");
    expect(afterFinding.timeline[0]?.tone).toBe("attention");
    const withFallback = applyEvents("t1", afterFinding, [
      event(2, { type: "TEXT_MESSAGE_START", messageId: "crew-counterexample-f1", role: "assistant" }),
      event(3, { type: "TEXT_MESSAGE_CONTENT", messageId: "crew-counterexample-f1", delta: "Fallback text" }),
      event(4, { type: "TEXT_MESSAGE_END", messageId: "crew-counterexample-f1" }),
    ]);
    expect(withFallback.items).toHaveLength(1);
    expect(withFallback.items.some((one) => one.kind === "message" && one.text.includes("Fallback text"))).toBe(false);
    // In a finished thread the card stays visible as its own row, never folded into a "Worked for" turn.
    const rows = arrangeTimeline(withFallback.items, withFallback.runs, null);
    expect(rows.map((row) => row.kind)).toEqual(["counterexample_finding"]);
  });

  it("ignores a malformed payload so the fallback message stands", () => {
    const ignored = readCounterexampleFinding({ findingId: "f1", title: "No project" }, { seq: 0, ts: "t", runId: null });
    expect(ignored).toBeNull();
    const badConfidence = readCounterexampleFinding(
      { ...payload, confidence: "certain" },
      { seq: 0, ts: "t", runId: null },
    );
    expect(badConfidence?.confidence).toBeNull();
    const after = applyEvents("t1", emptyLog, [
      event(1, { type: "CUSTOM", name: "crew.counterexample_finding", value: { findingId: "f1" } }),
      event(2, { type: "TEXT_MESSAGE_START", messageId: "m", role: "assistant" }),
      event(3, { type: "TEXT_MESSAGE_CONTENT", messageId: "m", delta: "Fallback text" }),
      event(4, { type: "TEXT_MESSAGE_END", messageId: "m" }),
    ]);
    expect(after.items.some((one) => one.kind === "message" && one.text.includes("Fallback text"))).toBe(true);
  });

  it("reads a valid comparison card and suppresses its fallback message", () => {
    const comparisonPayload = {
      comparisonId: "c1",
      digest: "a".repeat(64),
      projectId: "p1",
      scenarioId: "s1",
      scenarioVersion: 1,
      findingId: "f1",
      state: "awaitingDecision",
      title: "Switching reviews keeps the detail",
      question: "While #42 loads, should the previous review stay visible with its own label?",
      messageId: "crew-counterexample-comparison-c1",
    };
    const after = applyEvents("t1", emptyLog, [
      event(1, { type: "CUSTOM", name: "crew.counterexample_comparison", value: comparisonPayload }),
    ]);
    expect(after.items).toHaveLength(1);
    const item = after.items[0];
    if (item?.kind !== "counterexample_comparison") throw new Error("missing comparison item");
    expect(item.comparisonId).toBe("c1");
    expect(item.projectId).toBe("p1");
    expect(item.findingId).toBe("f1");
    expect(item.state).toBe("awaitingDecision");
    expect(item.question).toBe(comparisonPayload.question);
    expect(item.fallbackMessageId).toBe("crew-counterexample-comparison-c1");
    expect(after.timeline[0]?.tone).toBe("attention");
    const withFallback = applyEvents("t1", after, [
      event(2, { type: "TEXT_MESSAGE_START", messageId: "crew-counterexample-comparison-c1", role: "assistant" }),
      event(3, { type: "TEXT_MESSAGE_CONTENT", messageId: "crew-counterexample-comparison-c1", delta: "Fallback text" }),
      event(4, { type: "TEXT_MESSAGE_END", messageId: "crew-counterexample-comparison-c1" }),
    ]);
    expect(withFallback.items).toHaveLength(1);
    expect(withFallback.items.some((one) => one.kind === "message" && one.text.includes("Fallback text"))).toBe(false);
    // A comparison card also stays visible as its own row after the timeline is arranged.
    const rows = arrangeTimeline(withFallback.items, withFallback.runs, null);
    expect(rows.map((row) => row.kind)).toEqual(["counterexample_comparison"]);
    // A malformed payload is ignored so the plain fallback message stands.
    expect(readCounterexampleComparison({ comparisonId: "c1" }, { seq: 0, ts: "t", runId: null })).toBeNull();
    const malformed = applyEvents("t1", emptyLog, [
      event(1, { type: "CUSTOM", name: "crew.counterexample_comparison", value: { comparisonId: "c1" } }),
      event(2, { type: "TEXT_MESSAGE_START", messageId: "m", role: "assistant" }),
      event(3, { type: "TEXT_MESSAGE_CONTENT", messageId: "m", delta: "Fallback text" }),
      event(4, { type: "TEXT_MESSAGE_END", messageId: "m" }),
    ]);
    expect(malformed.items.some((one) => one.kind === "message" && one.text.includes("Fallback text"))).toBe(true);
  });
});
