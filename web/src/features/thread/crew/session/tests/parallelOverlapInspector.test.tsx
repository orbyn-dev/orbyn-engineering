import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Thread } from "../../../../../api/types";
import type { SessionTask } from "../../../../../generated/SessionTask";
import type { SessionWorker } from "../../../../../generated/SessionWorker";
import type { ThreadSessionView } from "../../../../../generated/ThreadSessionView";
import { useConnection } from "../../../../../product/state/connection";
import { useThreadLogs } from "../../../../../product/state/threadLogs";
import { useUi } from "../../../../../product/state/ui";
import { summarizeSessionParallelism } from "../../../../crew";
import { setViewportWidth } from "../../../../../test-support";
import { SessionPanel } from "../SessionPanel";

const baseTime = Date.parse("2026-12-13T10:42:00.000Z");
const atOffset = (secsAgo: number) => new Date(baseTime - secsAgo * 1000).toISOString();

const thread: Thread = {
  id: "lead-4286",
  project_id: "p1",
  title: "Parallel overlap session",
  engine: "claude",
  model: "sonnet-4-6",
  cwd: "/repo",
  worktree: null,
  skill_profile: null,
  scratch: false,
  created_at: atOffset(600),
  updated_at: atOffset(0),
  active_run: null,
  last_run_state: null,
};

function parallelSessionView(): ThreadSessionView {
  const workers: SessionWorker[] = [
    {
      bot_id: "u2",
      bot_name: "U2 · Builder",
      role: "builder",
      worker_thread_id: "w-u2",
      task_id: "t-u2",
      group: "running",
      status_label: "Editing src/settings.ts",
      queue_depth: 0,
      source: "goal",
      last_activity_at: atOffset(5),
      plan_recovery: {
        state: "restored",
        episode: "ep-1",
        requested_at: atOffset(200),
        restored_at: atOffset(190),
        item_count: 3,
        unfinished: 1,
        note: "Restored after restart",
      },
    },
    {
      bot_id: "u4",
      bot_name: "U4 · Researcher",
      role: "researcher",
      worker_thread_id: "w-u4",
      task_id: "t-u4",
      group: "running",
      status_label: "Scanning migration fixtures",
      queue_depth: 0,
      source: "goal",
      last_activity_at: atOffset(2),
    },
    {
      bot_id: "u5",
      bot_name: "U5 · Reviewer",
      role: "reviewer",
      group: "waiting",
      status_label: "Waiting on U2",
      queue_depth: 0,
      source: "goal",
      last_activity_at: atOffset(30),
    },
    {
      bot_id: "u8",
      bot_name: "U8 · Perf",
      role: "tester",
      worker_thread_id: "w-u8",
      task_id: "t-u8",
      group: "settled",
      status_label: "Done",
      queue_depth: 0,
      source: "goal",
      verified_result: null,
      last_activity_at: atOffset(60),
    },
  ];
  const tasks: SessionTask[] = [
    {
      id: "t-u2",
      title: "Edit settings",
      kind: "work",
      state: "in_progress",
      depends_on: [],
      blocked_by: [],
      owner_bot_id: "u2",
      owner_bot_name: "U2 · Builder",
      verification: "pending",
      attempts: [
        {
          task_id: "a-u2-1",
          bot_id: "u2",
          bot_name: "U2 · Builder",
          state: "running",
          worker_thread_id: "w-u2",
          started_at: atOffset(134),
          ended_at: null,
          superseded: false,
        },
      ],
    },
    {
      id: "t-u4",
      title: "Scan fixtures",
      kind: "work",
      state: "in_progress",
      depends_on: [],
      blocked_by: [],
      owner_bot_id: "u4",
      owner_bot_name: "U4 · Researcher",
      verification: "pending",
      attempts: [
        {
          task_id: "a-u4-1",
          bot_id: "u4",
          bot_name: "U4 · Researcher",
          state: "running",
          worker_thread_id: "w-u4",
          started_at: atOffset(102),
          ended_at: null,
          superseded: false,
        },
      ],
    },
    {
      id: "t-u5",
      title: "Review settings",
      kind: "review",
      state: "blocked",
      depends_on: ["t-u2"],
      blocked_by: ["t-u2"],
      verification: "pending",
      attempts: [],
    },
    {
      id: "t-u6",
      title: "Update docs",
      kind: "work",
      state: "pending",
      depends_on: ["t-u5"],
      blocked_by: ["t-u5"],
      verification: "not_required",
      attempts: [],
    },
    {
      id: "t-u3",
      title: "QA suite",
      kind: "check",
      state: "completed",
      depends_on: [],
      blocked_by: [],
      owner_bot_id: "u3",
      owner_bot_name: "U3 · QA",
      verification: "verified",
      attempts: [
        {
          task_id: "a-u3-1",
          bot_id: "u3",
          bot_name: "U3 · QA",
          state: "succeeded",
          started_at: atOffset(300),
          ended_at: atOffset(260),
          evidence: "3 checks passed @ a41c9e2",
          superseded: false,
        },
      ],
    },
    {
      id: "t-u8",
      title: "Perf probe",
      kind: "check",
      state: "completed",
      depends_on: [],
      blocked_by: [],
      owner_bot_id: "u8",
      owner_bot_name: "U8 · Perf",
      verification: "unknown",
      attempts: [
        {
          task_id: "a-u8-1",
          bot_id: "u8",
          bot_name: "U8 · Perf",
          state: "succeeded",
          started_at: atOffset(250),
          ended_at: atOffset(220),
          evidence: null,
          superseded: false,
        },
      ],
    },
    {
      id: "t-u7",
      title: "Lint fixture",
      kind: "check",
      state: "completed",
      depends_on: [],
      blocked_by: [],
      owner_bot_id: "u7",
      owner_bot_name: "U7 · Lint",
      verification: "failed",
      attempts: [
        {
          task_id: "a-u7-1",
          bot_id: "u7",
          bot_name: "U7 · Lint",
          state: "failed",
          started_at: atOffset(210),
          ended_at: atOffset(200),
          superseded: false,
        },
      ],
    },
    {
      id: "t-u9",
      title: "Queued cleanup",
      kind: "work",
      state: "pending",
      depends_on: [],
      blocked_by: [],
      verification: "not_required",
      attempts: [],
    },
  ];
  return {
    thread_id: thread.id,
    project_id: thread.project_id,
    generated_at: atOffset(0),
    environment: { project_name: "Atlas", trusted: true, branch: "main", baseline_head: "a41c9e2000" },
    workers,
    shared_tasks: tasks,
    background_jobs: [],
    notices: [],
  };
}

