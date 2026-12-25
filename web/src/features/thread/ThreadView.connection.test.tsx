import { act, render, renderHook, screen } from "@testing-library/react";
import { Profiler } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../api/client";
import type { EngineStatus, Project, Thread } from "../../api/types";
import { useConnection } from "../../product/state/connection";
import { useThreadLogs } from "../../product/state/threadLogs";
import { useWorkspace } from "../../product/state/workspace";
import { installMockFetch } from "../../test-support";
import * as crew from "../crew";
import { clearLiveHumanStop, clearLiveHumanStopsForTest, markLiveHumanStop } from "./crew/continuity/liveStop";
import { RECONNECT_BANNER_GRACE_MS, ThreadView } from "./ThreadView";
import { isVisitedCurrent, useVisit } from "./useVisit";

vi.mock("../../product/state/threadLogs", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../../product/state/threadLogs")>();
  return {
    ...actual,
    useThreadStream: () => undefined,
  };
});

const project: Project = {
  id: "p-conn",
  name: "Conn",
  path: "/repo/conn",
  trusted: true,
  is_git: true,
  created_at: "2026-12-08T00:00:00Z",
  managed: false,
  scratch: false,
};

const claudeEngine = {
  id: "claude",
  name: "Claude Code",
  tier: "managed",
  installed: true,
  auth: "logged_in",
  capabilities: {
    managed: true,
    approvals: true,
    permission_modes: ["supervised"],
    skill_delivery: [],
    streaming: true,
    resume: true,
    mcp: true,
    sandbox: true,
    goal_control: false,
    decline_feedback: true,
  },
} as unknown as EngineStatus;

function makeThread(patch: Partial<Thread> = {}, visitedAt: string | null = null): Thread {
  return {
    id: "t-conn",
    project_id: "p-conn",
    title: "Connection test thread",
    engine: "claude",
    model: null,
    cwd: "/repo/conn",
    worktree: null,
    skill_profile: null,
    active_run: null,
    last_run_state: null,
    scratch: false,
    created_at: "2026-12-08T08:00:00Z",
    updated_at: "2026-12-08T08:59:35.408251Z",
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
      ...(visitedAt !== null ? { visited_at: visitedAt } : {}),
    },
    ...patch,
  };
}

