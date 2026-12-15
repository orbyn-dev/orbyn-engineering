// @vitest-environment node
import { expect, it } from "vitest";
import type { TimelineEntry } from "../../../product/timeline/types";
import { activityRows, filterActivity, summarizeActivity } from "./activityView";

const at = (seq: number, label: string, ts: string): TimelineEntry => ({ seq, ts, label, detail: null, tone: "neutral" });
const log = [
  at(1, "Run started", "2026-01-01T00:00:00Z"),
  at(2, "Tool: Read", "2026-01-01T00:00:01Z"),
  at(3, "Tool: command", "2026-01-01T00:00:10Z"),
  at(4, "Tool: file_change", "2026-01-01T00:01:17Z"),
  at(5, "Files changed", "2026-01-01T00:01:17Z"),
  at(6, "Run finished", "2026-01-01T00:02:00Z"),
];

const rows = (timeline: TimelineEntry[]) => activityRows({ timeline, events: [], items: [] });
const summary = (timeline: TimelineEntry[]) => summarizeActivity(rows(timeline));

it("counts calls and the time from the first call to the last", () => {
  expect(summary(log)).toEqual({ count: 3, span: "1m 16s" });
});
it("hides the time with fewer than two timestamps, and says nothing without calls", () => {
  expect(summary([log[0]!, log[1]!])).toEqual({ count: 1, span: null });
  expect(summary([log[0]!])).toEqual({ count: 0, span: null });
  expect(summary([at(1, "Tool: Read", "not a time"), at(2, "Tool: Read", "also not")])).toEqual({ count: 2, span: null });
});
it("filters to commands or edits and leaves All untouched", () => {
  expect(filterActivity(rows(log), "all")).toHaveLength(6);
  expect(filterActivity(rows(log), "commands").map((row) => row.entry.seq)).toEqual([3]);
  expect(filterActivity(rows(log), "edits").map((row) => row.entry.seq)).toEqual([4, 5]);
});

it("keeps a plan's prior snapshot even when a later update replaces the same item", () => {
  const updates = activityRows({
    items: [],
    timeline: [at(1, "Plan updated", ""), at(2, "Plan updated", "")],
    events: ["First", "Second"].map((title, index) => ({
      thread_id: "t", seq: index + 1, run_id: "r", ts: "",
      event: { type: "ACTIVITY_SNAPSHOT", activityType: "plan", messageId: "plan", replace: true, content: [{ title }] },
    })),
  });
  expect(updates.map((row) => row.steps?.[0]?.text)).toEqual(["First", "Second"]);
});

it("labels a four-hour span without counting a non-call and omits a span with a missing clock", () => {
  const calls = [at(1, "Tool: Read", "2026-12-13T09:00:00Z"), at(2, "Tool: Edit", "2026-12-13T13:31:00Z")];
  expect(summary([...calls, at(3, "Run finished", "2026-12-13T17:30:00Z")])).toEqual({ count: 2, span: "4h 31m" });
  expect(summary([...calls, at(3, "Tool: Edit", "")])).toEqual({ count: 3, span: null });
});
