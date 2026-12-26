import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { Thread } from "../../../api/types";
import { useWorkspace } from "../../../product/state/workspace";
import { emptyLog } from "../../../product/timeline/projection";
import type { BackgroundTaskState, ThreadItem } from "../../../product/timeline/types";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { hasLiveRunWork, ThisRun } from "./ThisRun";
import { ActivityPanel } from "./ActivityPanel";

const thread = { id: "t", active_run: { id: "r", thread_id: "t", state: "running", error: null, started_at: "", ended_at: null } } as unknown as Thread;
const tool: ThreadItem = { kind: "tool", key: "tool:1", callId: "1", seq: 1, runId: "r", ts: "2026-11-08T10:00:00Z", name: "Bash", args: "{}", output: "", result: null, done: false, exitCode: null };

beforeEach(() => {
  useThreadLogs.setState({ logs: {}, streams: {}, prompts: {} });
  useWorkspace.setState({ threads: { t: thread } });
});

afterEach(() => {
  vi.restoreAllMocks();
});

it("x-activity-running: lists the tool calls running now at the top of the Activity tab", () => {
  useThreadLogs.setState((state) => ({
    logs: { ...state.logs, t: { ...emptyLog, items: [tool], timeline: [{ seq: 1, ts: "2026-11-08T10:00:00Z", label: "Tool: Bash", detail: null, tone: "neutral" }] } },
  }));
  render(<ActivityPanel threadId="t" />);
  const section = screen.getByRole("region", { name: "This run" });
  expect(section).toHaveTextContent("This run · 1 running");
  expect(section).toHaveTextContent("Bash");
});

it("shows nothing for a run that has no call in flight", () => {
  useThreadLogs.setState((state) => ({
    logs: { ...state.logs, t: { ...emptyLog, items: [{ ...tool, result: "ok", done: true }], timeline: [{ seq: 1, ts: "", label: "Tool: Bash", detail: null, tone: "neutral" }] } },
  }));
  render(<ActivityPanel threadId="t" />);
  expect(screen.queryByRole("region", { name: "This run" })).toBeNull();
});

it("shows active toolHeartbeat elapsed status so an in-flight tool does not look idle", () => {
  useThreadLogs.setState((state) => ({
    logs: {
      ...state.logs,
      t: {
        ...emptyLog,
        toolHeartbeat: { inFlight: 1, elapsedSecs: 130, tools: ["Bash"], at: "2026-11-08T10:02:10Z" },
      },
    },
  }));
  render(<ActivityPanel threadId="t" />);
  const section = screen.getByRole("region", { name: "This run" });
  expect(section).toHaveTextContent("Running Bash · 2 min");
});

it("counts only unfinished calls belonging to the active run, even when call IDs repeat", () => {
  const log = { ...emptyLog, items: [
    { ...tool, key: "previous", runId: "old", name: "Previous" },
    { ...tool, key: "unknown", runId: null, name: "Unscoped" },
    { ...tool, key: "returned", name: "Returned", result: "done" },
    tool,
  ] };
  useThreadLogs.setState({ logs: { t: log } });
  render(<ThisRun threadId="t" />);
  const section = screen.getByRole("region", { name: "This run" });
  expect(section).toHaveTextContent("This run · 1 running");
  expect(section).toHaveTextContent("Bash");
  expect(section).not.toHaveTextContent(/Previous|Unscoped|Returned/);
  expect(hasLiveRunWork({ ...log, items: log.items.slice(0, -1) }, thread.active_run)).toBe(false);
});

it.each([
  null,
  { ...thread.active_run!, id: "" },
  { ...thread.active_run!, thread_id: "elsewhere" },
  { ...thread.active_run!, state: "completed" as const },
  { ...thread.active_run!, ended_at: "2026-11-08T10:00:02Z" },
])("does not show calls against a missing, foreign or ended run (%j)", (active_run) => {
  useWorkspace.setState({ threads: { t: { ...thread, active_run } } });
  useThreadLogs.setState({ logs: { t: { ...emptyLog, items: [tool] } } });
  render(<ThisRun threadId="t" />);
  expect(screen.queryByRole("region", { name: "This run" })).toBeNull();
});

it("respects the recorded end before the workspace refresh arrives", () => {
  const log = { ...emptyLog, items: [tool], runs: {
    r: { startedAt: tool.ts, endedAt: "2026-11-08T10:00:02Z", outcome: "success" as const },
  } };
  useThreadLogs.setState({ logs: { t: log } });
  render(<ThisRun threadId="t" />);
  expect(screen.queryByRole("region", { name: "This run" })).toBeNull();
  expect(hasLiveRunWork(log, thread.active_run)).toBe(false);
});

