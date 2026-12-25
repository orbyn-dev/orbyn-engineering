import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { UsageSessionPage } from "../../../../../api/types";
import type { Thread } from "../../../../../api/types";
import type { ThreadSessionView } from "../../../../../generated/ThreadSessionView";
import { api as clientApi, readPlanHistory, readSessionPlan } from "../../../api";
import { createMockApi } from "../../../../../../mock/api";
import { emptyLog } from "../../../../../product/timeline/projection";
import { useConnection } from "../../../../../product/state/connection";
import { useThreadLogs } from "../../../../../product/state/threadLogs";
import { useUi } from "../../../../../product/state/ui";
import { ContextMeter } from "../../../composer/view/ComposerExtras";
import { ChiefPlanDock, planTodoSteps } from "../../todos/ChiefPlanDock";
import { WorkerStats } from "../../direct/WorkerStats";
import { foldPanelSections, jobCountSummary, sessionCounts, taskCountSummary } from "../sessionFold";
import { buildJobRows, buildTaskRows, buildWorkerRows } from "../sessionRows";
import { getThreadSession } from "../sessionViewApi";
import { SessionPanel } from "../SessionPanel";

/**
 * Synthetic-exact reproduction of the recorded source-session fixture (#3574):
 * - Chief 6 turns / 141 steps, 8,049,685 tokens, 85.87% cache hit, ~65 tok/s, 34% context;
 * - U2 1 turn / 97 steps in the usage row, separate from the Builder session fixture;
 * - 10 Chief to-dos (3 complete / 1 in progress / 6 pending), 8 shared tasks (2 complete / 1 in
 *   progress / 1 Ready / 4 blocked), 12 jobs (3 running / 6 finished / 2 failed / 1 stopped).
 * These are invented fixtures shaped to the recorded counts, not live source captures.
 */
const mock = createMockApi({ stepMs: 0 });

const thread: Thread = {
  id: "t-done", project_id: "p-app", title: "Explain how the event log resumes", engine: "claude", model: "sonnet-4-6",
  cwd: "/repo/atlas", worktree: null, skill_profile: null, scratch: false,
  created_at: "2026-12-17T09:00:00.000Z", updated_at: "2026-12-17T10:00:00.000Z", active_run: null, last_run_state: null,
};

function view(): ThreadSessionView {
  return mock.handle("GET", "/api/crew/threads/t-done/session").body as ThreadSessionView;
}
function usageSessions(): UsageSessionPage {
  return mock.handle("GET", "/api/usage/sessions?days=30").body as UsageSessionPage;
}

function installFetch() {
  vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
    const method = init?.method ?? "GET";
    const url = new URL(input, "http://mock");
    if (url.pathname === "/api/crew/threads/t-done/session") return new Response(JSON.stringify(view()), { status: 200 });
    if (url.pathname === "/api/threads/t-done/diff") return new Response(JSON.stringify([]), { status: 200 });
    const handled = mock.handle(method, url.pathname + url.search, init?.body ? JSON.parse(String(init.body)) : undefined);
    return new Response(JSON.stringify(handled.body ?? null), { status: handled.status });
  }));
}

