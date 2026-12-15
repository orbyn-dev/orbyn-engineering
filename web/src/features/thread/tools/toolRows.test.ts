// @vitest-environment node
import { describe, expect, it } from "vitest";
import { arrangeTimeline, groupWork, type TimelineEntry } from "../../../product/timeline/timeline";
import { summarizeWork } from "../../../product/timeline/toolTrace";
import type { ThreadItem, ToolItem } from "../../../product/timeline/types";
import { runLabel } from "./toolCalls";

const call = (n: number): ToolItem => ({ kind: "tool", key: `tool:${n}`, callId: `${n}`, seq: n,
  runId: "r", ts: "2026-11-04T00:00:00Z", name: "Read", args: JSON.stringify({ path: `file${n}` }),
  output: "", result: "ok", exitCode: 0, done: true });

describe("sentence tool row grouping", () => {
  it("keeps consecutive calls in one group, with no five-call cap and none lost or duplicated", () => {
    const calls = Array.from({ length: 12 }, (_, n) => call(n));
    const groups = groupWork(calls);
    expect(groups.map((group) => group.kind === "work" ? group.items.length : 0)).toEqual([12]);
    expect(groups.flatMap((group) => group.kind === "work" ? group.items : [])).toEqual(calls);
  });
  it("keeps a failed command in the middle of six commands inside one group that reads Ran 6 commands · 1 failed", () => {
    const calls = Array.from({ length: 6 }, (_, n) => n === 2 ? { ...call(n), exitCode: 1, result: "boom" } : call(n));
    const groups = groupWork(calls);
    expect(groups).toHaveLength(1);
    const group = groups[0];
    expect(group?.kind === "work" ? group.items : []).toEqual(calls);
    expect(summarizeWork(calls).summary).toBe("Read 5 files; 1 tool call failed");
  });
  it("closes a group at a standalone error notice and starts a new one after it", () => {
    const notice: ThreadItem = { kind: "notice", key: "n", seq: 99, runId: "r", ts: "", tone: "error", text: "Run failed", code: null };
    const groups = groupWork([call(0), call(1), call(2), notice, call(3), call(4), call(5), call(6), call(7), call(8)]);
    expect(groups.map((group) => group.kind === "work" ? group.items.length : group.kind)).toEqual([3, "notice", 6]);
  });
  it("closes a group at a neutral notice or an activity row, as at an error", () => {
    const base = { seq: 99, runId: "r", ts: "" };
    const breaks: ThreadItem[] = [
      { ...base, kind: "notice", key: "n", tone: "neutral", text: "Context compacted", code: null },
      { ...base, kind: "activity", key: "a", activityType: "context-compaction", content: null },
    ];
    for (const item of breaks) {
      const groups = groupWork([call(0), call(1), item, call(2)]);
      expect(groups.map((group) => group.kind === "work" ? group.items.length : group.kind)).toEqual([2, item.kind, 1]);
    }
  });
  it("keeps the newest whole groups within thirty live, with older whole groups recoverable", () => {
    const calls = Array.from({ length: 43 }, (_, n) => call(n));
    const note = (n: number): ThreadItem => ({ kind: "message", key: `m${n}`, seq: 100 + n, runId: "r", ts: "", role: "assistant", text: "next", done: true });
    const items = [...calls.slice(0, 20), note(0), ...calls.slice(20, 30), note(1), ...calls.slice(30)];
    const entries = arrangeTimeline(items, {}, "r");
    const shown = entries.flatMap((entry) => entry.kind === "work" ? entry.items : []);
    expect(shown).toEqual(calls.slice(20));
    const fold = entries.find((entry) => entry.kind === "fold");
    expect(fold?.kind === "fold" ? fold.label : "").toBe("Show 20 earlier activities");
    expect(fold?.kind === "fold" ? fold.entries.flatMap((entry) => entry.kind === "work" ? entry.items : []) : []).toEqual(calls.slice(0, 20));
  });
  it("keeps one running group of forty-three calls whole in the live view", () => {
    const calls = Array.from({ length: 43 }, (_, n) => call(n));
    const entries = arrangeTimeline(calls, {}, "r");
    expect(entries.filter((entry) => entry.kind === "fold")).toHaveLength(0);
    expect(entries.flatMap((entry) => entry.kind === "work" ? entry.items : [])).toEqual(calls);
  });
  it("retains recent group identities when the next call arrives", () => {
    const calls = Array.from({ length: 44 }, (_, n) => call(n));
    const keys = (n: number) => arrangeTimeline(calls.slice(0, n), {}, "r").filter((entry) => entry.kind === "work").map((entry) => entry.key);
    expect(keys(44)).toEqual(keys(43));
  });
  it("preserves order and boundaries around messages and pending approvals", () => {
    const message = { kind: "message" as const, key: "m", seq: 3, runId: "r", ts: "", role: "assistant", text: "Still checking", done: true };
    const approval: ThreadItem = { kind: "approval", key: "approval", seq: 4, runId: "r", ts: "", approval: {
      id: "a", thread_id: "t", run_id: "r", kind: "command", summary: "Approve", detail: null, state: "pending", decided_by: null, decided_at: null, via: null, created_at: "",
    } };
    const items = [message, call(0), { ...message, key: "m2" }, call(1), approval, ...Array.from({ length: 42 }, (_, n) => call(n + 2))];
    const entries = arrangeTimeline(items, {}, "r");
    expect(entries).toContainEqual(message);
    expect(entries).toContainEqual(approval);
    const flatten = (list: readonly TimelineEntry[]): string[] => list.flatMap((entry): string[] => entry.kind === "fold"
      ? flatten(entry.entries) : entry.kind === "work" ? entry.items.map((item) => item.key) : entry.kind === "working" ? [] : [entry.key]);
    expect(flatten(entries)).toEqual(items.map((item) => item.key));
  });
});

it.each<[Array<string | undefined>, string]>([
  [["invoices.csv", "invoices.csv", "invoices.csv"], "Read 1 file 3 times"],
  [["src/a.ts", "test/a.ts", "src/a.ts"], "Read 2 files"],
  [["src/a.ts", undefined], "2 read operations"],
])("counts reads consistently in the transcript and expanded trail for %j", (files, expected) => {
  const items = files.map((path, i) => ({ ...call(i), args: JSON.stringify({ path }) }));
  expect(summarizeWork(items).summary).toBe(expected);
  expect(runLabel({ key: "reads", kind: "read", items }, false).verb).toBe(expected);
});

it("keeps failed attempts separate from successful repeats", () => {
  const items = [call(1), { ...call(2), args: call(1).args, exitCode: 1 }];
  expect(summarizeWork(items).summary).toBe("Read 1 file; 1 tool call failed");
  expect(runLabel({ key: "reads", kind: "read", items }, false).verb).toBe("2 read operations");
});