it("rejects a heartbeat from an older or unscoped envelope and one before the active start", () => {
  const at = "2026-11-08T10:02:10Z";
  const log = { ...emptyLog, toolHeartbeat: { inFlight: 1, elapsedSecs: 130, tools: ["Read"], at } };
  const active = { ...thread.active_run!, started_at: tool.ts };
  for (const run_id of ["old", null, "r"]) {
    const events = [{ thread_id: "t", run_id, seq: 1, ts: at,
      event: { type: "CUSTOM" as const, name: "tool.heartbeat", value: {} } }];
    expect(hasLiveRunWork({ ...log, events }, active)).toBe(run_id === "r");
  }
  const newer = { ...active, started_at: "2026-11-08T10:03:00Z" };
  expect(hasLiveRunWork(log, newer)).toBe(false);
  useWorkspace.setState({ threads: { t: { ...thread, active_run: newer } } });
  useThreadLogs.setState({ logs: { t: { ...log, items: [{ ...tool, ts: newer.started_at }] } } });
  render(<ThisRun threadId="t" />);
  const section = screen.getByRole("region", { name: "This run" });
  expect(section).toHaveTextContent("Bash");
  expect(within(section).queryByRole("status")).toBeNull();
});

it("renders background task rows with stop controls only for stoppable running tasks and posts to the stop endpoint", async () => {
  const user = userEvent.setup();
  const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
    const url = String(input);
    if (url.includes("/api/settings/secrets/ledger")) {
      return new Response(JSON.stringify({ entries: [] }), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    }
    return new Response(null, { status: 204 });
  });
  vi.stubGlobal("fetch", fetchMock);

  useWorkspace.setState({ threads: { t: { ...thread, active_run: null } } });
  const runningStoppable: BackgroundTaskState = {
    taskId: "bg-run",
    kind: "shell",
    command: "cargo test -p orbyn-core crew::",
    cwd: "/workspace/orbyn",
    startedAt: "2026-11-08T10:00:00Z",
    state: "running",
    outputTail: "running 8 tests...",
    stoppable: true,
    elapsedSecs: 42,
  };
  const runningNonStoppable: BackgroundTaskState = {
    taskId: "bg-agent",
    kind: "agent",
    tool: "Reviewer",
    startedAt: "2026-11-08T10:00:05Z",
    state: "running",
    stoppable: false,
  };
  const failedOrphan: BackgroundTaskState = {
    taskId: "bg-dead",
    kind: "shell",
    command: "gh pr checks 3258 --watch",
    cwd: "/workspace/orbyn",
    startedAt: "2026-11-08T09:58:00Z",
    endedAt: "2026-11-08T09:58:30Z",
    state: "failed",
    reason: "Terminated without result",
    outputTail: "checking status...",
    stoppable: true,
  };

  useThreadLogs.setState((state) => ({
    logs: {
      ...state.logs,
      t: {
        ...emptyLog,
        backgroundTasks: {
          "bg-run": runningStoppable,
          "bg-agent": runningNonStoppable,
          "bg-dead": failedOrphan,
        },
      },
    },
  }));

  render(<ActivityPanel threadId="t" />);
  const section = screen.getByRole("region", { name: "Background tasks" });
  expect(section).toHaveTextContent("Background tasks · 2 running");

  const rows = within(section).getAllByRole("listitem");
  expect(rows).toHaveLength(3);

  const stoppableRow = rows.find((row) => row.textContent?.includes("cargo test -p orbyn-core crew::"))!;
  expect(stoppableRow).toHaveTextContent("Shell");
  expect(stoppableRow).toHaveTextContent("Running");
  expect(stoppableRow).toHaveTextContent("/workspace/orbyn");
  expect(stoppableRow).toHaveTextContent("running 8 tests...");
  const stopButton = within(stoppableRow).getByRole("button", { name: "Stop cargo test -p orbyn-core crew::" });

  const nonStoppableRow = rows.find((row) => row.textContent?.includes("Reviewer"))!;
  expect(nonStoppableRow).toHaveTextContent("Agent");
  expect(within(nonStoppableRow).queryByRole("button", { name: /^Stop\b/ })).toBeNull();

  const failedRow = rows.find((row) => row.textContent?.includes("gh pr checks 3258 --watch"))!;
  expect(failedRow).toHaveTextContent("Failed");
  expect(failedRow).toHaveTextContent("Terminated without result");
  expect(failedRow).toHaveTextContent("30s");
  expect(within(failedRow).queryByRole("button", { name: /^Stop\b/ })).toBeNull();

  await user.click(stopButton);
  const stopCall = fetchMock.mock.calls.find(([input]) =>
    String(input).includes("/api/threads/t/background-tasks/bg-run/stop"),
  ) as [RequestInfo | URL, RequestInit] | undefined;
  expect(stopCall).toBeDefined();
  expect(stopCall?.[1]?.method).toBe("POST");
});
