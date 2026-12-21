import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Thread } from "../../../../../api/types";
import type { SessionTask } from "../../../../../generated/SessionTask";
import type { SessionWorker } from "../../../../../generated/SessionWorker";
import type { ThreadSessionView } from "../../../../../generated/ThreadSessionView";
import { useConnection } from "../../../../../product/state/connection";
import { useThreadLogs } from "../../../../../product/state/threadLogs";
import { useUi } from "../../../../../product/state/ui";
import { SessionPanel } from "../SessionPanel";

const thread: Thread = {
  id: "lead", project_id: "p1", title: "Remember notifications", engine: "claude", model: "sonnet-4-6",
  cwd: "/repo", worktree: null, skill_profile: null, scratch: false,
  created_at: "2026-12-16T09:00:00Z", updated_at: "2026-12-16T10:00:00Z", active_run: null, last_run_state: null,
};
const iso = (hour: number, minute: number) => new Date(2026, 11, 16, hour, minute, 0).toISOString();
const big = (n: number) => n as unknown as bigint;

const progress = (over: Record<string, unknown> = {}) => ({
  at: iso(10, 58), source: "crew.task.resumed", state: "running", attempts: 1, last_event_at: iso(10, 58),
  summary: "Event-log replay fixtures pass; the resume boundary is recorded", checkpoint: null, reason: null, unknown_writes: null, ...over,
});
const stats = (over: Record<string, unknown> = {}) => ({
  turns: 6, steps_completed: 4, cache_hit_percent: 85.87, cache_read_tokens: big(1000), cache_write_tokens: big(100),
  tokens_per_second: 65, effective_model: "claude-sonnet-4.5", effective_effort: "medium", measured_zero: false, unknown: false, ...over,
});

type MockWorker = SessionWorker & { progress?: unknown; stats?: unknown };
type MockTask = SessionTask & { progress?: unknown };

function makeView(over: Record<string, unknown> = {}): ThreadSessionView {
  const workers: MockWorker[] = [
    { bot_id: "U2", bot_name: "U2", role: "builder", worker_thread_id: "w2", task_id: "T1", group: "running", status_label: "Working", queue_depth: 0, source: "goal", last_activity_at: iso(10, 58), mode: "supervised", elapsed_secs: big(720), context_percent: 51, cumulative_tokens: big(5_800_000) },
    { bot_id: "U4", bot_name: "U4", role: "researcher", group: "waiting", status_label: "Waiting for U2", queue_depth: 1, source: "channel", last_activity_at: iso(10, 54) },
  ];
  const tasks: MockTask[] = [
    { id: "T1", title: "Shared controls", kind: "work", state: "in_progress", depends_on: [], blocked_by: [], verification: "pending", owner_bot_id: "U2", owner_bot_name: "U2", attempts: [] },
  ];
  return {
    thread_id: "lead", project_id: "p1", generated_at: iso(11, 0), environment: { project_name: "Atlas", trusted: true },
    goal_acceptance: null, context: null, questions: [], deliverables: [], workers, shared_tasks: tasks, background_jobs: [], notices: [], ...over,
  } as unknown as ThreadSessionView;
}

function installFetch(view: () => unknown) {
  vi.stubGlobal("fetch", vi.fn(async (input: string) => {
    if (input === "/api/crew/threads/lead/session") return new Response(JSON.stringify(view()), { status: 200 });
    if (/^\/api\/threads\/[^/]+\/diff(?:\?.*)?$/.test(input)) return new Response(JSON.stringify([]), { status: 200 });
    return new Response(JSON.stringify({ code: "not_found", message: "Not found" }), { status: 404 });
  }));
}

