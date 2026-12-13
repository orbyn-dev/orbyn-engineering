import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { Thread } from "../../../api/types";
import { useWorkspace } from "../../../product/state/workspace";
import { emptyLog } from "../../../product/timeline/projection";
import type { BackgroundTaskState, ThreadItem } from "../../../product/timeline/types";
import { useThreadLogs } from "../../../product/state/threadLogs";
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
  const stopButton = within(stoppableRow).getByRole("button", { name: "Stop" });

  const nonStoppableRow = rows.find((row) => row.textContent?.includes("Reviewer"))!;
  expect(nonStoppableRow).toHaveTextContent("Agent");
  expect(within(nonStoppableRow).queryByRole("button", { name: "Stop" })).toBeNull();

  const failedRow = rows.find((row) => row.textContent?.includes("gh pr checks 3258 --watch"))!;
  expect(failedRow).toHaveTextContent("Failed");
  expect(failedRow).toHaveTextContent("Terminated without result");
  expect(failedRow).toHaveTextContent("30s");
  expect(within(failedRow).queryByRole("button", { name: "Stop" })).toBeNull();

  await user.click(stopButton);
  const stopCall = fetchMock.mock.calls.find(([input]) =>
    String(input).includes("/api/threads/t/background-tasks/bg-run/stop"),
  ) as [RequestInfo | URL, RequestInit] | undefined;
  expect(stopCall).toBeDefined();
  expect(stopCall?.[1]?.method).toBe("POST");
});
