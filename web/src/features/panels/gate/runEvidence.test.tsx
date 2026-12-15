import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import type { Project } from "../../../api/types";
import type { ThreadGateStatus } from "../../../generated/ThreadGateStatus";
import { useConnection } from "../../../product/state/connection";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { useWorkspace } from "../../../product/state/workspace";
import { applyEvents, emptyLog } from "../../../product/timeline/projection";
import { installMockFetch } from "../../../test-support";
import { GatePanel } from "./GatePanel";
import { TaskGateBar } from "./TaskGateBar";
import { readRunEvidence } from "./runEvidence";

const thread = "t-invoice-fixture";
const run = "r-invoice-fixture";
const path = `/api/threads/${thread}/runs/${run}/gate`;

afterEach(() => {
  useConnection.setState({ crewPreview: false, offline: false, serviceDown: false });
  useWorkspace.setState({ threads: {} });
  useThreadLogs.setState({ logs: {} });
  vi.unstubAllGlobals();
});

it("eng2-run-gate: uses a worker's exact report, separates checks from approval and drops the result on a new run", async () => {
  const user = userEvent.setup();
  const api = installMockFetch();
  api.reset("crew-invoice");
  const worker = api.threads.find((item) => item.id === thread)!;
  useWorkspace.setState({ threads: { [thread]: worker },
    projects: { data: api.handle("GET", "/api/projects").body as Project[], error: null, loading: false },
  });
  useConnection.setState({ crewPreview: false, offline: false, serviceDown: false });
  useThreadLogs.setState({ logs: { [thread]: applyEvents(thread, emptyLog, api.events(thread, 0)) } });
  render(<><TaskGateBar threadId={thread} /><GatePanel threadId={thread} /></>);
  const gateReads = () => vi.mocked(fetch).mock.calls.map(([url]) => String(url)).filter((url) => url.endsWith("/gate"));
  expect(gateReads()).toEqual([]);
  act(() => useConnection.setState({ crewPreview: true }));
  const panel = await screen.findByRole("region", { name: "Review gate" });
  expect(gateReads()).toEqual([path]);
  expect(panel).toHaveTextContent("Checks blocked");
  expect(within(panel).getByRole("article", { name: "Review Certificate" })).toBeVisible();
  expect(panel).toHaveTextContent("Human approval and permission to merge are separate");
  expect(screen.queryByRole("button", { name: /commit|approve|cancel review/i })).toBeNull();
  expect(screen.getByRole("region", { name: "Task gate" })).toHaveTextContent("Checks blocked");
  api.fail(path, 1, 503, "unavailable", "Temporarily unavailable");
  await user.click(within(panel).getByRole("button", { name: "Refresh checks" }));
  expect(await within(panel).findByText("Couldn’t refresh checks for this attempt.")).toBeVisible();
  expect(panel).toHaveTextContent("Checks unknown");
  expect(panel).not.toHaveTextContent("a41c9e2c");
  act(() => useWorkspace.setState({ threads: { [thread]: { ...worker,
    active_run: { id: "next", thread_id: thread, state: "running", error: null, started_at: worker.updated_at, ended_at: null },
  } } }));
  expect(screen.queryByRole("region", { name: "Task gate" })).toBeNull();
  await waitFor(() => expect(gateReads().at(-1)).toBe(`/api/threads/${thread}/runs/next/gate`));
});

it("preserves stale with matching commits and refuses an unproven pass", async () => {
  const commit = "b".repeat(40);
  const check = (status: ThreadGateStatus, current: string | null, task: string | null = "task") => {
    vi.stubGlobal("fetch", vi.fn(async () => new Response(JSON.stringify({
      status, reviewed_commit: commit, current_commit: current, task_id: task,
    }), { status: 200, headers: { "Content-Type": "application/json" } })));
    return readRunEvidence(thread, undefined, run);
  };
  for (const status of ["unknown", "pending", "blocked", "passed", "stale"] as const) {
    expect(await check(status, commit)).toMatchObject({ kind: "evidence", runId: run, evidence: { status } });
  }
  expect(await check("passed", "c".repeat(40))).toMatchObject({ evidence: { status: "stale" } });
  expect(await check("passed", null)).toMatchObject({ evidence: { status: "unknown" } });
  expect(await check("unknown", null, null)).toBeNull();
});

it("does not offer a gate for an older service or an unidentified run", async () => {
  const api = installMockFetch();
  api.reset("default");
  expect(await readRunEvidence(thread)).toBeNull();
  expect(fetch).not.toHaveBeenCalled();
  expect(await readRunEvidence(thread, undefined, run)).toBeNull();
});

it("shares refreshed proof when the panel opens, the checkout changes and project access is lost", async () => {
  const api = installMockFetch();
  api.reset("crew-invoice");
  const worker = api.threads.find((item) => item.id === thread)!;
  useWorkspace.setState({ threads: { [thread]: worker },
    projects: { data: api.handle("GET", "/api/projects").body as Project[], error: null, loading: false },
  });
  useThreadLogs.setState({ logs: { [thread]: applyEvents(thread, emptyLog, api.events(thread, 0)) } });
  useConnection.setState({ crewPreview: true, offline: false, serviceDown: false });
  let status = "passed";
  const commit = "a".repeat(40);
  const original = globalThis.fetch;
  vi.stubGlobal("fetch", async (input: RequestInfo | URL, init?: RequestInit) => {
    if (String(input) !== path) return original(input, init);
    return new Response(JSON.stringify({
      status, task_id: "task-invoice", current_commit: commit, reviewed_commit: commit,
    }), { status: 200, headers: { "Content-Type": "application/json" } });
  });
  const { rerender } = render(<><TaskGateBar threadId={thread} /></>);
  expect(await screen.findByText("Checks passed")).toBeVisible();
  status = "stale";
  rerender(<><TaskGateBar threadId={thread} /><GatePanel threadId={thread} /></>);
  await waitFor(() => expect(screen.getAllByText("Checks stale")).toHaveLength(2));
  status = "blocked";
  act(() => useThreadLogs.getState().touchDiff(thread));
  await waitFor(() => expect(screen.getAllByText("Checks blocked")).toHaveLength(2));
  act(() => useWorkspace.setState({ projects: { data: [], error: null, loading: false } }));
  expect(screen.queryByRole("region", { name: "Task gate" })).toBeNull();
  expect(screen.queryByRole("region", { name: "Review gate" })).toBeNull();
});
