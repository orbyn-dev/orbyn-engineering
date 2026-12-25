import { describe, expect, it } from "vitest";
import type { MessageItem, PlanItem, ThreadItem } from "../../../../../product/timeline/types";
import { latestLivePlan } from "../livePlan";

const plan = (seq: number, steps: { text: string; status: string | null }[], runId = "r1"): PlanItem => ({
  kind: "plan", key: "plan:" + seq, seq, ts: "2026-12-19T10:00:00.000Z", runId, steps,
});
const message = (seq: number, role: string, runId = "r1"): MessageItem => ({
  kind: "message", key: "msg:" + seq, seq, ts: "2026-12-19T10:00:00.000Z", runId, role, text: "msg", done: true,
});

describe("latestLivePlan", () => {
  it("uses the latest provider snapshot in source order", () => {
    const items: ThreadItem[] = [
      plan(2, [{ text: "Old", status: "pending" }]),
      plan(3, [{ text: "Read", status: "completed" }, { text: "Write", status: "in_progress" }]),
    ];
    expect(latestLivePlan(items)).toEqual([
      { text: "Read", status: "completed" },
      { text: "Write", status: "in_progress" },
    ]);
  });

  it("keeps an unfinished plan across turns and clears a completed plan on the next turn", () => {
    const openPlan: ThreadItem[] = [
      plan(2, [{ text: "Read", status: "completed" }, { text: "Write", status: "pending" }]),
      message(5, "user", "r2"),
    ];
    expect(latestLivePlan(openPlan)).toHaveLength(2);
    const donePlan: ThreadItem[] = [
      plan(2, [{ text: "Read", status: "completed" }, { text: "Write", status: "completed" }]),
    ];
    expect(latestLivePlan(donePlan)).toHaveLength(2);
    expect(latestLivePlan([...donePlan, message(5, "user", "r2")])).toEqual([]);
    // A non-user message does not start a new turn.
    expect(latestLivePlan([...donePlan, { ...message(4, "assistant") }])).toHaveLength(2);
  });

  it("returns nothing for an empty or missing log", () => {
    expect(latestLivePlan(undefined)).toEqual([]);
    expect(latestLivePlan([])).toEqual([]);
    expect(latestLivePlan([plan(2, [])])).toEqual([]);
  });
});
