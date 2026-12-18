import { describe, expect, it } from "vitest";
import type { AgUiEvent, WireThreadEvent } from "../../../api/types";
import { applyEvents, emptyLog } from "../projection";
import { arrangeTimeline } from "../timeline";

const ev = (seq: number, event: AgUiEvent): WireThreadEvent => ({
  seq,
  thread_id: "t",
  run_id: "r",
  ts: "2026-10-31T10:00:00Z",
  event,
});

describe("engine.warning", () => {
  it("projects a visible notice and attention work-log entry and keeps it after the turn", () => {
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
    // Routine notices fold into the finished turn; a fallback warning stays readable.
    const finished = arrangeTimeline(log.items, log.runs, null);
    expect(finished.filter((entry) => entry.kind === "notice").map((entry) => entry.kind === "notice" ? entry.text : null)).toEqual([
      "retired-model is not available, so this turn runs on fallback-model.",
      "The engine reported a warning.",
    ]);
  });

  it("adds no notice or work-log entry when the warning is absent", () => {
    const log = applyEvents("t", emptyLog, [
      ev(1, { type: "RUN_STARTED", threadId: "t", runId: "r" }),
      ev(2, { type: "RUN_FINISHED", threadId: "t", runId: "r", outcome: { type: "success" } }),
    ]);
    expect(log.items.filter((item) => item.kind === "notice")).toEqual([]);
    expect(log.timeline.filter((entry) => entry.label === "Engine warning")).toEqual([]);
  });
});