beforeEach(() => {
  mock.reset("crew-exact-source");
  useConnection.setState({ offline: false, serviceDown: false, crewPreview: true });
  useUi.setState({ panelOpen: true, panelTab: null });
  useThreadLogs.setState({ logs: {}, streams: {}, prompts: {} });
  installFetch();
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("Synthetic-exact source session fixture (#3574)", () => {
  it("maps the exact source session and plan through production readers and fold summaries", async () => {
    const v = await getThreadSession("t-done");
    expect(sessionCounts(v)).toEqual({ workers: 3, tasks: 8, jobs: 12 });
    expect(taskCountSummary(v.shared_tasks)).toBe("8 · 2 complete · 1 in progress · 4 blocked · 1 pending");
    expect(jobCountSummary(v.background_jobs)).toBe("12 · 3 running · 9 settled");

    const now = Date.parse("2026-12-17T10:00:00.000Z");
    const workerRows = buildWorkerRows(v.workers, v.shared_tasks, now);
    expect(workerRows.map((row) => row.worker.worker_thread_id)).toEqual([
      "w-trace-replay-1",
      "w-resume-check",
      "w-resume-trace-1",
    ]);
    const folded = foldPanelSections(
      workerRows,
      buildTaskRows(v.shared_tasks),
      buildJobRows(v.background_jobs, v.workers, v.shared_tasks, now),
    );
    expect(folded.jobs.rows).toHaveLength(3);
    expect(folded.jobs.hiddenCount).toBe(9);
    expect(folded.jobs.hiddenLabel).toBe("6 complete, 2 failed, 1 stopped");

    const current = await readSessionPlan("t-done");
    const steps = planTodoSteps(current.plan);
    expect(steps).toHaveLength(10);
    expect(steps.filter((step) => step.status === "completed")).toHaveLength(3);
    expect(steps.filter((step) => step.status === "in_progress")).toHaveLength(1);
    expect(steps.filter((step) => step.status === "pending")).toHaveLength(6);

    const history = await readPlanHistory("t-done");
    expect(history.map((state) => planTodoSteps(state.plan).length)).toEqual([10, 8, 11, 11]);
  });

  it("pins the exact source usage rows and the two-pane readings (Chief 6/141; U2 1/97 in usage)", async () => {
    const rows = usageSessions().sessions;
    expect(rows.find((row) => row.thread_id === "mock-session-chief")).toMatchObject({
      turns: 6, steps: 141, cumulative_tokens: 8_049_685, uncached_input_tokens: 500_000, cache_read_tokens: 6_000_000,
      output_tokens: 1_500_000, cache_hit: 0.8587, speed_tokens_per_second: 65, context_used_tokens: 43_520, context_window_tokens: 128_000, context_percent: 34,
    });
    expect(rows.find((row) => row.thread_id === "mock-session-builder")).toMatchObject({ turns: 1, steps: 97, context_percent: 51.2 });

    const chiefPage = mock.handle("GET", "/api/usage/sessions?thread=t-done").body as UsageSessionPage;
    vi.spyOn(clientApi, "usageSessions").mockResolvedValue(chiefPage);
    useThreadLogs.setState({ logs: { "t-done": { ...emptyLog, usage: { total_tokens: 43_520, context_window: 128_000 } } } });
    const user = userEvent.setup();
    render(<ContextMeter threadId="t-done" disabled={false} />);
    const trigger = await screen.findByRole("button", { name: /Context 34% used, 43.5k of 128k tokens/ });
    expect(trigger).toHaveAttribute("data-context-trigger");
    await user.click(trigger);
    expect(await screen.findByText("43,520 / 128,000 tokens")).toBeVisible();
    expect(await screen.findByText("8,049,685 tokens · 85.87% cache hit · ~65 tok/s · 6 turns · 141 steps")).toBeVisible();

    // This session worker is w-trace-replay-1, not the separate mock-session-builder usage row.
    const worker = view().workers[0]!;
    const pane = render(<WorkerStats botName="Builder" worker={worker} turns={1} />);
    const readings = screen.getByLabelText("Builder session statistics");
    expect(readings).toHaveTextContent("6 turns");
    expect(readings).toHaveTextContent("4 steps");
    expect(readings).not.toHaveTextContent("97 steps");

    // Core sets unknown when cumulative usage is unavailable, even with measured counts and rates.
    const partial = { ...worker, cumulative_tokens: null, stats: { ...worker.stats!, unknown: true } };
    pane.rerender(<WorkerStats botName="Builder" worker={partial} turns={1} />);
    expect(readings).toHaveTextContent("6 turns");
    expect(readings).toHaveTextContent("4 steps");
    expect(readings).toHaveTextContent("85.87% cache hit");
    expect(readings).toHaveTextContent("~65 tok/s");
    expect(readings).not.toHaveTextContent("Cumulative");

    const absent = { ...partial, stats: { unknown: true, measured_zero: false } };
    pane.rerender(<WorkerStats botName="Builder" worker={absent} turns={1} />);
    expect(readings).not.toHaveTextContent(/turn|steps|cache hit|tok\/s|Cumulative/);
    pane.rerender(<WorkerStats botName="Builder" worker={{ ...worker, stats: null }} turns={1} />);
    expect(readings).toHaveTextContent("1 run");
    expect(readings).not.toHaveTextContent(/turn|steps|cache hit|tok\/s/);
  });

  it("renders the exact section counts and fold labels in the Session panel", async () => {
    render(<SessionPanel thread={thread} goal={null} />);
    expect(await screen.findByRole("region", { name: "Workers" })).toBeInTheDocument();
    const sections = screen.getAllByRole("region").map((region) => region.getAttribute("aria-label"));
    expect(sections.slice(0, 3)).toEqual(["Workers", "Shared tasks", "Background jobs"]);
    expect(sections).toContain("Environment");
    const workers = screen.getByRole("region", { name: "Workers" });
    expect(within(workers).getByText("3")).toBeInTheDocument();
    const tasks = screen.getByRole("region", { name: "Shared tasks" });
    expect(within(tasks).getByText("8 · 2 complete · 1 in progress · 4 blocked · 1 pending")).toBeInTheDocument();
    const jobs = screen.getByRole("region", { name: "Background jobs" });
    expect(within(jobs).getByText("12 · 3 running · 9 settled")).toBeInTheDocument();
    const user = userEvent.setup();
    await user.click(within(jobs).getByRole("button", { name: /Show 9 more · 6 complete, 2 failed, 1 stopped/ }));
    expect(within(jobs).getByText("job 6")).toBeInTheDocument();
    expect(within(jobs).getByText("fixture upload")).toBeInTheDocument();

    // The Chief To-dos dock reads the exact 10-step plan (3 done / 1 active / 6 pending).
    render(<ChiefPlanDock threadId="t-done" />);
    expect(await screen.findByRole("button", { name: "To-dos · 3 done · 1 active · 6 pending" })).toBeInTheDocument();
  });
});