beforeEach(() => {
  useConnection.setState({ offline: false, serviceDown: false, crewPreview: true });
  useUi.setState({ panelOpen: true, panelTab: null });
  useThreadLogs.setState({ logs: {} });
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const renderPanel = () => render(<SessionPanel thread={thread} goal={null} />);
const statGroup = (name: string) => screen.findByRole("group", { name });

async function workerDetail(workersSection: HTMLElement, rowIndex: number) {
  const rows = within(workersSection).getAllByRole("listitem");
  const button = within(rows[rowIndex]!).getByRole("button");
  await userEvent.click(button);
  return waitFor(() => within(workersSection).getByRole("note"));
}

describe("Session progress and stats (S10/S4)", () => {
  it("renders recorded durable progress and stats in the worker detail and the selected-thread Session stats", async () => {
    const view = makeView();
    const mw = view.workers[0] as MockWorker;
    mw.progress = progress();
    mw.stats = stats();
    (view as unknown as { stats?: unknown }).stats = stats();
    installFetch(() => view);
    renderPanel();

    const sessionStats = await statGroup("Session statistics");
    expect(sessionStats).toHaveAttribute("data-session-stats-state", "recorded");
    expect(within(sessionStats).getByText("Completed steps")).toBeInTheDocument();
    expect(within(sessionStats).getByText("4")).toBeInTheDocument();
    expect(within(sessionStats).getByText("85.87%")).toBeInTheDocument();
    expect(within(sessionStats).getByText("~65 tok/s")).toBeInTheDocument();
    expect(within(sessionStats).getByText("claude-sonnet-4.5")).toBeInTheDocument();
    expect(within(sessionStats).getByText("Medium")).toBeInTheDocument();
    expect(sessionStats.textContent).not.toContain("of 8");

    const workersSection = await screen.findByRole("region", { name: "Workers" });
    const detail = await workerDetail(workersSection, 0);
    expect(detail).toHaveAttribute("data-session-progress", "present");
    expect(detail).toHaveTextContent("Last durable progress: Event-log replay fixtures pass; the resume boundary is recorded");
    expect(detail).toHaveTextContent("· recorded 10:58");
    const workerStats = within(detail).getByRole("group", { name: "Worker statistics" });
    expect(workerStats).toHaveAttribute("data-session-progress", "present");
    expect(workerStats).toHaveAttribute("data-session-stats-state", "recorded");
    expect(within(workerStats).getByText("Completed steps")).toBeInTheDocument();
    expect(within(workerStats).getByText("85.87%")).toBeInTheDocument();
    expect(within(workerStats).getByText("~65 tok/s")).toBeInTheDocument();
    expect(within(workerStats).getByText("claude-sonnet-4.5")).toBeInTheDocument();
    expect(within(workerStats).getByText("Medium")).toBeInTheDocument();
    expect(within(workerStats).queryByText("Unknown")).toBeNull();
    expect(within(detail).queryByText("Last durable progress: Unknown")).toBeNull();
  });

  it("keeps independently measured thread and worker readings when cumulative tokens are unknown", async () => {
    const view = makeView({ stats: stats({ unknown: true, steps_completed: 17, cache_hit_percent: null }) });
    view.workers[0]!.stats = stats({ unknown: true, steps_completed: 2, cache_hit_percent: 0, tokens_per_second: null });
    installFetch(() => view);
    renderPanel();

    const detail = await workerDetail(await screen.findByRole("region", { name: "Workers" }), 0);
    const worker = within(detail).getByRole("group", { name: "Worker statistics" });
    expect(within(worker).getByText("2")).toBeVisible();
    expect(within(worker).getByText("0%")).toBeVisible();
    expect(worker).not.toHaveTextContent("~65 tok/s");
    expect(worker).toHaveAttribute("data-session-stats-state", "recorded");

    const session = await statGroup("Session statistics");
    expect(within(session).getByText("17")).toBeVisible();
    expect(within(session).getByText("~65 tok/s")).toBeVisible();
    expect(session).not.toHaveTextContent("0%");
    expect(session).toHaveAttribute("data-session-stats-state", "recorded");
  });

  it("shows honest Unknown (never 0/0%/0 tok/s) when progress and stats are absent", async () => {
    const view = makeView();
    (view.workers[0] as MockWorker).stats = undefined;
    installFetch(() => view);
    renderPanel();

    // All-Unknown session stats are hidden instead of showing a five-cell Unknown wall.
    expect(screen.queryByRole("group", { name: "Session statistics" })).toBeNull();
    expect(screen.queryByText("Session stats")).toBeNull();

    const workersSection = await screen.findByRole("region", { name: "Workers" });
    const detail = await workerDetail(workersSection, 0);
    expect(detail).toHaveAttribute("data-session-progress", "absent");
    expect(detail).toHaveTextContent("Last durable progress: Unknown");
    expect(detail).toHaveTextContent("No durable progress was recorded for this attempt; nothing is inferred.");
    const workerStats = within(detail).getByRole("group", { name: "Worker statistics" });
    expect(workerStats).toHaveAttribute("data-session-stats-state", "absent");
    expect(within(workerStats).getAllByText("Unknown")).toHaveLength(5);
    expect(within(workerStats).getAllByText("not reported for this attempt")).toHaveLength(3);
    expect(within(workerStats).getAllByText("not reported")).toHaveLength(2);
    expect(workerStats.textContent).not.toMatch(/0%|~0 tok\/s|(^|\s)0(\s|$)/);
  });

  it("keeps measured-zero counts as 0 while cache/speed stay Unknown, and measured-zero does not leak into Unknown rows", async () => {
    const view = makeView();
    (view as unknown as { stats?: unknown }).stats = stats({ turns: 0, steps_completed: 0, cache_hit_percent: null, tokens_per_second: null, measured_zero: true, unknown: false });
    const mw = view.workers[0] as MockWorker;
    mw.stats = stats({ steps_completed: null, cache_hit_percent: null, tokens_per_second: null, measured_zero: false, unknown: true });
    installFetch(() => view);
    renderPanel();

    const sessionStats = await statGroup("Session statistics");
    expect(sessionStats).toHaveAttribute("data-session-stats-state", "measured_zero");
    expect(within(sessionStats).getByText("Completed steps").parentElement).toHaveTextContent("Completed steps0");
    expect(within(sessionStats).getByText("Cache hit").parentElement).toHaveTextContent("Unknown");
    expect(within(sessionStats).getByText("Tokens/sec").parentElement).toHaveTextContent("Unknown");

    const workersSection = await screen.findByRole("region", { name: "Workers" });
    const detail = await workerDetail(workersSection, 0);
    const workerStats = within(detail).getByRole("group", { name: "Worker statistics" });
    expect(workerStats).toHaveAttribute("data-session-stats-state", "unknown");
    expect(workerStats.textContent).not.toMatch(/0%|~0 tok\/s/);
  });

  it("surfaces persisted durable progress on a held task's detail and prefers it in recovery rows", async () => {
    const view = makeView();
    const held = view.workers[0] as MockWorker;
    held.group = "attention";
    held.status_label = "Needs person · automatic resume paused";
    held.task_id = "inspect-crash";
    held.progress = progress({ at: iso(10, 55), source: "crew.task.restart_stopped", state: "needs_person", summary: "12 of 20 audit rows written" });
    const task = view.shared_tasks[0] as MockTask;
    task.id = "inspect-crash";
    task.title = "Backfill the missing audit rows";
    task.state = "needs_person";
    task.progress = progress({ at: iso(10, 55), source: "crew.task.restart_stopped", state: "needs_person", summary: "12 of 20 audit rows written" });
    installFetch(() => view);
    renderPanel();

    const user = userEvent.setup();
    const recovery = await screen.findByRole("group", { name: "Recovery" });
    expect(recovery).toHaveTextContent("last durable progress: 12 of 20 audit rows written");
    expect(recovery.textContent).not.toContain("not recorded");

    const tasksSection = await screen.findByRole("region", { name: "Shared tasks" });
    await user.click(within(tasksSection).getByRole("button", { name: /Backfill the missing audit rows/ }));
    const taskDetail = await within(tasksSection).findByLabelText("Shared task Backfill the missing audit rows");
    expect(taskDetail).toHaveTextContent("Last durable progress: 12 of 20 audit rows written");
    expect(taskDetail.querySelector("[data-task-progress]")).toHaveAttribute("data-task-progress", "recorded");

    // The worker row detail also carries the held task's progress (no invented report/time).
    const workersSection = await screen.findByRole("region", { name: "Workers" });
    const detail = await workerDetail(workersSection, 0);
    expect(detail).toHaveAttribute("data-session-progress", "present");
    expect(detail).toHaveTextContent("Last durable progress: 12 of 20 audit rows written");
  });
});
