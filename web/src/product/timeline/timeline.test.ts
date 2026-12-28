// @vitest-environment node
import { describe, expect, it } from "vitest";
import { arrangeTimeline } from "./timeline";
import type { ThreadItem } from "./types";

const at = (seconds: number) => `2026-12-11T10:00:${String(seconds).padStart(2, "0")}Z`;

describe("arrangeTimeline live working guard (#3222)", () => {
  const turnItems = (runId: string): ThreadItem[] => [
    { seq: 1, ts: at(0), runId, kind: "message", key: `${runId}:u`, role: "user", text: "Fix it", done: true },
    { seq: 2, ts: at(5), runId, kind: "tool", key: `${runId}:t`, callId: `${runId}:c`, name: "command", args: '{"command":"ls"}', output: "", result: null, done: false, exitCode: null },
  ];

  it("does not emit a ticking Working row when activeRunId is null even if span.endedAt is still null", () => {
    const entries = arrangeTimeline(
      turnItems("r1"),
      { r1: { startedAt: at(0), endedAt: null, outcome: null } },
      null,
    );
    expect(entries.some((entry) => entry.kind === "working")).toBe(false);
    expect(entries.map((entry) => entry.kind)).toEqual(["message", "fold"]);
    expect(entries[1]).toMatchObject({ kind: "fold", label: "1 tool call with no result reported · 5s" });
  });

  it("emits a Working row only for activeRunId and never for an older unfinished run span", () => {
    const items: ThreadItem[] = [
      ...turnItems("r1"),
      { seq: 3, ts: at(10), runId: "r2", kind: "message", key: "r2:u", role: "user", text: "Next", done: true },
      { seq: 4, ts: at(12), runId: "r2", kind: "tool", key: "r2:t", callId: "r2:c", name: "command", args: '{"command":"pwd"}', output: "", result: null, done: false, exitCode: null },
    ];
    const entries = arrangeTimeline(
      items,
      {
        r1: { startedAt: at(0), endedAt: null, outcome: null },
        r2: { startedAt: at(10), endedAt: null, outcome: null },
      },
      "r2",
    );
    const working = entries.filter((entry) => entry.kind === "working");
    expect(working).toHaveLength(1);
    expect(working[0]).toMatchObject({ kind: "working", key: "working:r2", since: at(10) });
  });
});

describe("provider checklist and elapsed row", () => {
  const plan = (seq: number): ThreadItem => ({
    kind: "plan", key: `plan:${seq}`, seq, ts: at(seq), runId: "r",
    steps: [{ status: "running", text: `Step ${seq}` }],
  });
  const answer: ThreadItem = { kind: "message", key: "answer", ts: at(15), seq: 15, runId: "r", role: "assistant", done: true, text: "Answer" };
  const runs = { r: { startedAt: at(0), endedAt: at(15), outcome: "success" as const } };

  it("selects the newest sequence despite replacement order and leaves older rows reachable", () => {
    const entries = arrangeTimeline([plan(6), plan(3), answer], runs, "r");
    expect(entries.map((entry) => entry.kind)).toEqual(["working", "plan", "fold", "message"]);
    expect(entries[1]).toMatchObject({ key: "plan:6", turnLive: true });
    expect(entries[2]).toMatchObject({ entries: [{ key: "plan:3" }] });
  });

  it("keeps the last checklist, unresolved failure and answer visible after a turn", () => {
    const failure: ThreadItem = { kind: "notice", key: "error", ts: at(8), seq: 8, runId: "r", code: "background.task.failed", tone: "error", text: "Failed" };
    const entries = arrangeTimeline([plan(3), plan(6), failure, answer], runs, null);
    expect(entries.map((entry) => entry.kind)).toEqual(["fold", "plan", "notice", "message"]);
    expect(entries[0]).toMatchObject({ label: "Worked for 15s", entries: [{ key: "plan:3" }] });
    expect(entries[1]).toMatchObject({ key: "plan:6", turnLive: false });
  });

  it("does not fabricate a tool fold for a plan-only turn", () => {
    const entries = arrangeTimeline([plan(2), answer], runs, null);
    expect(entries.map((entry) => entry.kind)).toEqual(["plan", "message"]);
    expect(entries[0]).toMatchObject({ elapsedLabel: "Worked for 15s", turnLive: false });
  });
});

it("keeps a plain model choice quiet while allowing a fallback without tool calls to be inspected", () => {
  const items: ThreadItem[] = [
    { seq: 1, ts: at(1), runId: "r", kind: "message", key: "u", role: "user", text: "Go", done: true },
    { seq: 2, ts: at(2), runId: "r", kind: "message", key: "a", role: "assistant", text: "Done", done: true },
  ];
  const span = { startedAt: at(1), endedAt: at(2), outcome: "success" as const };
  const route = { attempt: 1 as const, requested: { model: "Atlas" }, driver: { model: "Atlas" } };
  expect(arrangeTimeline(items, { r: { ...span, routing: [route] } }, null)).toEqual(items);
  const pending = { attempt: 2 as const, requested: {}, driver: {}, responsesSettings: true as const };
  expect(arrangeTimeline(items, { r: { ...span, routing: [pending] } }, null)).toEqual(items);
  const confirmed = { ...route, driver: { model: "east:Atlas" }, sent: { model: "Atlas", effort: "high" },
    reported: { model: "Atlas" } };
  expect(arrangeTimeline(items, { r: { ...span, routing: [confirmed] } }, null)).toEqual(items);
  const changed = { ...confirmed, requested: {}, driver: {}, reported: { effort: "medium" } };
  expect(arrangeTimeline(items, { r: { ...span, routing: [changed] } }, null)[1]).toMatchObject({
    kind: "fold", routing: [changed],
  });
  const fallback = { ...route, driver: { model: "Vega" }, fallback: "model_unavailable" as const };
  const rows = arrangeTimeline(items, { r: { ...span, routing: [fallback] } }, null);
  expect(rows.map(row => row.kind)).toEqual(["message", "fold", "message"]);
  expect(rows[1]).toMatchObject({ kind: "fold", routing: [fallback] });
});
