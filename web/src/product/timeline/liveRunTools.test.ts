// @vitest-environment node
import { expect, it } from "vitest";
import { liveRunTools, type ActiveRun } from "./liveRunTools";
import { emptyLog } from "./projection";
import type { ToolItem } from "./types";

const active: NonNullable<ActiveRun> = {
  id: "current", thread_id: "thread", state: "running", error: null,
  started_at: "2026-12-13T11:00:00Z", ended_at: null,
};
const read: ToolItem = {
  kind: "tool", name: "Read", runId: "current", seq: 3, ts: active.started_at,
  key: "read", callId: "reused", args: "{}", output: "", exitCode: null, done: false, result: null,
};

it("scopes live indicators to the same active run even when engines reuse tool IDs", () => {
  const old = { ...read, key: "old", seq: 1, runId: "previous" };
  const unknown = { ...read, key: "unknown", seq: 2, runId: null };
  const log = { ...emptyLog, items: [old, unknown, read] };
  expect(liveRunTools(log, active, "thread")).toEqual([read]);
  expect(liveRunTools(log, active, "other")).toEqual([]);
  expect(liveRunTools(log, null, "thread")).toEqual([]);
  expect(liveRunTools(log, { ...active, id: "next" }, "thread")).toEqual([]);
  expect(log.items).toEqual([old, unknown, read]);
});

it("an ended span overrides the workspace's older active-run snapshot", () => {
  const log = { ...emptyLog, items: [read], runs: {
    current: { startedAt: active.started_at, endedAt: "2026-12-13T11:01:00Z", outcome: "failed" as const },
  } };
  expect(liveRunTools(log, active, "thread")).toEqual([]);
});
