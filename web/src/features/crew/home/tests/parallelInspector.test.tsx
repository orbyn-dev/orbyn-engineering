import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Thread } from "../../../../api/types";
import type { CrewGoal } from "../../../../generated/CrewGoal";
import { useConnection } from "../../../../product/state/connection";
import { useWorkspace } from "../../../../product/state/workspace";
import * as channel from "../crewChannelApi";
import { CrewGoalRows } from "../CrewGoalRows";
import { CrewGoalActivity } from "../CrewGoalActivity";
import {
  PARALLEL_UNIT_LABELS,
  classifyParallelState,
  hasRecordedEvidence,
  summarizeGoalParallelism,
} from "../goalOverlap";

const thread: Thread = {
  id: "t-parallel",
  project_id: "p-app",
  title: "Parallel inspector",
  engine: "claude",
  model: "opus",
  cwd: "/r",
  worktree: null,
  skill_profile: null,
  scratch: false,
  active_run: null,
  last_run_state: null,
  created_at: "2026-12-13T10:39:00.000Z",
  updated_at: "2026-12-13T10:42:00.000Z",
  lifecycle: {
    pinned_at: null,
    archived_at: null,
    settled_at: null,
    snoozed_until: null,
    unread: false,
    auto_settle: null,
    position: 0,
    parent_thread_id: null,
    relation: null,
    permission_mode: "supervised",
  },
};

function sixStateGoal(): CrewGoal {
  return {
    id: "goal-4286",
    baseline_head: "a41c9e2".padEnd(40, "0"),
    checks: ["vitest"],
    state: "active",
    created_at: "2026-12-13T10:39:00.000Z",
    updated_at: "2026-12-13T10:42:00.000Z",
    summary: "Parallel run active with 2 executing workers and a blocked reviewer.",
    plan: {
      objective: "Update notification preferences in parallel",
      acceptance: "All checks pass with recorded evidence",
      delivery: "pr",
      steps: [
        { id: "u2", kind: "work", title: "Edit settings", depends_on: [] },
        { id: "u4", kind: "work", title: "Scan migration fixtures", depends_on: [] },
        { id: "u5", kind: "review", title: "Review settings diff", depends_on: ["u2"] },
        { id: "u6", kind: "work", title: "Update docs", depends_on: ["u5"] },
        { id: "u7", kind: "check", title: "Run lint fixture", depends_on: [] },
        { id: "u3", kind: "check", title: "Run QA suite", depends_on: [] },
        { id: "u8", kind: "check", title: "Run perf probe", depends_on: [] },
        { id: "u9", kind: "work", title: "Queued cleanup", depends_on: [] },
      ],
    },
    attempts: [
      {
        task_id: "att-u2-1",
        step_id: "u2",
        bot_id: "builder-1",
        bot_name: "Builder",
        state: "interrupted",
        queued_at: "2026-12-13T10:39:05.000Z",
        started_at: "2026-12-13T10:39:10.000Z",
        ended_at: "2026-12-13T10:39:30.000Z",
        reason: "Interrupted by host restart.",
      },
      {
        task_id: "att-u2-2",
        step_id: "u2",
        bot_id: "builder-1",
        bot_name: "Builder",
        state: "running",
        queued_at: "2026-12-13T10:39:40.000Z",
        started_at: "2026-12-13T10:39:46.000Z",
        ended_at: null,
        reason: "Editing src/settings.ts after restart recovery.",
      },
      {
        task_id: "att-u4-1",
        step_id: "u4",
        bot_id: "researcher-1",
        bot_name: "Researcher",
        state: "running",
        queued_at: "2026-12-13T10:40:00.000Z",
        started_at: "2026-12-13T10:40:18.000Z",
        ended_at: null,
        reason: "Scanning migration fixtures.",
      },
      {
        task_id: "att-u7-1",
        step_id: "u7",
        bot_id: "lint-1",
        bot_name: "Lint",
        state: "failed",
        queued_at: "2026-12-13T10:39:10.000Z",
        started_at: "2026-12-13T10:39:12.000Z",
        ended_at: "2026-12-13T10:39:25.000Z",
        reason: "Exit 1 · fixture schema mismatch.",
      },
      {
        task_id: "att-u3-1",
        step_id: "u3",
        bot_id: "qa-1",
        bot_name: "QA",
        state: "succeeded",
        queued_at: "2026-12-13T10:39:10.000Z",
        started_at: "2026-12-13T10:39:15.000Z",
        ended_at: "2026-12-13T10:39:45.000Z",
        reason: "3 checks passed.",
        evidence: "vitest: 3 passed, 0 failed @ a41c9e2",
      },
      {
        task_id: "att-u8-1",
        step_id: "u8",
        bot_id: "perf-1",
        bot_name: "Perf",
        state: "succeeded",
        queued_at: "2026-12-13T10:39:10.000Z",
        started_at: "2026-12-13T10:39:15.000Z",
        ended_at: "2026-12-13T10:39:40.000Z",
        reason: "Telemetry stream interrupted.",
        evidence: "",
      },
      {
        task_id: "att-u9-1",
        step_id: "u9",
        bot_id: "docs-1",
        bot_name: "Docs",
        state: "queued",
        queued_at: "2026-12-13T10:40:00.000Z",
        started_at: null,
        ended_at: null,
        reason: "Queued for worker slot.",
      },
    ],
  };
}

