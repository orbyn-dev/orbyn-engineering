import { act, render, renderHook, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Project, Thread } from "../../../../api/types";
import type { DelegatedBotSummary } from "../../../../generated/DelegatedBotSummary";
import { useConnection } from "../../../../product/state/connection";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import * as botApi from "../../bot-faces";
import { flowApi } from "../../flow/live/api";
import { CrewHome } from "../CrewHome";
import { useCrewProfiles } from "../crewProfileStore";
import {
  PresenceReadCache,
  readPresenceBots,
  useCrewTeamPresence,
} from "../useCrewTeamPresence";

function makeProject(id: string, name: string, is_git = true): Project {
  return {
    id,
    name,
    path: `/fixture/${id}`,
    trusted: true,
    is_git,
    managed: false,
    scratch: false,
    created_at: "2026-11-01T00:00:00Z",
  };
}

function makeThread(
  id: string,
  projectId: string,
  title: string,
  overrides: Partial<Thread> = {},
): Thread {
  return {
    id,
    project_id: projectId,
    title,
    engine: "claude",
    model: null,
    cwd: `/fixture/${projectId}`,
    worktree: null,
    skill_profile: null,
    active_run: null,
    last_run_state: null,
    created_at: "2026-12-10T00:00:00Z",
    updated_at: "2026-12-11T00:00:00Z",
    scratch: false,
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
    ...overrides,
  } as Thread;
}

function makeBot(
  threadId: string,
  botId: string,
  state: DelegatedBotSummary["state"],
): DelegatedBotSummary {
  return {
    thread_id: threadId,
    bot_id: botId,
    bot_name: "Builder",
    role: "builder",
    face_shape: "hex",
    face_color: "blue",
    state,
    status_label: state === "executing" ? "Building" : "Done",
    queue_depth: 0,
  };
}

function setVisibility(state: DocumentVisibilityState): void {
  Object.defineProperty(document, "visibilityState", {
    configurable: true,
    value: state,
  });
  document.dispatchEvent(new Event("visibilitychange"));
}

