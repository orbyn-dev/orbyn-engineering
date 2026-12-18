import assert from "node:assert/strict";
import { test } from "node:test";
import { endRun, idleState, run, synth, user } from "./piHelpers.mjs";

// Pi covered-item derivation (R2): contexts are derived from branch entries before firstKeptEntryId.
// The count is exact for the branch snapshot; tokens are never derived. Missing firstKeptEntryId, an
// absent kept entry, or an aborted compaction yields no count, never a guess.

const branchOf = (...ids) => ids.map((id, at) => user(id, at === 0 ? null : ids[at - 1]));
const A_B = branchOf("a", "b");
const A_B_C_D = branchOf("a", "b", "c", "d");

/** Runs one automatic compaction inside a prompt; the second full get_entries read is the snapshot. */
async function compactRun({ openEntries, snapshot, result, afterSnapshot, aborted = false }) {
  let fullReads = 0;
  const ctx = await synth((frame, p) => {
    if (frame.type === "get_entries") {
      if (frame.since === undefined) {
        fullReads += 1;
        if (fullReads === 1) return p.ok(frame, { entries: openEntries, leafId: openEntries.at(-1)?.id ?? null });
        if (afterSnapshot) return afterSnapshot(frame, p);
        p.ok(frame, { entries: snapshot, leafId: snapshot.at(-1)?.id ?? null });
        setTimeout(() => {
          p.push({ type: "compaction_end", reason: "threshold", aborted, ...(aborted ? {} : { result }) });
          endRun(p);
        }, 5);
        return;
      }
      return p.ok(frame, { entries: [], leafId: openEntries.at(-1)?.id ?? null });
    }
    if (frame.type === "prompt") {
      p.ok(frame, { disposition: "started" });
      p.push({ type: "agent_start" });
      p.push({ type: "compaction_start", reason: "threshold" });
    }
  }, { entries: null, state: idleState() });
  return run({ h: ctx.h }, "go");
}

const endOf = (summary) => summary.deltas.find((u) => u.type === "compaction_end");

test("auto compaction derives coveredItems from the full-branch snapshot and leaves coveredTokens absent", async () => {
  const summary = await compactRun({
    openEntries: A_B,
    snapshot: A_B_C_D,
    result: { summary: "kept", firstKeptEntryId: "c", tokensBefore: 900, estimatedTokensAfter: 400 },
  });
  assert.equal(summary.done.ok, true, JSON.stringify(summary.done));
  const end = endOf(summary);
  assert.equal(end.result.firstKeptEntryId, "c");
  assert.equal(end.result.coveredItems, 2, "a and b precede the retained c (snapshot, not the stale log)");
  assert.equal(end.result.coveredItemsSource, "derived");
  assert.equal("coveredTokens" in end.result, false);
  assert.equal(end.result.tokensBefore, 900);
  assert.equal(end.result.estimatedTokensAfter, 400);
  assert.equal(end.result.summary, "kept");
});

test("falls back to the remembered branch when the snapshot arrives after compaction_end", async () => {
  const summary = await compactRun({
    openEntries: A_B,
    result: { summary: "kept", firstKeptEntryId: "b", tokensBefore: 500, estimatedTokensAfter: 200 },
    afterSnapshot: (frame, p) => {
      // compaction_end is read before the snapshot reply: the remembered branch [a, b] still pins b -> 1.
      p.push({ type: "compaction_end", reason: "threshold", aborted: false, result: { summary: "kept", firstKeptEntryId: "b", tokensBefore: 500, estimatedTokensAfter: 200 } });
      endRun(p);
      p.ok(frame, { entries: A_B_C_D, leafId: "d" });
    },
  });
  assert.equal(summary.done.ok, true, JSON.stringify(summary.done));
  const end = endOf(summary);
  assert.equal(end.result.coveredItems, 1);
  assert.equal(end.result.coveredItemsSource, "derived");
  assert.equal("coveredTokens" in end.result, false);
});

test("a missing firstKeptEntryId yields no count", async () => {
  const summary = await compactRun({
    openEntries: A_B,
    snapshot: A_B_C_D,
    result: { summary: "kept", tokensBefore: 500, estimatedTokensAfter: 200 },
  });
  assert.equal(summary.done.ok, true, JSON.stringify(summary.done));
  const end = endOf(summary);
  assert.equal(end.result.coveredItems, undefined);
  assert.equal(end.result.coveredItemsSource, "derived", "committed Pi rows still name the derivation source");
  assert.equal("coveredTokens" in end.result, false);
});

test("a kept entry that is not in the branch (or snapshot) yields no guessed count", async () => {
  const summary = await compactRun({
    openEntries: A_B,
    snapshot: A_B_C_D,
    result: { summary: "kept", firstKeptEntryId: "ghost", tokensBefore: 500, estimatedTokensAfter: 200 },
  });
  assert.equal(summary.done.ok, true, JSON.stringify(summary.done));
  const end = endOf(summary);
  assert.equal(end.result.coveredItems, undefined);
  assert.equal(end.result.coveredItemsSource, "derived");
  assert.equal("coveredTokens" in end.result, false);
});

test("an aborted compaction carries no count", async () => {
  const summary = await compactRun({ openEntries: A_B, snapshot: A_B_C_D, aborted: true });
  assert.equal(summary.done.ok, false);
  const end = endOf(summary);
  assert.equal("coveredItems" in end, false);
  assert.equal("coveredItemsSource" in end, false);
});