describe("ThreadView connection grace period and visit deduplication", () => {
  beforeEach(() => {
    installMockFetch();
    vi.useFakeTimers();
    useConnection.setState({ offline: false, serviceDown: false, restarting: false, remote: false });
    useThreadLogs.setState({ logs: {}, streams: {}, prompts: {} });
  });

  afterEach(() => {
    vi.restoreAllMocks();
    vi.useRealTimers();
    clearLiveHumanStopsForTest();
    useConnection.setState({ offline: false, serviceDown: false, restarting: false, remote: false, crewPreview: false });
    useThreadLogs.setState({ logs: {}, streams: {}, prompts: {} });
  });

  it("does not mark serviceDown on transient reconnecting < RECONNECT_BANNER_GRACE_MS, and marks after sustained grace", () => {
    const t = makeThread({}, "2026-12-08T09:00:00Z");
    vi.spyOn(api, "thread").mockResolvedValue(t);
    useWorkspace.setState({
      threads: { [t.id]: t },
      projects: { data: [project], loading: false, error: null },
      engines: { data: [claudeEngine], loading: false, error: null },
    });
    useThreadLogs.setState({ streams: { [t.id]: { status: "live", failure: null } } });

    render(<ThreadView id={t.id} />);
    expect(useConnection.getState().serviceDown).toBe(false);

    // Transient <1500ms drop -> live clears timer without flashing serviceDown
    act(() => {
      useThreadLogs.getState().setStream(t.id, "reconnecting");
    });
    act(() => {
      vi.advanceTimersByTime(RECONNECT_BANNER_GRACE_MS - 1);
    });
    expect(useConnection.getState().serviceDown).toBe(false);

    act(() => {
      useThreadLogs.getState().setStream(t.id, "live");
    });
    act(() => {
      vi.advanceTimersByTime(RECONNECT_BANNER_GRACE_MS);
    });
    expect(useConnection.getState().serviceDown).toBe(false);

    // Sustained >=1500ms reconnecting marks serviceDown
    act(() => {
      useThreadLogs.getState().setStream(t.id, "reconnecting");
    });
    act(() => {
      vi.advanceTimersByTime(RECONNECT_BANNER_GRACE_MS);
    });
    expect(useConnection.getState().serviceDown).toBe(true);

    // Returning to live calls markReachable immediately
    act(() => {
      useThreadLogs.getState().setStream(t.id, "live");
    });
    expect(useConnection.getState().serviceDown).toBe(false);
  });

  it("isVisitedCurrent compares ISO timestamps safely across variable fractional seconds", () => {
    expect(isVisitedCurrent("2026-12-08T08:59:35.6723Z", "2026-12-08T08:59:35.408251Z")).toBe(true);
    expect(isVisitedCurrent("2026-12-08T08:59:35.408251Z", "2026-12-08T08:59:35.6723Z")).toBe(false);
    expect(isVisitedCurrent("2026-12-08T08:59:35.5Z", "2026-12-08T08:59:35.500Z")).toBe(true);
    expect(isVisitedCurrent(null, "2026-12-08T08:59:35Z")).toBe(false);
    expect(isVisitedCurrent("2026-12-08T08:59:35Z", undefined)).toBe(false);
  });

  it("useVisit skips redundant PATCH when visited_at >= updated_at, and patches only once when needed", async () => {
    const patchSpy = vi.spyOn(api, "patchThread").mockImplementation(async (id) =>
      makeThread({ id }, "2026-12-08T09:05:00Z"),
    );

    // Case 1: already visited -> neither 500ms timer nor unmount calls patchThread
    const already = renderHook(() =>
      useVisit("t-1", "2026-12-08T09:00:00.6723Z", "2026-12-08T08:59:35.408251Z"),
    );
    await act(async () => {
      vi.advanceTimersByTime(1000);
    });
    already.unmount();
    expect(patchSpy).not.toHaveBeenCalled();

    // Case 2: unvisited -> 500ms timer calls patchThread once; once visitedAt >= updatedAt, unmount skips
    const needed = renderHook(
      ({ visitedAt, updatedAt }: { visitedAt: string | null; updatedAt: string | undefined }) =>
        useVisit("t-2", visitedAt, updatedAt),
      {
        initialProps: {
          visitedAt: "2026-12-08T08:58:59.672308Z",
          updatedAt: "2026-12-08T08:59:35.408251Z",
        },
      },
    );
    await act(async () => {
      vi.advanceTimersByTime(500);
    });
    expect(patchSpy).toHaveBeenCalledTimes(1);
    needed.rerender({
      visitedAt: "2026-12-08T09:05:00Z",
      updatedAt: "2026-12-08T08:59:35.408251Z",
    });
    needed.unmount();
    expect(patchSpy).toHaveBeenCalledTimes(1);
  });

  it("maintains hook and render stability across loading -> loaded -> cancelled transitions without render-phase setState warnings", () => {
    const errorSpy = vi.spyOn(console, "error").mockImplementation(() => undefined);
    const onRender = vi.fn();
    useWorkspace.setState({
      threads: {},
      projects: { data: [project], loading: false, error: null },
      engines: { data: [claudeEngine], loading: false, error: null },
    });
    vi.spyOn(api, "thread").mockResolvedValue(makeThread());

    const { rerender } = render(
      <Profiler id="thread-view" onRender={onRender}>
        <ThreadView id="t-conn" />
      </Profiler>,
    );

    act(() => {
      useWorkspace.setState({
        threads: { "t-conn": makeThread({ last_run_state: "cancelled" }) },
      });
    });

    const rendersAfterLoad = onRender.mock.calls.length;
    rerender(
      <Profiler id="thread-view" onRender={onRender}>
        <ThreadView id="t-conn" />
      </Profiler>,
    );
    expect(onRender.mock.calls.length).toBe(rendersAfterLoad + 1);

    const reactSetStateErrors = errorSpy.mock.calls.filter((args) =>
      String(args[0]).includes("Cannot update a component") || String(args[0]).includes("Too many re-renders"),
    );
    expect(reactSetStateErrors).toHaveLength(0);
  });

  it("updates StoppedRunCard when markLiveHumanStop/clearLiveHumanStop fires after ThreadView mounts", async () => {
    vi.useRealTimers();
    useConnection.setState({ crewPreview: true });
    vi.spyOn(api, "thread").mockResolvedValue(makeThread({ last_run_state: "cancelled" }));
    vi.spyOn(crew, "getThreadBots").mockResolvedValue({
      thread_id: "t-conn",
      bots: [{ bot_id: "builder", bot_name: "Builder", role: "builder", state: "retired", status_label: "Stopped", stop_code: "stopped", worker_thread_id: "w-1" } as never],
      policy: { saved_policy: { mode: "continuous", version: 2 }, effective_policy: { mode: "continuous", version: 2 }, fallback: false, turn_budget: 20, chief_wake_ceiling: 4 },
      goal: null,
      goal_status: { state: "stopped", stop_code: "stopped" } as never,
    } as never);
    useWorkspace.setState({
      threads: { "t-conn": makeThread({ last_run_state: "cancelled" }) },
      projects: { data: [project], loading: false, error: null },
      engines: { data: [claudeEngine], loading: false, error: null },
    });

    render(<ThreadView id="t-conn" />);
    const card = await screen.findByRole("status", { name: "Stopped run · Changes kept" });
    expect(card).toHaveTextContent("Stop label: Stopped (");

    act(() => { markLiveHumanStop("t-conn", "builder"); });
    expect(card).toHaveTextContent("Stop label: Stopped · Stopped by you");

    act(() => { clearLiveHumanStop("t-conn", "builder"); });
    expect(card).not.toHaveTextContent("Stopped by you");
  });
});