describe("useCrewTeamPresence perf (#3453)", () => {
  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
    setVisibility("visible");
    useConnection.setState({ crewPreview: false, serviceDown: false, offline: false });
    useWorkspace.setState({ threads: {} });
  });

  it("narrows Zustand subscription so unrelated thread updates do not re-render or re-fetch", async () => {
    useConnection.setState({ crewPreview: true, serviceDown: false, offline: false });
    const appThread = makeThread("t-app", "p-app", "Live work");
    const otherProjectThread = makeThread("t-other", "p-other", "Other repo");
    useWorkspace.setState({
      threads: {
        [appThread.id]: appThread,
        [otherProjectThread.id]: otherProjectThread,
      },
    });

    const reader = vi.spyOn(botApi, "readCrewThreadBotsSafe").mockResolvedValue({
      status: "ok",
      data: {
        thread_id: "t-app",
        state: "dispatched",
        bots: [makeBot("t-app", "build", "executing")],
      },
    });

    let renders = 0;
    const { result } = renderHook(() => {
      renders += 1;
      return useCrewTeamPresence("p-app");
    });

    await waitFor(() => expect(result.current.sessions).toHaveLength(1));
    expect(reader).toHaveBeenCalledTimes(1);
    const rendersAfterInitial = renders;

    // Mutate an unrelated project's thread, add an archived/settled thread, and flip unread on appThread.
    act(() => {
      useWorkspace.setState((state) => ({
        threads: {
          ...state.threads,
          [otherProjectThread.id]: {
            ...otherProjectThread,
            updated_at: "2026-12-12T00:00:00Z",
          },
          "t-archived": makeThread("t-archived", "p-app", "Archived", {
            lifecycle: { ...appThread.lifecycle!, archived_at: "2026-12-11T01:00:00Z" },
          }),
          "t-settled": makeThread("t-settled", "p-app", "Settled", {
            lifecycle: { ...appThread.lifecycle!, settled_at: "2026-12-11T02:00:00Z" },
          }),
          [appThread.id]: {
            ...appThread,
            lifecycle: { ...appThread.lifecycle!, unread: true },
          },
        },
      }));
    });

    expect(renders).toBe(rendersAfterInitial);
    expect(reader).toHaveBeenCalledTimes(1);
  });

  it("caches idle and 404 threads across poll ticks, deduplicates in-flight reads, and skips settled threads", async () => {
    vi.useFakeTimers();
    useConnection.setState({ crewPreview: true, serviceDown: false, offline: false });

    const live = makeThread("t-live", "p-app", "Active task");
    const idle = makeThread("t-idle", "p-app", "Quiet task");
    const missing = makeThread("t-missing", "p-app", "No channel");
    const settled = makeThread("t-settled", "p-app", "Done task", {
      lifecycle: { ...live.lifecycle!, settled_at: "2026-12-11T05:00:00Z" },
    });
    useWorkspace.setState({
      threads: {
        [live.id]: live,
        [idle.id]: idle,
        [missing.id]: missing,
        [settled.id]: settled,
      },
    });

    const calls: string[] = [];
    vi.spyOn(botApi, "readCrewThreadBotsSafe").mockImplementation(async (id) => {
      calls.push(id);
      if (id === "t-missing") return { status: "not_found" };
      if (id === "t-idle") {
        return { status: "ok", data: { thread_id: id, state: "idle", bots: [] } };
      }
      return {
        status: "ok",
        data: { thread_id: id, state: "dispatched", bots: [makeBot(id, "build", "executing")] },
      };
    });

    renderHook(() => useCrewTeamPresence("p-app"));
    await act(async () => {
      await Promise.resolve();
    });

    // Initial tick fetches only the 3 non-settled candidates.
    expect(calls.sort()).toEqual(["t-idle", "t-live", "t-missing"]);
    expect(calls).not.toContain("t-settled");
    calls.length = 0;

    // Next 2 poll ticks (24s total): live thread refreshes, idle and 404 stay cached.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(12_000);
    });
    expect(calls).toEqual(["t-live"]);
    calls.length = 0;

    await act(async () => {
      await vi.advanceTimersByTimeAsync(12_000);
    });
    expect(calls).toEqual(["t-live"]);
    calls.length = 0;

    // Updating the idle thread's updated_at immediately invalidates its cache entry.
    act(() => {
      useWorkspace.setState((state) => ({
        threads: {
          ...state.threads,
          [idle.id]: { ...idle, updated_at: "2026-12-12T00:00:00Z" },
        },
      }));
    });
    await act(async () => {
      await Promise.resolve();
    });
    expect(calls).toContain("t-idle");
    expect(calls).not.toContain("t-missing");
  });

  it("deduplicates concurrent in-flight readPresenceBots calls sharing a cache", async () => {
    const t1 = makeThread("t-dedupe", "p-app", "Shared");
    let resolveRead!: (value: botApi.ThreadBotsReadResult) => void;
    const reader = vi.spyOn(botApi, "readCrewThreadBotsSafe").mockImplementation(
      () => new Promise<botApi.ThreadBotsReadResult>((resolve) => { resolveRead = resolve; }),
    );
    const cache = new PresenceReadCache();
    const controller = new AbortController();

    const first = readPresenceBots([t1], controller.signal, { cache });
    const second = readPresenceBots([t1], controller.signal, { cache });
    expect(reader).toHaveBeenCalledTimes(1);

    resolveRead({
      status: "ok",
      data: { thread_id: t1.id, state: "dispatched", bots: [makeBot(t1.id, "build", "executing")] },
    });
    const [a, b] = await Promise.all([first, second]);
    expect(a.bots[t1.id]).toHaveLength(1);
    expect(b.bots[t1.id]).toHaveLength(1);
  });

  it("isolates caller aborts in PresenceReadCache for both concurrent siblings and same-tick follow-up callers", async () => {
    const tSibling = makeThread("t-sibling", "p-app", "Sibling abort");
    const tFollowUp = makeThread("t-followup", "p-app", "Same-tick follow-up");
    const cache = new PresenceReadCache();

    // Case 1: Concurrent sibling caller — Caller 1 aborts, Caller 2 must still receive live bots.
    let resolveSibling!: (value: botApi.ThreadBotsReadResult) => void;
    let siblingSignal: AbortSignal | undefined;
    const reader = vi.spyOn(botApi, "readCrewThreadBotsSafe").mockImplementation((id, sig) => {
      if (id === tSibling.id) {
        siblingSignal = sig;
        return new Promise<botApi.ThreadBotsReadResult>((resolve) => {
          resolveSibling = resolve;
          sig?.addEventListener("abort", () => resolve({ status: "unavailable" }), { once: true });
        });
      }
      if (sig?.aborted) return Promise.resolve({ status: "unavailable" });
      return new Promise<botApi.ThreadBotsReadResult>((resolve) => {
        if (sig) {
          sig.addEventListener("abort", () => resolve({ status: "unavailable" }), { once: true });
        }
        queueMicrotask(() => {
          if (!sig?.aborted) {
            resolve({
              status: "ok",
              data: {
                thread_id: id,
                state: "dispatched",
                bots: [makeBot(id, "build", "executing")],
              },
            });
          }
        });
      });
    });

    const c1 = new AbortController();
    const c2 = new AbortController();
    const siblingFirst = readPresenceBots([tSibling], c1.signal, { cache });
    const siblingSecond = readPresenceBots([tSibling], c2.signal, { cache });
    expect(reader).toHaveBeenCalledTimes(1);

    c1.abort();
    expect(siblingSignal?.aborted).toBe(false);
    resolveSibling({
      status: "ok",
      data: {
        thread_id: tSibling.id,
        state: "dispatched",
        bots: [makeBot(tSibling.id, "build", "executing")],
      },
    });
    const [res1, res2] = await Promise.all([siblingFirst, siblingSecond]);
    expect(res1.bots[tSibling.id]).toBeUndefined();
    expect(res2.unavailable.size).toBe(0);
    expect(res2.bots[tSibling.id]).toHaveLength(1);

    // Case 2: Same-tick follow-up caller right after Caller 1 aborts synchronously.
    const f1 = new AbortController();
    const f2 = new AbortController();
    const followFirst = readPresenceBots([tFollowUp], f1.signal, { cache });
    f1.abort();
    const followSecond = readPresenceBots([tFollowUp], f2.signal, { cache });

    const [fRes1, fRes2] = await Promise.all([followFirst, followSecond]);
    expect(fRes1.bots[tFollowUp.id]).toBeUndefined();
    expect(fRes2.unavailable.size).toBe(0);
    expect(fRes2.bots[tFollowUp.id]).toHaveLength(1);
  });

  it("pauses polling when document is hidden, refreshes on visibilitychange, and cleans up on unmount", async () => {
    vi.useFakeTimers();
    useConnection.setState({ crewPreview: true, serviceDown: false, offline: false });
    const live = makeThread("t-vis", "p-app", "Live visibility test");
    useWorkspace.setState({ threads: { [live.id]: live } });

    const reader = vi.spyOn(botApi, "readCrewThreadBotsSafe").mockResolvedValue({
      status: "ok",
      data: {
        thread_id: live.id,
        state: "dispatched",
        bots: [makeBot(live.id, "build", "executing")],
      },
    });

    const { unmount } = renderHook(() => useCrewTeamPresence("p-app"));
    await act(async () => {
      await Promise.resolve();
    });
    expect(reader).toHaveBeenCalledTimes(1);

    // Hide the tab: advancing several poll intervals must not fire any reads.
    act(() => setVisibility("hidden"));
    await act(async () => {
      await vi.advanceTimersByTimeAsync(60_000);
    });
    expect(reader).toHaveBeenCalledTimes(1);

    // Show the tab again: immediate refresh + resumed interval polling.
    await act(async () => {
      setVisibility("visible");
      await Promise.resolve();
    });
    expect(reader).toHaveBeenCalledTimes(2);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(12_000);
    });
    expect(reader).toHaveBeenCalledTimes(3);

    // Unmount cleans up interval and visibility listener.
    unmount();
    await act(async () => {
      setVisibility("hidden");
      setVisibility("visible");
      await vi.advanceTimersByTimeAsync(24_000);
    });
    expect(reader).toHaveBeenCalledTimes(3);
  });
});

