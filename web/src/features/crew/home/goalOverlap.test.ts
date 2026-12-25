// @vitest-environment node
import { describe, expect, it } from "vitest";
import { parallelInvoiceGoal } from "../../../../mock/crewGoal";
import type { CrewGoal } from "../../../generated/CrewGoal";
import { formatOverlapDuration, summarizeGoalParallelism } from "./goalOverlap";

function baseGoal(overrides: Partial<CrewGoal> = {}): CrewGoal {
  return {
    id: "goal-test",
    baseline_head: "a".repeat(40),
    checks: ["pytest"],
    state: "completed",
    created_at: "2026-12-13T09:40:00.000Z",
    updated_at: "2026-12-13T09:43:30.000Z",
    plan: {
      objective: "Update client and server",
      acceptance: "All tests pass",
      delivery: "patch",
      steps: [
        { id: "1", kind: "work", title: "Update server", depends_on: [] },
        { id: "2", kind: "work", title: "Update client", depends_on: [] },
        { id: "3", kind: "check", title: "Run test suite", depends_on: ["1", "2"] },
        { id: "4", kind: "review", title: "Review diff", depends_on: ["1", "2"] },
      ],
    },
    attempts: [],
    ...overrides,
  };
}

describe("summarizeGoalParallelism", () => {
  it("computes 28.6s historical writer overlap from the recorded independent-1 fixture and keeps superseded Attempt 1", () => {
    const goal = parallelInvoiceGoal();
    const result = summarizeGoalParallelism(goal);

    expect(result.mode).toBe("parallel");
    expect(result.badge).toBeNull();
    expect(result.distinctWriters).toBe(2);
    expect(result.reviewerCount).toBe(1);
    expect(result.qaCount).toBe(1);
    expect(result.overlapMs).toBe(28594);
    expect(result.incompleteTiming).toBe(false);
    expect(result.totalWriterAttempts).toBe(3);

    const step1 = result.attemptGroups.find((g) => g.stepId === "1");
    expect(step1?.primary).toMatchObject({
      attemptNumber: 2,
      shortSha: "be63ec",
      state: "succeeded",
      stateLabel: "Passed",
      superseded: false,
    });
    expect(step1?.prior).toHaveLength(1);
    expect(step1?.prior[0]).toMatchObject({
      attemptNumber: 1,
      shortSha: "84949c",
      state: "superseded",
      stateLabel: "Superseded",
      superseded: true,
    });

    const step2 = result.attemptGroups.find((g) => g.stepId === "2");
    expect(step2?.primary).toMatchObject({
      attemptNumber: 1,
      shortSha: "05e2cf",
      state: "succeeded",
      stateLabel: "Passed",
    });
    expect(step2?.prior).toHaveLength(0);

    expect(result.verification).toEqual([
      expect.objectContaining({ stepId: "3", roleLabel: "QA", stateLabel: "Passed", attemptCount: 2, supersededCount: 1 }),
      expect.objectContaining({ stepId: "4", roleLabel: "Reviewer", stateLabel: "Passed", attemptCount: 2, supersededCount: 1 }),
    ]);
  });

  it("reports 1 Builder with 0 overlap on the recorded coupled-1 fixture even though QA and Reviewer overlapped across 3 rounds", () => {
    const coupled = baseGoal({
      id: "goal-coupled-1",
      plan: {
        objective: "Coupled client refactor",
        acceptance: "All tests pass",
        delivery: "patch",
        steps: [
          { id: "1", kind: "work", title: "Update client", depends_on: [] },
          { id: "2", kind: "check", title: "Run tests", depends_on: ["1"] },
          { id: "3", kind: "review", title: "Review diff", depends_on: ["1"] },
        ],
      },
      attempts: [
        {
          task_id: "w1", step_id: "1", bot_id: "builder-1", bot_name: "Builder", state: "succeeded",
          queued_at: "2026-12-13T09:40:10.508823+00:00",
          started_at: "2026-12-13T09:40:11.604188+00:00",
          ended_at: "2026-12-13T09:40:43.000375+00:00",
          writer_head: "d500cf1bebf073a596745adb80aad4d28f4568c2",
          reason: "Update client logic.",
        },
        {
          task_id: "r1", step_id: "3", bot_id: "reviewer", bot_name: "Reviewer", state: "failed",
          queued_at: "2026-12-13T09:41:03.875601+00:00",
          started_at: "2026-12-13T09:41:04.453049+00:00",
          ended_at: "2026-12-13T09:41:33.187677+00:00",
          reason: "Round 1 review.",
        },
        {
          task_id: "t1", step_id: "2", bot_id: "tester", bot_name: "QA", state: "failed",
          queued_at: "2026-12-13T09:41:03.884133+00:00",
          started_at: "2026-12-13T09:41:05.151910+00:00",
          ended_at: "2026-12-13T09:41:37.572867+00:00",
          reason: "Round 1 check.",
        },
        {
          task_id: "r2", step_id: "3", bot_id: "reviewer", bot_name: "Reviewer", state: "failed",
          queued_at: "2026-12-13T09:41:50.696056+00:00",
          started_at: "2026-12-13T09:41:51.456724+00:00",
          ended_at: "2026-12-13T09:42:01.537075+00:00",
          reason: "Round 2 review.",
        },
        {
          task_id: "t2", step_id: "2", bot_id: "tester", bot_name: "QA", state: "failed",
          queued_at: "2026-12-13T09:41:50.702511+00:00",
          started_at: "2026-12-13T09:41:52.060795+00:00",
          ended_at: "2026-12-13T09:42:01.960232+00:00",
          reason: "Round 2 check.",
        },
        {
          task_id: "t3", step_id: "2", bot_id: "tester", bot_name: "QA", state: "succeeded",
          queued_at: "2026-12-13T09:42:15.177754+00:00",
          started_at: "2026-12-13T09:42:15.735227+00:00",
          ended_at: "2026-12-13T09:42:29.081834+00:00",
          reason: "Round 3 check.",
        },
        {
          task_id: "r3", step_id: "3", bot_id: "reviewer", bot_name: "Reviewer", state: "succeeded",
          queued_at: "2026-12-13T09:42:15.185582+00:00",
          started_at: "2026-12-13T09:42:16.327475+00:00",
          ended_at: "2026-12-13T09:42:34.881455+00:00",
          reason: "Round 3 review.",
        },
      ],
    });

    const result = summarizeGoalParallelism(coupled);
    expect(result.mode).toBe("single");
    expect(result.headline).toBe("1 Builder");
    expect(result.badge).toBeNull();
    expect(result.distinctWriters).toBe(1);
    expect(result.reviewerCount).toBe(1);
    expect(result.qaCount).toBe(1);
    expect(result.overlapMs).toBe(0);
  });

  it("classifies non-overlapping multi-writer runs as Serial with No overlap badge", () => {
    const serial = baseGoal({
      attempts: [
        {
          task_id: "w1", step_id: "1", bot_id: "builder-1", bot_name: "Builder 1", state: "succeeded",
          queued_at: "2026-12-13T09:40:00.000Z",
          started_at: "2026-12-13T09:40:10.000Z",
          ended_at: "2026-12-13T09:40:30.000Z",
          reason: "First writer.",
        },
        {
          task_id: "w2", step_id: "2", bot_id: "builder-2", bot_name: "Builder 2", state: "succeeded",
          queued_at: "2026-12-13T09:40:05.000Z",
          started_at: "2026-12-13T09:40:35.000Z",
          ended_at: "2026-12-13T09:40:55.000Z",
          reason: "Second writer.",
        },
      ],
    });

    const result = summarizeGoalParallelism(serial);
    expect(result.mode).toBe("serial");
    expect(result.headline).toBe("2 Builders · Serial");
    expect(result.badge).toBe("No overlap");
    expect(result.overlapMs).toBe(0);
  });

  it("classifies stopped or interrupted goals as Pending reconciliation with Interrupted badge", () => {
    const interrupted = baseGoal({
      state: "stopped",
      attempts: [
        {
          task_id: "w1", step_id: "1", bot_id: "builder-1", bot_name: "Builder 1", state: "interrupted",
          queued_at: "2026-12-13T09:40:00.000Z",
          started_at: "2026-12-13T09:40:10.000Z",
          reason: "Interrupted mid-run.",
        },
      ],
    });

    const result = summarizeGoalParallelism(interrupted);
    expect(result.mode).toBe("interrupted");
    expect(result.headline).toBe("Pending reconciliation");
    expect(result.badge).toBe("Interrupted");
    expect(result.badgeTone).toBe("warn");
    expect(result.detail).toBe("Awaiting persisted evidence before reconciliation.");
    expect(result.overlapMs).toBeNull();
  });

  it("omits timing when multi-writer timestamps are incomplete and never invents 0.0s or NaN", () => {
    const missing = baseGoal({
      attempts: [
        {
          task_id: "w1", step_id: "1", bot_id: "builder-1", bot_name: "Builder 1", state: "succeeded",
          queued_at: "2026-12-13T09:40:00.000Z",
          started_at: "2026-12-13T09:40:10.000Z",
          ended_at: "2026-12-13T09:40:30.000Z",
          reason: "Complete timestamps.",
        },
        {
          task_id: "w2", step_id: "2", bot_id: "builder-2", bot_name: "Builder 2", state: "succeeded",
          queued_at: "2026-12-13T09:40:00.000Z",
          started_at: "2026-12-13T09:40:15.000Z",
          ended_at: null,
          reason: "Missing ended_at.",
        },
      ],
    });

    const result = summarizeGoalParallelism(missing);
    expect(result.mode).toBe("timing_omitted");
    expect(result.headline).toBe("2 Builders");
    expect(result.badge).toBe("Timing omitted");
    expect(result.incompleteTiming).toBe(true);
    expect(result.overlapMs).toBeNull();
    expect(result.headline).not.toContain("0.0");
    expect(result.headline).not.toContain("NaN");
  });

  it("treats same-bot overlapping intervals and touching intervals [a, b] + [b, c] as 0 overlap", () => {
    const sameBot = baseGoal({
      attempts: [
        {
          task_id: "w1", step_id: "1", bot_id: "builder-1", bot_name: "Builder 1", state: "succeeded",
          queued_at: "2026-12-13T09:40:00.000Z",
          started_at: "2026-12-13T09:40:10.000Z",
          ended_at: "2026-12-13T09:40:40.000Z",
          reason: "Step 1.",
        },
        {
          task_id: "w2", step_id: "2", bot_id: "builder-1", bot_name: "Builder 1", state: "succeeded",
          queued_at: "2026-12-13T09:40:00.000Z",
          started_at: "2026-12-13T09:40:20.000Z",
          ended_at: "2026-12-13T09:40:50.000Z",
          reason: "Step 2 by same bot.",
        },
      ],
    });
    expect(summarizeGoalParallelism(sameBot)).toMatchObject({
      mode: "single",
      distinctWriters: 1,
      overlapMs: 0,
    });

    const touching = baseGoal({
      attempts: [
        {
          task_id: "w1", step_id: "1", bot_id: "builder-1", bot_name: "Builder 1", state: "succeeded",
          queued_at: "2026-12-13T09:40:00.000Z",
          started_at: "2026-12-13T09:40:10.000Z",
          ended_at: "2026-12-13T09:40:30.000Z",
          reason: "Ends at 30s.",
        },
        {
          task_id: "w2", step_id: "2", bot_id: "builder-2", bot_name: "Builder 2", state: "succeeded",
          queued_at: "2026-12-13T09:40:00.000Z",
          started_at: "2026-12-13T09:40:30.000Z",
          ended_at: "2026-12-13T09:40:50.000Z",
          reason: "Starts at 30s.",
        },
      ],
    });
    expect(summarizeGoalParallelism(touching)).toMatchObject({
      mode: "serial",
      headline: "2 Builders · Serial",
      badge: "No overlap",
      overlapMs: 0,
    });
  });

  it("strictly excludes queued_at from overlap calculation", () => {
    // Builder 2 was queued while Builder 1 was running, but did not start until after Builder 1 finished.
    const queueOnlyOverlap = baseGoal({
      attempts: [
        {
          task_id: "w1", step_id: "1", bot_id: "builder-1", bot_name: "Builder 1", state: "succeeded",
          queued_at: "2026-12-13T09:40:00.000Z",
          started_at: "2026-12-13T09:40:05.000Z",
          ended_at: "2026-12-13T09:40:25.000Z",
          reason: "First.",
        },
        {
          task_id: "w2", step_id: "2", bot_id: "builder-2", bot_name: "Builder 2", state: "succeeded",
          queued_at: "2026-12-13T09:40:06.000Z",
          started_at: "2026-12-13T09:40:26.000Z",
          ended_at: "2026-12-13T09:40:46.000Z",
          reason: "Queued during w1, started after w1 ended.",
        },
      ],
    });

    const result = summarizeGoalParallelism(queueOnlyOverlap);
    expect(result.mode).toBe("serial");
    expect(result.overlapMs).toBe(0);
    expect(result.badge).toBe("No overlap");
  });

  it("does not classify a completed or recovered goal as interrupted when a prior interrupted attempt was retried", () => {
    const completedSingle = baseGoal({
      state: "completed",
      attempts: [
        {
          task_id: "w1-1", step_id: "1", bot_id: "builder-1", bot_name: "Builder 1", state: "interrupted",
          queued_at: "2026-12-13T09:40:00.000Z",
          started_at: "2026-12-13T09:40:05.000Z",
          ended_at: "2026-12-13T09:40:10.000Z",
          reason: "Interrupted before retry.",
        },
        {
          task_id: "w1-2", step_id: "1", bot_id: "builder-1", bot_name: "Builder 1", state: "succeeded",
          queued_at: "2026-12-13T09:40:12.000Z",
          started_at: "2026-12-13T09:40:15.000Z",
          ended_at: "2026-12-13T09:40:30.000Z",
          reason: "Retried and succeeded.",
        },
      ],
    });
    expect(summarizeGoalParallelism(completedSingle)).toMatchObject({
      mode: "single",
      headline: "1 Builder",
    });

    const activeRecovered = baseGoal({
      state: "active",
      attempts: [
        {
          task_id: "w1-1", step_id: "1", bot_id: "builder-1", bot_name: "Builder 1", state: "interrupted",
          queued_at: "2026-12-13T09:40:00.000Z",
          started_at: "2026-12-13T09:40:05.000Z",
          ended_at: "2026-12-13T09:40:10.000Z",
          reason: "Interrupted before retry.",
        },
        {
          task_id: "w1-2", step_id: "1", bot_id: "builder-1", bot_name: "Builder 1", state: "succeeded",
          queued_at: "2026-12-13T09:40:12.000Z",
          started_at: "2026-12-13T09:40:15.000Z",
          ended_at: "2026-12-13T09:40:35.000Z",
          reason: "Retried and succeeded.",
        },
        {
          task_id: "w2-1", step_id: "2", bot_id: "builder-2", bot_name: "Builder 2", state: "succeeded",
          queued_at: "2026-12-13T09:40:12.000Z",
          started_at: "2026-12-13T09:40:20.000Z",
          ended_at: "2026-12-13T09:40:40.000Z",
          reason: "Parallel step.",
        },
      ],
    });
    expect(summarizeGoalParallelism(activeRecovered)).toMatchObject({
      mode: "parallel",
      overlapMs: 15_000,
    });
  });

  it("ignores unstarted interrupted or pre-launch failed writer attempts instead of omitting parallel timing", () => {
    const withUnstartedInterrupted = baseGoal({
      state: "completed",
      attempts: [
        {
          task_id: "w1-0", step_id: "1", bot_id: "builder-1", bot_name: "Builder 1", state: "interrupted",
          queued_at: "2026-12-13T09:40:00.000Z",
          started_at: null,
          ended_at: null,
          reason: "Interrupted before launch.",
        },
        {
          task_id: "w2-0", step_id: "2", bot_id: "builder-2", bot_name: "Builder 2", state: "failed",
          queued_at: "2026-12-13T09:40:00.000Z",
          started_at: null,
          ended_at: null,
          reason: "Pre-launch failure.",
        },
        {
          task_id: "w1-1", step_id: "1", bot_id: "builder-1", bot_name: "Builder 1", state: "succeeded",
          queued_at: "2026-12-13T09:40:05.000Z",
          started_at: "2026-12-13T09:40:10.000Z",
          ended_at: "2026-12-13T09:40:30.000Z",
          reason: "Succeeded.",
        },
        {
          task_id: "w2-1", step_id: "2", bot_id: "builder-2", bot_name: "Builder 2", state: "succeeded",
          queued_at: "2026-12-13T09:40:05.000Z",
          started_at: "2026-12-13T09:40:15.000Z",
          ended_at: "2026-12-13T09:40:35.000Z",
          reason: "Succeeded.",
        },
      ],
    });

    const result = summarizeGoalParallelism(withUnstartedInterrupted);
    expect(result.mode).toBe("parallel");
    expect(result.incompleteTiming).toBe(false);
    expect(result.overlapMs).toBe(15_000);
  });

  it.each(["failed", "interrupted"])("does not count a different Builder that %s before launch", (state) => {
    const goal = baseGoal({
      attempts: [
        {
          task_id: "w1", step_id: "1", bot_id: "builder-1", bot_name: "Builder 1", state,
          queued_at: "2026-12-13T09:40:00Z", superseded_at: "2026-12-13T09:40:05Z", reason: "Never launched.",
        },
        {
          task_id: "w2", step_id: "1", bot_id: "builder-2", bot_name: "Builder 2", state: "succeeded",
          queued_at: "2026-12-13T09:40:05Z", started_at: "2026-12-13T09:40:10Z", ended_at: "2026-12-13T09:40:30Z",
          reason: "Completed on retry.",
        },
      ],
    });

    const result = summarizeGoalParallelism(goal);
    expect(result).toMatchObject({ mode: "single", distinctWriters: 1, totalWriterAttempts: 2 });
    expect(result.attemptGroups[0]?.prior[0]?.taskId).toBe("w1");
  });

  it("keeps an interruption before launch pending without crediting any Builder", () => {
    const goal = baseGoal({
      state: "active",
      attempts: [{
        task_id: "w1", step_id: "1", bot_id: "builder-1", bot_name: "Builder 1", state: "interrupted",
        queued_at: "2026-12-13T09:40:00Z", reason: "Interrupted before launch.",
      }],
    });
    expect(summarizeGoalParallelism(goal)).toMatchObject({ mode: "interrupted", distinctWriters: 0, overlapMs: null });
  });

  it("uses nowMs for live running writers when a goal is paused", () => {
    const paused = baseGoal({
      state: "paused",
      attempts: [
        {
          task_id: "w1", step_id: "1", bot_id: "builder-1", bot_name: "Builder 1", state: "running",
          queued_at: "2026-12-13T09:40:00.000Z",
          started_at: "2026-12-13T09:40:10.000Z",
          ended_at: null,
          reason: "Still running while paused.",
        },
        {
          task_id: "w2", step_id: "2", bot_id: "builder-2", bot_name: "Builder 2", state: "running",
          queued_at: "2026-12-13T09:40:00.000Z",
          started_at: "2026-12-13T09:40:15.000Z",
          ended_at: null,
          reason: "Still running while paused.",
        },
      ],
    });

    const nowMs = Date.parse("2026-12-13T09:40:25.000Z");
    const result = summarizeGoalParallelism(paused, nowMs);
    expect(result.mode).toBe("parallel");
    expect(result.incompleteTiming).toBe(false);
    expect(result.overlapMs).toBe(10_000);
    expect(result.activeExecutingCount).toBe(2);
    expect(summarizeGoalParallelism({ ...paused, state: "completed" }, nowMs)).toMatchObject({
      activeExecutingCount: 0, mode: "timing_omitted", overlapMs: null, stateCounts: { executing: 0 },
    });
    paused.attempts[1]!.started_at = null;
    expect(summarizeGoalParallelism(paused, nowMs)).toMatchObject({
      activeExecutingCount: 1, mode: "timing_omitted", overlapMs: null, stateCounts: { executing: 1 },
    });
    expect(result.headline).toBe("Up to 2 writers at once");
  });

  it("treats a zero-duration [t, t] interval as valid 0 overlap rather than Timing omitted", () => {
    const zeroDuration = baseGoal({
      attempts: [
        {
          task_id: "w1", step_id: "1", bot_id: "builder-1", bot_name: "Builder 1", state: "succeeded",
          queued_at: "2026-12-13T09:40:00.000Z",
          started_at: "2026-12-13T09:40:10.000Z",
          ended_at: "2026-12-13T09:40:10.000Z",
          reason: "Instantaneous step.",
        },
        {
          task_id: "w2", step_id: "2", bot_id: "builder-2", bot_name: "Builder 2", state: "succeeded",
          queued_at: "2026-12-13T09:40:00.000Z",
          started_at: "2026-12-13T09:40:10.000Z",
          ended_at: "2026-12-13T09:40:20.000Z",
          reason: "Second step.",
        },
      ],
    });

    const result = summarizeGoalParallelism(zeroDuration);
    expect(result.mode).toBe("serial");
    expect(result.incompleteTiming).toBe(false);
    expect(result.overlapMs).toBe(0);
    expect(result.badge).toBe("No overlap");
  });

  it("formats sub-50ms overlap as '< 0.1 seconds' and rolls 59_950ms over to '1 minute'", () => {
    expect(formatOverlapDuration(25)).toBe("< 0.1 seconds");
    expect(formatOverlapDuration(59_950)).toBe("1 minute");
    expect(formatOverlapDuration(90_000)).toBe("1m 30s");

    const tinyOverlap = baseGoal({
      attempts: [
        {
          task_id: "w1", step_id: "1", bot_id: "builder-1", bot_name: "Builder 1", state: "succeeded",
          queued_at: "2026-12-13T09:40:00.000Z",
          started_at: "2026-12-13T09:40:10.000Z",
          ended_at: "2026-12-13T09:40:20.025Z",
          reason: "First.",
        },
        {
          task_id: "w2", step_id: "2", bot_id: "builder-2", bot_name: "Builder 2", state: "succeeded",
          queued_at: "2026-12-13T09:40:00.000Z",
          started_at: "2026-12-13T09:40:20.000Z",
          ended_at: "2026-12-13T09:40:30.000Z",
          reason: "Second.",
        },
      ],
    });
    const result = summarizeGoalParallelism(tinyOverlap);
    expect(result.mode).toBe("parallel");
    expect(result.overlapMs).toBe(25);
    expect(result.headline).toBe("Up to 2 writers at once");
    expect(formatOverlapDuration(result.overlapMs!)).toBe("< 0.1 seconds");
  });

  it("computes 3-way writer union without double-counting and excludes delivery attempts", () => {
    const threeWay = baseGoal({
      plan: {
        objective: "Three-way parallel work with delivery",
        acceptance: "All tests pass",
        delivery: "pr",
        steps: [
          { id: "1", kind: "work", title: "Step 1", depends_on: [] },
          { id: "2", kind: "work", title: "Step 2", depends_on: [] },
          { id: "3", kind: "work", title: "Step 3", depends_on: [] },
          { id: "4", kind: "delivery", title: "Open PR", depends_on: ["1", "2", "3"] },
        ],
      },
      attempts: [
        // Builder 1: [0s, 30s]
        {
          task_id: "w1", step_id: "1", bot_id: "builder-1", bot_name: "Builder 1", state: "succeeded",
          queued_at: "2026-12-13T09:40:00.000Z",
          started_at: "2026-12-13T09:40:00.000Z",
          ended_at: "2026-12-13T09:40:30.000Z",
          reason: "Step 1.",
        },
        // Builder 2: [10s, 40s] -> overlaps with B1 on [10s, 30s]
        {
          task_id: "w2", step_id: "2", bot_id: "builder-2", bot_name: "Builder 2", state: "succeeded",
          queued_at: "2026-12-13T09:40:00.000Z",
          started_at: "2026-12-13T09:40:10.000Z",
          ended_at: "2026-12-13T09:40:40.000Z",
          reason: "Step 2.",
        },
        // Builder 3: [15s, 25s] -> fully inside [10s, 30s], must not double-count
        {
          task_id: "w3", step_id: "3", bot_id: "builder-3", bot_name: "Builder 3", state: "succeeded",
          queued_at: "2026-12-13T09:40:00.000Z",
          started_at: "2026-12-13T09:40:15.000Z",
          ended_at: "2026-12-13T09:40:25.000Z",
          reason: "Step 3.",
        },
        // Delivery step overlapping with Builder 2 on [30s, 40s] must be excluded
        {
          task_id: "d1", step_id: "4", bot_id: "delivery-bot", bot_name: "Deliverer", state: "succeeded",
          queued_at: "2026-12-13T09:40:25.000Z",
          started_at: "2026-12-13T09:40:30.000Z",
          ended_at: "2026-12-13T09:40:45.000Z",
          reason: "Open PR.",
        },
      ],
    });

    const result = summarizeGoalParallelism(threeWay);
    expect(result.mode).toBe("parallel");
    expect(result.distinctWriters).toBe(3);
    expect(result.overlapMs).toBe(20_000);
    expect(result.headline).toBe("Up to 3 writers at once");
    expect(result.totalWriterAttempts).toBe(3);
    expect(result.verification).toHaveLength(0);
  });
});
