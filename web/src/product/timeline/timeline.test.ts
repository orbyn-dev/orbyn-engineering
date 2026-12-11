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