describe("CrewHome deferred Activity fetching (#3454)", () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("defers flow, activity, and background fetches on the Team tab until Activity is selected", async () => {
    const mock = installMockFetch();
    mock.reset("crew");
    window.location.hash = "#/crew/team";
    useConnection.setState({ crewPreview: true, remote: false, serviceDown: false, offline: false });
    useCrewProfiles.setState(useCrewProfiles.getInitialState(), true);
    useWorkspace.setState({
      projects: {
        data: [makeProject("p-app", "orbyn-engineering", true)],
        error: null,
        loading: false,
      },
      threads: {},
    });

    const flowCrewsSpy = vi.spyOn(flowApi, "crews");
    const flowTasksSpy = vi.spyOn(flowApi, "tasks");
    const requestedUrls: string[] = [];
    const origFetch = globalThis.fetch;
    vi.stubGlobal("fetch", async (input: RequestInfo | URL, init?: RequestInit) => {
      requestedUrls.push(String(input));
      return origFetch(input, init);
    });

    const user = userEvent.setup();
    render(<CrewHome />);

    // Wait for Team tab to settle.
    expect(screen.getByRole("tab", { name: "Team" })).toHaveAttribute("aria-selected", "true");
    await waitFor(() => expect(screen.getByRole("list", { name: "Crew team" })).toBeVisible());

    // Zero cross-tab Activity/Flow/Background requests from CrewHome while on the Team tab.
    expect(flowCrewsSpy).not.toHaveBeenCalled();
    expect(flowTasksSpy).not.toHaveBeenCalled();
    expect(
      requestedUrls.filter((url) => url.includes("/api/crew/background") && url.includes("p-app")),
    ).toEqual([]);

    // Clicking Activity immediately triggers the deferred flow, task & background fetches and syncs the badge.
    const activityTab = screen.getByRole("tab", { name: /^Activity/ });
    await user.click(activityTab);

    const list = await screen.findByRole("list", { name: "Crew activity" });
    expect(within(list).getAllByRole("listitem").length).toBeGreaterThan(0);
    expect(flowCrewsSpy).toHaveBeenCalledTimes(1);
    expect(flowTasksSpy).toHaveBeenCalled();
    expect(
      requestedUrls.some((url) => url.includes("/api/crew/background") && url.includes("p-app")),
    ).toBe(true);
    await waitFor(() => expect(activityTab).toHaveTextContent(/Activity\s*\d+/));
  });
});