beforeEach(() => {
  useConnection.setState({ offline: false, serviceDown: false, crewPreview: true });
  useUi.setState({ panelOpen: true, panelTab: null });
  useThreadLogs.setState({ logs: {} });
  vi.stubGlobal("fetch", vi.fn(async (input: string) => {
    if (input === "/api/crew/threads/lead-4286/session") {
      return new Response(JSON.stringify(parallelSessionView()), { status: 200 });
    }
    return new Response(JSON.stringify([]), { status: 200 });
  }));
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("SessionPanel parallel overlap & blocker inspector (#4286)", () => {
  it("shows completion without verification when no check was required", async () => {
    const view = parallelSessionView();
    const task = view.shared_tasks.find((row) => row.id === "t-u3")!;
    task.title = "Write docs";
    task.kind = "work";
    task.verification = "not_required";
    task.attempts[0]!.evidence = "Saved docs";
    view.shared_tasks = [task];
    vi.stubGlobal("fetch", vi.fn(async (input: string) =>
      Response.json(input === "/api/crew/threads/lead-4286/session" ? view : [])));
    render(<SessionPanel thread={thread} goal={null} />);
    const user = userEvent.setup();
    await user.click(await screen.findByRole("button", { name: /Write docs/ }));
    const detail = await screen.findByLabelText("Shared task Write docs");
    expect(detail).toHaveTextContent("Not required");
    expect(detail).not.toHaveTextContent("Verified");
    expect(summarizeSessionParallelism({ workers: view.workers, tasks: view.shared_tasks, goal: null }).stateCounts.verified).toBe(0);
  });

  it.each(["superseded", "replaced"])("does not extrapolate a %s task while another worker runs", (kind) => {
    const view = parallelSessionView();
    const attempts = view.shared_tasks[0]!.attempts;
    const old = attempts[0]!;
    if (kind === "superseded") old.superseded = true;
    else attempts.push({ ...old, task_id: "retry", state: "queued", started_at: null });
    const summary = summarizeSessionParallelism({
      workers: view.workers, tasks: view.shared_tasks, goal: null, nowMs: baseTime,
    });
    expect(summary).toMatchObject({ mode: "timing_omitted", overlapMs: null, overlapWindow: null });
  });

  it("computes real overlap excluding queued-only time and derives dependency chains", () => {
    const view = parallelSessionView();
    const summary = summarizeSessionParallelism({
      workers: view.workers,
      tasks: view.shared_tasks,
      goal: null,
      nowMs: baseTime,
    });
    expect(summary.mode).toBe("parallel");
    expect(summary.overlapMs).toBe(102_000);
    expect(summary.activeExecutingCount).toBe(2);
    expect(summary.waitingCount).toBe(2);
    expect(summary.queuedCount).toBe(1);
    expect(summary.stateCounts).toEqual({
      executing: 2,
      waiting: 2,
      queued: 1,
      failed: 1,
      complete: 0,
      verified: 1,
      unknown: 1,
    });
    expect(summary.dependencyChains[0]?.map((n) => n.id)).toEqual(["t-u2", "t-u5", "t-u6"]);
  });

  it("renders the compact overlap/blocker strip, dependency chain, stop scope clarity, 6 states, and keyboard nav", async () => {
    const user = userEvent.setup();
    render(<SessionPanel thread={thread} goal={null} />);

    const strip = await screen.findByRole("status", { name: "Parallel run overlap and blocker summary" });
    expect(strip).toHaveTextContent("2 executing in parallel");
    expect(strip).toHaveTextContent("2 waiting");
    expect(strip).toHaveTextContent("1 queued");
    expect(strip).toHaveTextContent(/Overlap/);
    expect(strip).toHaveTextContent(/Use Stop all in the thread · open a worker to stop one\./);
    expect(strip).not.toHaveTextContent(/Stop all below/);

    const depChain = within(strip).getByLabelText("Dependency chain");
    expect(depChain).toHaveTextContent("Edit settings (Executing)");
    expect(depChain).toHaveTextContent("Review settings (Waiting)");
    expect(depChain).toHaveTextContent("Update docs (Waiting)");

    // Worker keyboard navigation, Escape collapse returning focus, and single-worker stop scope.
    const workersRegion = screen.getByRole("region", { name: "Workers" });
    const workerBtns = within(workersRegion).getAllByRole("button");
    workerBtns[0]!.focus();
    expect(workerBtns[0]).toHaveFocus();
    await user.keyboard("{ArrowDown}");
    expect(workerBtns[1]).toHaveFocus();
    await user.keyboard("{Home}");
    expect(workerBtns[0]).toHaveFocus();
    await user.keyboard("{Enter}");
    const workerDetail = await within(workersRegion).findByRole("note");
    expect(workerDetail).toHaveTextContent("Executing");
    expect(workerDetail).toHaveTextContent(/Stop scope: open this worker’s conversation to stop .* only — other parallel workers keep running/);
    // Escape inside expanded worker detail collapses it and returns focus to the row button.
    within(workerDetail).getByRole("button", { name: "Open conversation" }).focus();
    await user.keyboard("{Escape}");
    expect(within(workersRegion).queryByRole("note")).toBeNull();
    expect(workerBtns[0]).toHaveFocus();

    // Expand settled worker with null verified_result -> Unknown evidence, never Verified.
    const perfWorkerBtn = workerBtns.find((b) => b.textContent?.includes("U8 · Perf"))!;
    await user.click(perfWorkerBtn);
    const perfDetail = await within(workersRegion).findByRole("note", { name: /U8 · Perf/ });
    expect(perfDetail).toHaveTextContent("Unknown evidence");

    // Shared tasks: expand folded rows, check Unknown evidence vs Verified, Escape collapse, and Home nav.
    const tasksRegion = screen.getByRole("region", { name: "Shared tasks" });
    const foldBtn = within(tasksRegion).queryByRole("button", { name: /Show .* more/ });
    if (foldBtn) await user.click(foldBtn);

    const perfTaskBtn = within(tasksRegion).getByRole("button", { name: /Perf probe/ });
    await user.click(perfTaskBtn);
    const perfTaskDetail = await within(tasksRegion).findByLabelText("Shared task Perf probe");
    expect(perfTaskDetail).toHaveTextContent("Unknown evidence");
    expect(perfTaskDetail.querySelector('[data-parallel-state="unknown"]')).toBeInTheDocument();
    within(perfTaskDetail).getByRole("button", { name: "Open conversation" }).focus();
    await user.keyboard("{Escape}");
    expect(within(tasksRegion).queryByLabelText("Shared task Perf probe")).toBeNull();
    expect(perfTaskBtn).toHaveFocus();

    const qaTaskBtn = within(tasksRegion).getByRole("button", { name: /QA suite/ });
    await user.click(qaTaskBtn);
    const qaTaskDetail = await within(tasksRegion).findByLabelText("Shared task QA suite");
    expect(qaTaskDetail.querySelector('[data-parallel-state="verified"]')).toBeInTheDocument();

    expect(within(qaTaskDetail).getAllByText("Verified")).toHaveLength(1);
    qaTaskBtn.focus();
    await user.keyboard("{Home}");
    expect(within(tasksRegion).getByRole("button", { name: /Edit settings/ })).toHaveFocus();
  });

  it("shows Unknown evidence on collapsed verified-without-evidence task rows and Timing omitted for active workers without timestamps", async () => {
    const view: ThreadSessionView = {
      ...parallelSessionView(),
      workers: [
        {
          bot_id: "u2", bot_name: "U2 · Builder", role: "builder", group: "running",
          status_label: "Working", queue_depth: 0, source: "goal",
        },
        {
          bot_id: "u4", bot_name: "U4 · Researcher", role: "researcher", group: "running",
          status_label: "Working", queue_depth: 0, source: "goal",
        },
      ],
      shared_tasks: [
        {
          id: "t-unverified",
          title: "Claimed verified without evidence",
          kind: "check",
          state: "completed",
          depends_on: [],
          blocked_by: [],
          owner_bot_id: "u8",
          owner_bot_name: "U8 · Perf",
          verification: "verified",
          attempts: [
            {
              task_id: "a-empty",
              bot_id: "u8",
              bot_name: "U8 · Perf",
              state: "succeeded",
              evidence: "   ",
              superseded: false,
            },
          ],
        },
      ],
    };
    const summary = summarizeSessionParallelism({ workers: view.workers, tasks: view.shared_tasks, goal: null, nowMs: baseTime });
    expect(summary.mode).toBe("timing_omitted");
    expect(summary.incompleteTiming).toBe(true);

    vi.stubGlobal("fetch", vi.fn(async (input: string) => {
      if (input === "/api/crew/threads/lead-4286/session") {
        return new Response(JSON.stringify(view), { status: 200 });
      }
      return new Response(JSON.stringify([]), { status: 200 });
    }));
    render(<SessionPanel thread={thread} goal={null} />);

    const strip = await screen.findByRole("status", { name: "Parallel run overlap and blocker summary" });
    expect(strip).toHaveTextContent("Timing omitted");
    expect(strip).not.toHaveTextContent("No overlap");

    // Collapsed task row must show Unknown evidence, NEVER Verified.
    const tasksRegion = screen.getByRole("region", { name: "Shared tasks" });
    const collapsedRow = within(tasksRegion).getByRole("button", { name: /Claimed verified without evidence/ });
    expect(collapsedRow).toHaveTextContent("Unknown evidence");
    expect(collapsedRow).not.toHaveTextContent("Verified");
  });

  it("uses phone-sheet guidance instead of 'Stop all below' on phone layout", async () => {
    setViewportWidth(390);
    render(<SessionPanel thread={thread} goal={null} />);
    const strip = await screen.findByRole("status", { name: "Parallel run overlap and blocker summary" });
    expect(strip).toHaveTextContent(/Close this sheet to use Stop all in the thread · open a worker to stop one\./);
    expect(strip).not.toHaveTextContent(/Stop all below/);
  });
});
