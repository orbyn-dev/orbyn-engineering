import { describe, expect, it } from "vitest";
import type { AgUiEvent, WireThreadEvent } from "../../../api/types";
import { applyEvents, emptyLog } from "../projection";
import { LayeredSeqSet } from "./projectionState";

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

describe("incremental streaming delta fast-path (#3442)", () => {
  it("streams text deltas incrementally without cloning unchanged sub-structures and preserves seq deduping", () => {
    let log = applyEvents("t", emptyLog, [
      ev(1, { type: "RUN_STARTED", threadId: "t", runId: "r" }),
      start(2),
    ]);
    const initialTimeline = log.timeline;
    const initialRuns = log.runs;
    const initialBackgroundTasks = log.backgroundTasks;
    const initialSent = log.sent;

    // Stream 80 monotonic single-chunk deltas (also exercises LayeredSeqSet flattening past depth 64).
    for (let i = 0; i < 80; i += 1) {
      const prev = log;
      const nextSeq = 3 + i;
      log = applyEvents("t", log, [text(nextSeq, `${i},`)]);
      expect(log).not.toBe(prev);
      expect(log.items).not.toBe(prev.items);
      // Prior snapshot remains strictly immutable.
      expect(prev.seen.has(nextSeq)).toBe(false);
      expect(prev.events.at(-1)?.seq).toBe(prev.lastSeq);
      // Unchanged sub-structures keep referential identity across text deltas.
      expect(log.timeline).toBe(initialTimeline);
      expect(log.runs).toBe(initialRuns);
      expect(log.backgroundTasks).toBe(initialBackgroundTasks);
      expect(log.sent).toBe(initialSent);
    }

    const expectedPrefix = Array.from({ length: 80 }, (_, i) => `${i},`).join("");
    expect(log.items).toHaveLength(1);
    expect(log.items[0]).toMatchObject({ kind: "message", text: expectedPrefix, done: false });
    expect(log.lastSeq).toBe(82);
    expect(log.seen.size).toBe(82);
    expect(Array.from(log.seen)).toHaveLength(82);
    expect(log.seen instanceof LayeredSeqSet ? log.seen.depth : 0).toBeLessThanOrEqual(64);

    // Replayed seqs are dropped and return the exact same log reference.
    expect(applyEvents("t", log, [text(10, "dup"), text(82, "dup")])).toBe(log);

    // Duplicate seqs within an incoming batch are deduped.
    const withDupInBatch = applyEvents("t", log, [text(83, "A"), text(83, "IGNORED"), text(84, "B")]);
    expect(withDupInBatch.items[0]).toMatchObject({ text: `${expectedPrefix}AB` });
    expect(withDupInBatch.lastSeq).toBe(84);

    // Late out-of-order seq behind head still rebuilds accurately without losing streamed deltas.
    const withGap = applyEvents("t", withDupInBatch, [text(86, "D")]);
    const filled = applyEvents("t", withGap, [text(85, "C"), text(86, "IGNORED")]);
    expect(filled.items[0]).toMatchObject({ text: `${expectedPrefix}ABCD` });
    expect(filled.lastSeq).toBe(86);
  });

  it("keeps earlier snapshots and shallow spreads strictly immutable across branching", () => {
    const base = applyEvents("t", emptyLog, [start(1), text(2, "base:")]);
    const shallowCopy = { ...base };

    const branchA = applyEvents("t", base, [text(3, "A")]);
    const branchB = applyEvents("t", base, [text(3, "B")]);
    const branchC = applyEvents("t", shallowCopy, [text(3, "C")]);

    // Base snapshot and its shallow spread were never mutated.
    expect(base.events).toHaveLength(2);
    expect(base.events.at(-1)?.seq).toBe(base.lastSeq);
    expect(base.seen.has(3)).toBe(false);
    expect(base.seen.size).toBe(2);
    expect(base.items[0]).toMatchObject({ text: "base:" });

    expect(shallowCopy.events).toHaveLength(2);
    expect(shallowCopy.seen.has(3)).toBe(false);

    // Every branch is completely isolated.
    expect(branchA.items[0]).toMatchObject({ text: "base:A" });
    expect(branchB.items[0]).toMatchObject({ text: "base:B" });
    expect(branchC.items[0]).toMatchObject({ text: "base:C" });
    expect(branchA.events).toHaveLength(3);
    expect(branchB.events).toHaveLength(3);
    expect(branchC.events).toHaveLength(3);
    expect(branchA.seen.has(3)).toBe(true);
    expect(branchB.seen.has(3)).toBe(true);
    expect(branchC.seen.has(3)).toBe(true);
  });
});
