import { expect, it } from "vitest";
import { arrangeTimeline } from "../../../product/timeline/timeline";
import type { MessageItem } from "../../../product/timeline/types";
import { createTranscriptRows } from "./transcriptRows";

it("keeps selection indexes for text deltas and invalidates them for replaced history or run changes", () => {
  const build = createTranscriptRows();
  const runs = {};
  const prompt: MessageItem = { kind: "message", key: "q", runId: "run", seq: 1, ts: "a", role: "user", text: "Ask", done: true };
  const reply: MessageItem = { ...prompt, seq: 2, key: "a", role: "assistant", text: "Hi", done: false };
  const first = build([prompt, reply], runs, "run", false);
  const tail = { ...reply, text: "Hi again" };
  const streamed = build([prompt, tail], runs, "run", false);
  expect(streamed.indexes).toBe(first.indexes);
  expect(streamed.entries).toEqual(arrangeTimeline([prompt, tail], runs, "run"));
  expect(first.entries.at(-1)).toBe(reply);
  const replaced = build([{ ...prompt, key: "replacement" }, tail], runs, "run", true);
  expect(replaced.indexes.indexByKey.has("q")).toBe(false);
  expect(replaced.indexes.entryKeys).toEqual(["replacement", "a"]);
  const done = build([prompt, { ...tail, done: true }], runs, null, false);
  expect(done.entries).toEqual(arrangeTimeline(done.items, runs, null));
});

it("reopens 10,000 messages with the same immutable projection and resumes the live tail", () => {
  const items = Array.from({ length: 10_000 }, (_, i): MessageItem => ({
    kind: "message", key: String(i), seq: i, ts: "a", role: i % 2 ? "assistant" : "user",
    text: "Message " + i, runId: String(i >> 1), done: i !== 9999,
  }));
  const runs = {};
  const initial = createTranscriptRows()(items, runs, "4999", true);
  const reopen = createTranscriptRows();
  expect(reopen(items, runs, "4999", true)).toBe(initial);
  const next = items.slice();
  next[9999] = { ...items[9999]!, text: "Complete", done: true };
  const updated = reopen(next, runs, "4999", true);
  expect(updated.indexes).toBe(initial.indexes);
  expect(updated.entries.at(-1)).toBe(next[9999]);
  expect(createTranscriptRows()(next, runs, "4999", true)).toBe(updated);
  expect(createTranscriptRows()(next, runs, "4999", false)).not.toBe(updated);
  expect(createTranscriptRows()(items, {}, "4999", true)).not.toBe(initial);
  expect(createTranscriptRows()(next, runs, null, false).entries).toEqual(arrangeTimeline(next, runs, null));
});