beforeEach(() => {
  useWorkspace.setState({ threads: { [thread.id]: thread } });
  useConnection.setState({ remote: false });
  vi.spyOn(channel, "subscribeThreadChannel").mockReturnValue(() => {});
});
afterEach(() => vi.restoreAllMocks());

describe("Parallel run inspector (#4286)", () => {
  it("does not claim a writer receipt verified the work before the dependent review", async () => {
    const goal = sixStateGoal();
    const writer = goal.attempts.find((a) => a.task_id === "att-u2-2")!;
    Object.assign(writer, { state: "succeeded", ended_at: goal.updated_at, evidence: "Patch saved" });
    vi.spyOn(channel, "getThreadBots").mockResolvedValue({ thread_id: thread.id, state: "dispatched", bots: [], goal });
    render(<CrewGoalActivity projectId="p-app" requested={thread.id} />);
    const task = await screen.findByRole("button", { name: /Edit settings/ });
    expect(task).not.toHaveTextContent("Verified");
    expect(task).toHaveTextContent("Complete");
    expect(summarizeGoalParallelism(goal).stateCounts.verified).toBe(1); // QA only
    const attempts = document.querySelector(".cg-disc")!;
    expect(attempts.querySelector('[data-evidence-state="complete"]')).toHaveTextContent("Complete");
    expect(attempts.querySelectorAll('[data-evidence-state="verified"]')).toHaveLength(1);
    expect(attempts.querySelector('[data-evidence-state="unknown"]')).toHaveTextContent("Unknown evidence");
    expect(screen.getByRole("region", { name: "Task evidence" })).not.toHaveTextContent("Verified");
  });

  it("separates completion from verification and never returns Verified when evidence is missing, empty, or unknown", () => {
    expect(hasRecordedEvidence(undefined)).toBe(false);
    expect(hasRecordedEvidence(null)).toBe(false);
    expect(hasRecordedEvidence("   ")).toBe(false);
    expect(hasRecordedEvidence("unknown")).toBe(false);
    expect(hasRecordedEvidence("none")).toBe(false);
    expect(hasRecordedEvidence("3 checks passed")).toBe(true);

    expect(classifyParallelState({ state: "queued", waitingOnCount: 0 })).toBe("queued");
    expect(classifyParallelState({ state: "running" })).toBe("executing");
    expect(classifyParallelState({ state: "queued", waitingOnCount: 1 })).toBe("waiting");
    expect(classifyParallelState({ state: "failed" })).toBe("failed");
    expect(classifyParallelState({ kind: "check", state: "succeeded", evidence: "3 checks passed" })).toBe("verified");
    expect(classifyParallelState({ state: "succeeded", evidence: null })).toBe("unknown");
    expect(classifyParallelState({ state: "succeeded", evidence: "" })).toBe("unknown");
    expect(classifyParallelState({ state: "succeeded", evidence: "Unknown" })).toBe("unknown");
    expect(classifyParallelState({ state: "succeeded", evidence: "ok", superseded: true })).toBe("unknown");

    expect(PARALLEL_UNIT_LABELS).toEqual({
      queued: "Queued",
      executing: "Executing",
      waiting: "Waiting",
      failed: "Failed",
      complete: "Complete",
      verified: "Verified",
      unknown: "Unknown evidence",
    });
  });

  it("computes actual overlap window timestamps, dependency chain, and recovery count while excluding queued time", () => {
    const goal = sixStateGoal();
    const nowMs = Date.parse("2026-12-13T10:42:00.000Z");
    const summary = summarizeGoalParallelism(goal, nowMs);

    expect(summary.mode).toBe("parallel");
    // Builder resumed at 10:39:46, Researcher started at 10:40:18 -> overlap is 10:40:18 to 10:42:00 = 102s (1m 42s).
    expect(summary.overlapMs).toBe(102_000);
    expect(summary.overlapWindow).toEqual({
      startIso: "2026-12-13T10:40:18.000Z",
      endIso: "2026-12-13T10:42:00.000Z",
      windowCount: 1,
    });
    expect(summary.activeExecutingCount).toBe(2);
    expect(summary.waitingCount).toBe(2);
    expect(summary.queuedCount).toBe(1);
    expect(summary.recoveredCount).toBe(0);
    expect(summary.stateCounts).toEqual({
      executing: 2,
      waiting: 2,
      queued: 1,
      failed: 1,
      complete: 0,
      verified: 1,
      unknown: 1,
    });
    expect(summary.dependencyChains).toEqual([
      [
        expect.objectContaining({ id: "u2", title: "Edit settings", state: "executing" }),
        expect.objectContaining({ id: "u5", title: "Review settings diff", state: "waiting" }),
        expect.objectContaining({ id: "u6", title: "Update docs", state: "waiting" }),
      ],
    ]);
  });

  it.each(["superseded", "replaced"])("does not extend a %s running attempt to now", (kind) => {
    const goal = sixStateGoal();
    const old = goal.attempts.find((a) => a.step_id === "u4")!;
    if (kind === "superseded") old.superseded_at = goal.updated_at;
    else goal.attempts.push({ ...old, task_id: "retry", state: "queued", started_at: null });
    const summary = summarizeGoalParallelism(goal, Date.parse(goal.updated_at));
    expect(summary).toMatchObject({ mode: "timing_omitted", overlapMs: null, overlapWindow: null, activeExecutingCount: 1 });
    const group = summary.attemptGroups.find((entry) => entry.stepId === old.step_id)!;
    const attempt = [group.primary, ...group.prior].find((entry) => entry.taskId === old.task_id)!;
    expect(attempt.parallelState).toBe("unknown");
    expect(attempt.stateLabel).not.toBe("Running");
  });

  it("separates total writers from peak overlap and excludes unstarted verifier claims", () => {
    const goal = sixStateGoal();
    goal.state = "completed";
    goal.plan.steps.push({ id: "5", kind: "work", title: "Cleanup", depends_on: [] });
    const time = (sec: number) => new Date(Date.parse(goal.created_at) + sec * 1000).toISOString();
    const claim = { queued_at: time(0), bot_name: "Bot", reason: "" };
    goal.attempts = [
      { ...claim, task_id: "a", bot_id: "a", step_id: "u2", state: "succeeded", started_at: time(0), ended_at: time(20) },
      { ...claim, task_id: "a2", bot_id: "a", step_id: "u2", state: "succeeded", started_at: time(10), ended_at: time(15) },
      { ...claim, task_id: "b", bot_id: "b", step_id: "u4", state: "succeeded", started_at: time(10), ended_at: time(20) },
      { ...claim, task_id: "c", bot_id: "c", step_id: "5", state: "succeeded", started_at: time(20), ended_at: time(30) },
      { ...claim, task_id: "qa", bot_id: "qa", step_id: "u7", state: "queued" },
      { ...claim, task_id: "rev", bot_id: "rev", step_id: "u5", state: "failed" },
    ];
    const summary = summarizeGoalParallelism(goal);
    expect(summary).toMatchObject({
      distinctWriters: 3, activeExecutingCount: 0, headline: "Up to 2 writers at once",
      overlapMs: 10_000, qaCount: 0, reviewerCount: 0,
    });
    expect(summary.verification).toHaveLength(2);
  });

  it("distinguishes two executing tasks owned by one bot", async () => {
    const goal = sixStateGoal();
    goal.attempts[2]!.bot_id = goal.attempts[1]!.bot_id;
    vi.spyOn(channel, "getThreadBots").mockResolvedValue({ thread_id: thread.id, state: "dispatched", bots: [], goal });
    render(<CrewGoalActivity projectId="p-app" requested={thread.id} />);
    expect(await screen.findByRole("status", { name: "Parallel run overlap and blocker summary" })).toHaveTextContent("1 bot executing");
    expect(screen.getByRole("group", { name: "Parallel run unit states" })).toHaveTextContent("2 tasks executing");
  });

  it("renders all 6 states, overlap summary strip, dependency chain, stop scope, recovery details, and keyboard navigation", async () => {
    const goal = sixStateGoal();
    vi.spyOn(channel, "getThreadBots").mockResolvedValue({
      thread_id: thread.id,
      state: "dispatched",
      bots: [],
      goal,
    });
    const user = userEvent.setup();
    render(<CrewGoalActivity projectId="p-app" requested={thread.id} />);

    const strip = await screen.findByRole("status", { name: "Parallel run overlap and blocker summary" });
    expect(strip).toHaveTextContent("2 executing in parallel");
    expect(strip).toHaveTextContent("2 waiting");
    expect(strip).toHaveTextContent("1 queued");
    expect(strip).toHaveTextContent(/Overlap/);

    // Each state appears once across the two strips.
    const stateStrip = screen.getByRole("group", { name: "Parallel run unit states" });
    expect(stateStrip).not.toHaveTextContent(/Queued|Executing|Waiting/);
    for (const label of ["Failed", "Verified", "Unknown evidence"]) {
      expect(stateStrip).toHaveTextContent(label);
    }

    // Dependency chain card shows u2 -> u5 -> u6.
    const depChain = screen.getByLabelText("Dependency chain");
    expect(depChain).toHaveTextContent("Edit settings");
    expect(depChain).toHaveTextContent("Review settings diff");
    expect(depChain).toHaveTextContent("Update docs");

    // Task rows expose each of the 6 states distinctly and never mark empty-evidence Perf as Verified.
    const perfRow = screen.getByRole("button", { name: /Run perf probe/ });
    expect(perfRow).toHaveAttribute("data-worker-state", "unknown");
    expect(perfRow).toHaveTextContent("Unknown evidence");
    expect(perfRow).not.toHaveTextContent("Verified");

    const qaRow = screen.getByRole("button", { name: /Run QA suite/ });
    expect(qaRow).toHaveAttribute("data-worker-state", "verified");
    expect(qaRow).toHaveTextContent("Verified");

    // The recovery is still running. Preserve the earlier interruption.
    const editRow = screen.getByRole("button", { name: /^Edit settings/ });
    await user.click(editRow);
    const details = screen.getByRole("region", { name: "Task evidence" });
    expect(details).toHaveFocus();
    expect(details).not.toHaveTextContent(/Restart recovery/);
    expect(details).toHaveTextContent("Recovering");
    expect(details).toHaveTextContent(/Interrupted · recorded changes and receipts are preserved/);

    // Keyboard navigation: Escape back to row, End to last row, Home to first row, ArrowDown to second.
    await user.keyboard("{Escape}");
    expect(editRow).toHaveFocus();
    await user.keyboard("{End}");
    expect(screen.getByRole("button", { name: /Queued cleanup/ })).toHaveFocus();
    await user.keyboard("{Home}");
    expect(editRow).toHaveFocus();
    await user.keyboard("{ArrowDown}");
    expect(screen.getByRole("button", { name: /Scan migration fixtures/ })).toHaveFocus();

    // Explicit stop scope in confirmation dialog.
    const stopBtn = screen.getByRole("button", { name: "Stop" });
    expect(stopBtn).toHaveAttribute("data-stop-scope", "parallel-run");
    await user.click(stopBtn);
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText(/Stop scope: entire parallel run/)).toBeInTheDocument();
  });

  it("keeps outdated evidence without asking for another result after a successful retry", () => {
    const goal = sixStateGoal();
    const [first, retry] = goal.attempts;
    const outdated = { ...first!, state: "succeeded", evidence: "Old receipt", superseded_at: retry!.queued_at };
    const current = { ...retry!, state: "succeeded", ended_at: goal.updated_at, evidence: "New receipt" };
    const { rerender } = render(<CrewGoalRows goal={{ ...goal, attempts: [outdated] }} />);
    const details = screen.getByRole("region", { name: "Task evidence" });
    expect(details).toHaveTextContent("A fresh result is needed.");
    rerender(<CrewGoalRows goal={{ ...goal, attempts: [outdated, current] }} />);
    expect(details).toHaveTextContent("Outdated after a later change.");
    expect(details).toHaveTextContent("Old receipt");
    expect(details).toHaveTextContent("New receipt");
    expect(details).toHaveTextContent("Recovered after retry");
    expect(details).not.toHaveTextContent("A fresh result is needed.");
  });

  it.each(["queued", "running", "failed", "interrupted", "cancelled", "superseded", "succeeded"])(
    "only reports recovery for a current successful retry (%s)",
    (outcome) => {
      const goal = sixStateGoal();
      const [first, retry] = goal.attempts;
      const superseded = outcome === "superseded";
      goal.attempts = [first!, {
        ...retry!,
        state: superseded ? "succeeded" : outcome,
        started_at: outcome === "queued" ? null : retry!.started_at,
        ended_at: ["queued", "running"].includes(outcome) ? null : goal.updated_at,
        superseded_at: superseded ? goal.updated_at : null,
        reason: "Second attempt",
      }];
      const summary = summarizeGoalParallelism(goal);
      expect(summary.totalWriterAttempts).toBe(2);
      expect(summary.recoveredCount).toBe(outcome === "succeeded" ? 1 : 0);
      const { rerender } = render(<CrewGoalRows goal={goal} />);
      const details = screen.getByRole("region", { name: "Task evidence" });
      expect(details).toHaveTextContent("Attempt 1");
      expect(details).toHaveTextContent("Second attempt");
      expect(details.textContent?.includes("Restart recovery")).toBe(outcome === "succeeded");
      const retried = { ...goal, attempts: [{ ...first!, state: "failed" }, goal.attempts[1]!] };
      expect(summarizeGoalParallelism(retried).recoveredCount).toBe(summary.recoveredCount);
      rerender(<CrewGoalRows goal={retried} />);
      expect(details.textContent?.includes("Recovered after retry")).toBe(outcome === "succeeded");
    },
  );

  it("handles dependency cycles, missing depends_on IDs consistently, disjoint overlap windows, and retry vs restart copy", async () => {
    const disjointAndCyclic: CrewGoal = {
      ...sixStateGoal(),
      state: "completed",
      plan: {
        objective: "Disjoint windows & cycle resilience",
        acceptance: "Checks pass",
        delivery: "patch",
        steps: [
          { id: "a", kind: "work", title: "Step A", depends_on: ["b", "missing-id"] },
          { id: "b", kind: "work", title: "Step B", depends_on: ["a"] },
          { id: "c", kind: "work", title: "Step C", depends_on: ["missing-only"] },
        ],
      },
      attempts: [
        // Window 1: 10:00:00–10:01:00
        {
          task_id: "w1-1", step_id: "a", bot_id: "b1", bot_name: "Builder 1", state: "failed",
          queued_at: "2026-12-13T09:59:50.000Z", started_at: "2026-12-13T10:00:00.000Z", ended_at: "2026-12-13T10:01:00.000Z",
          reason: "First attempt failed.",
        },
        {
          task_id: "w2-1", step_id: "b", bot_id: "b2", bot_name: "Builder 2", state: "succeeded",
          queued_at: "2026-12-13T09:59:50.000Z", started_at: "2026-12-13T10:00:00.000Z", ended_at: "2026-12-13T10:01:00.000Z",
          reason: "Window 1 overlap.", evidence: "ok",
        },
        // Window 2: 10:05:00–10:06:00 (disjoint from window 1)
        {
          task_id: "w1-2", step_id: "a", bot_id: "b1", bot_name: "Builder 1", state: "succeeded",
          queued_at: "2026-12-13T10:04:50.000Z", started_at: "2026-12-13T10:05:00.000Z", ended_at: "2026-12-13T10:06:00.000Z",
          reason: "Retried and succeeded.", evidence: "ok",
        },
        {
          task_id: "w2-2", step_id: "c", bot_id: "b2", bot_name: "Builder 2", state: "succeeded",
          queued_at: "2026-12-13T10:04:50.000Z", started_at: "2026-12-13T10:05:00.000Z", ended_at: "2026-12-13T10:06:00.000Z",
          reason: "Window 2 overlap.", evidence: "ok",
        },
      ],
    };

    const summary = summarizeGoalParallelism(disjointAndCyclic);
    expect(summary.overlapMs).toBe(120_000);
    expect(summary.overlapWindow).toEqual({
      startIso: "2026-12-13T10:00:00.000Z",
      endIso: "2026-12-13T10:06:00.000Z",
      windowCount: 2,
    });
    // Pure cycle a <-> b is surfaced with a cycle node rather than silently dropped.
    expect(summary.dependencyChains.some((chain) => chain.some((node) => node.cycle))).toBe(true);
    // Missing depends_on ID on step C does not mark it waiting.
    expect(summary.waitingCount).toBe(0);

    vi.spyOn(channel, "getThreadBots").mockResolvedValue({
      thread_id: thread.id,
      state: "dispatched",
      bots: [],
      goal: disjointAndCyclic,
    });
    const user = userEvent.setup();
    render(<CrewGoalActivity projectId="p-app" requested={thread.id} />);
    const strip = await screen.findByRole("status", { name: "Parallel run overlap and blocker summary" });
    expect(strip).toHaveTextContent(/2 windows within/);
    // Step A had a failed (not interrupted) prior attempt -> "Recovered after retry", not "Restart recovery".
    await user.click(screen.getByRole("button", { name: /^Step A/ }));
    const details = screen.getByRole("region", { name: "Task evidence" });
    expect(details).toHaveTextContent("Recovered after retry");
    expect(details).not.toHaveTextContent("Restart recovery");
  });
});
