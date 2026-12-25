import { act, cleanup, fireEvent, render, renderHook, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Project, Thread } from "../../../api/types";
import type { DelegatedBotSummary as WireDelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import type { ThreadLifecycle } from "../../../generated/ThreadLifecycle";
import { useConnection } from "../../../product/state/connection";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { readCrewThreadBotsSafe, useBotSessionFocus } from "../../crew";
import * as crewShell from "../../crew/shell";
import { installCrewShell } from "../crewShell";
import { Sidebar } from "./Sidebar";
import {
  deriveChiefState, excludeNestedSubagents,
  inferBotRole, isChiefOfStaffBot,
  isNestedSubagentThread,
  mapThreadToBotState,
  mapWireBotRole,
  mapWireBotSessionState,
  mapWireBotShape,
  mapWireDelegatedBot,
  setThreadBotsAdapter,
  useThreadBots,
  visibleParentIdsOf,
} from "./threadBots";
installCrewShell(crewShell);

const lifecycle = (patch: Partial<ThreadLifecycle> = {}): ThreadLifecycle => ({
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
  ...patch,
});

const project = (id: string, name: string): Project => ({
  id,
  name,
  path: `/code/${name.toLowerCase()}`,
  trusted: true,
  is_git: true,
  created_at: "2026-01-01T00:00:00Z",
  managed: false,
  scratch: false,
});

const NOW = Date.now();
const iso = (offsetMs: number) => new Date(NOW + offsetMs).toISOString();

const thread = (
  id: string,
  title: string,
  patch: Partial<Thread> = {},
  life: Partial<ThreadLifecycle> = {},
): Thread => ({
  id,
  project_id: "p1",
  title,
  engine: "claude",
  model: null,
  cwd: `/code/${id}`,
  worktree: null,
  skill_profile: null,
  active_run: null,
  last_run_state: "completed",
  created_at: iso(-3_600_000),
  updated_at: iso(-60_000),
  scratch: false,
  lifecycle: lifecycle(life),
  ...patch,
});

const load = (threads: Thread[], projects: Project[] = [project("p1", "orbyn-engineering")]) => {
  const byId = Object.fromEntries(threads.map((t) => [t.id, t]));
  const ids: Record<string, { data: string[]; error: null; loading: boolean }> = {};
  for (const p of projects) {
    ids[p.id] = {
      data: threads.filter((t) => t.project_id === p.id).map((t) => t.id),
      error: null,
      loading: false,
    };
  }
  useWorkspace.setState({
    projects: { data: projects, error: null, loading: false },
    threadIds: ids,
    threads: byId,
    approvals: { data: [], error: null, loading: false },
  });
};

beforeEach(() => {
  installMockFetch();
  document.elementFromPoint = () => null;
  window.location.hash = "";
  setThreadBotsAdapter(null);
  useBotSessionFocus.getState().clear();
  useConnection.setState({ remote: false, crewPreview: false });
  useUi.setState({
    projectFilter: [],
    projectFolders: false,
    workspaceLayout: "console",
    leftBarView: "threads",
    groups: {},
    confirmDelete: true,
    workingSection: true,
    multilineRows: false,
  });
});

afterEach(() => {
  setThreadBotsAdapter(null);
  useBotSessionFocus.getState().clear();
  cleanup();
});

describe("threadBots helpers", () => {
  it("infers bot roles from titles and falls back to builder", () => {
    expect(inferBotRole("Build login redirect")).toBe("builder");
    expect(inferBotRole("Implement API handler")).toBe("builder");
    expect(inferBotRole("Review diff & security gate")).toBe("reviewer");
    expect(inferBotRole("UI polish for sidebar")).toBe("designer");
    expect(inferBotRole("Verify release tests")).toBe("qa");
    expect(inferBotRole("Investigate memory leak")).toBe("researcher");
    expect(inferBotRole("Chief coordinator")).toBe("chief_of_staff");
    expect(inferBotRole("Misc task")).toBe("builder");
  });

  it("maps thread runs and failures to BotState and derives Chief state", () => {
    const running = thread("t1", "Parent", {
      active_run: {
        id: "r1",
        thread_id: "t1",
        state: "running",
        error: null,
        started_at: iso(-1000),
        ended_at: null,
      },
    });
    const waiting = thread("t2", "Waiting", {
      active_run: {
        id: "r2",
        thread_id: "t2",
        state: "awaiting_approval",
        error: null,
        started_at: iso(-1000),
        ended_at: null,
      },
    });
    const failed = thread("t3", "Failed", { last_run_state: "failed" });
    const idle = thread("t4", "Idle");

    expect(mapThreadToBotState(running)).toBe("working");
    expect(mapThreadToBotState(waiting)).toBe("waiting");
    expect(mapThreadToBotState(failed)).toBe("failed");
    expect(mapThreadToBotState(idle)).toBe("idle");

    expect(
      deriveChiefState(idle, [
        {
          id: "b1",
          parentThreadId: "t4",
          role: "builder",
          name: "Builder",
          state: "working",
          statusLabel: "Building",
        },
      ]),
    ).toBe("working");
  });

  it("identifies only subagent threads whose parent is present", () => {
    const ids = new Set(["parent"]);
    expect(
      isNestedSubagentThread(thread("s1", "Sub", {}, { relation: "subagent", parent_thread_id: "parent" }), ids),
    ).toBe(true);
    expect(
      isNestedSubagentThread(thread("s2", "Orphan", {}, { relation: "subagent", parent_thread_id: "missing" }), ids),
    ).toBe(false);
    expect(
      isNestedSubagentThread(thread("f1", "Fork", {}, { relation: "fork", parent_thread_id: "parent" }), ids),
    ).toBe(false);
    expect(
      isNestedSubagentThread(thread("side1", "Side", {}, { relation: "side", parent_thread_id: "parent" }), ids),
    ).toBe(false);
  });
});

describe("sidebar nested bots and Chief of Staff rows", () => {
  it("renders a 16px Chief of Staff BotFace on every thread without a chevron when no bots are delegated", () => {
    load([thread("t1", "Calendar feed token"), thread("t2", "Sync state model")]);
    render(<Sidebar route={{ name: "home" }} />);
    const row1 = screen.getByRole("link", { name: /^Calendar feed token/ });
    const row2 = screen.getByRole("link", { name: /^Sync state model/ });
    expect(row1.querySelector(".sb-bot-face svg")).not.toBeNull();
    expect(row2.querySelector(".sb-bot-face svg")).not.toBeNull();
    expect(document.querySelector(".sb-thread-chv")).toBeNull();
    expect(document.querySelector(".sb-nbots")).toBeNull();
    expect(screen.queryByText("Bots")).toBeNull();
    expect(screen.queryByRole("link", { name: "Chief of Staff" })).toBeNull();
  });

  function botSource() {
    const rows = Object.values(useWorkspace.getState().threads);
    return renderHook(() => useThreadBots(rows, true));
  }

  it("shows the parent once and keeps fork and orphan subagents top-level", () => {
    const run = {
      id: "r1",
      thread_id: "sub-build",
      state: "running" as const,
      error: null,
      started_at: iso(-2000),
      ended_at: null,
    };
    load([
      thread("parent", "Fix login redirect"),
      thread("sub-build", "Builder", { active_run: run }, { relation: "subagent", parent_thread_id: "parent" }),
      thread("sub-review", "Reviewer", {}, { relation: "subagent", parent_thread_id: "parent" }),
      thread("fork-1", "Alternative login", {}, { relation: "fork", parent_thread_id: "parent" }),
      thread("orphan-sub", "Orphan worker", {}, { relation: "subagent", parent_thread_id: "gone" }),
    ]);

    render(<Sidebar route={{ name: "home" }} />);

    const parentItem = document.querySelector<HTMLElement>('li[data-thread-item="parent"]')!;
    expect(parentItem).toHaveAttribute("data-has-bots", "true");
    expect(parentItem.querySelector(":scope > a.thread-row")).not.toBeNull();
    expect(parentItem.querySelector("button.sb-thread-chv, .sb-nbots")).toBeNull();

    expect(document.querySelector('li[data-thread-item="sub-build"]')).toBeNull();
    expect(document.querySelector('li[data-thread-item="sub-review"]')).toBeNull();
    expect(screen.getByRole("link", { name: /^Alternative login/ })).toBeVisible();
    expect(screen.getByRole("link", { name: /^Orphan worker/ })).toBeVisible();
  });

  it("clears an externally focused bot only on normal navigation to its parent", () => {
    load([thread("t1", "Fix login redirect")]);
    useBotSessionFocus.getState().focus({ id: "bot-1", role: "builder", label: "Builder", threadId: "t1", state: "working" });
    render(<Sidebar route={{ name: "thread", id: "t1" }} />);
    const parent = screen.getByRole("link", { name: /^Fix login redirect/ });
    fireEvent.click(parent, { metaKey: true });
    expect(useBotSessionFocus.getState().focused?.id).toBe("bot-1");
    fireEvent.click(parent);
    expect(useBotSessionFocus.getState().focused).toBeNull();
  });
  it("keeps subagents under settled, snoozed, and archived parents excluded from flat top-level rows (NoSidebarSpam)", () => {
    const a = thread("a", "Top thread");
    const b = thread("b", "Child subagent", {}, { relation: "subagent", parent_thread_id: "a" });
    const c = thread("c", "Grandchild subagent", {}, { relation: "subagent", parent_thread_id: "b" });
    const settledParent = thread("settled-p", "Settled parent", {}, { settled_at: iso(-1000) });
    const settledSub = thread(
      "settled-sub",
      "Crew @build",
      {},
      { relation: "subagent", parent_thread_id: "settled-p" },
    );
    const snoozedParent = thread("snoozed-p", "Snoozed parent", {}, { snoozed_until: iso(600_000) });
    const snoozedSub = thread(
      "snoozed-sub",
      "Crew @review",
      {},
      { relation: "subagent", parent_thread_id: "snoozed-p" },
    );
    const archivedParent = thread("archived-p", "Archived parent", {}, { archived_at: iso(-5000) });
    const archivedSub = thread(
      "archived-sub",
      "Crew @research",
      {},
      { relation: "subagent", parent_thread_id: "archived-p" },
    );
    // Even after the archived parent is no longer in the non-archived list, Crew @bot children stay suppressed.
    const orphanedCrewSub = thread(
      "orphan-crew-sub",
      "Crew @build",
      {},
      { relation: "subagent", parent_thread_id: "archived-gone" },
    );

    const all = [
      a,
      b,
      c,
      settledParent,
      settledSub,
      snoozedParent,
      snoozedSub,
      archivedParent,
      archivedSub,
      orphanedCrewSub,
    ];
    const parentIds = visibleParentIdsOf(all);
    expect(parentIds.has("a")).toBe(true);
    expect(parentIds.has("b")).toBe(false);
    expect(parentIds.has("settled-p")).toBe(false);
    expect(parentIds.has("snoozed-p")).toBe(false);
    expect(parentIds.has("archived-p")).toBe(false);

    const filtered = excludeNestedSubagents(
      {
        pinned: [],
        active: [a, b, c, settledSub, snoozedSub, archivedSub, orphanedCrewSub],
        working: [],
        snoozed: [snoozedParent],
        settled: [settledParent],
      },
      all,
    );
    expect(filtered.active.map((t) => t.id)).toEqual(["a"]);

    load(all);
    render(<Sidebar route={{ name: "home" }} />);
    expect(document.querySelector('li[data-thread-item="b"]')).toBeNull();
    expect(document.querySelector('li[data-thread-item="c"]')).toBeNull();
    expect(document.querySelector('li[data-thread-item="settled-sub"]')).toBeNull();
    expect(document.querySelector('li[data-thread-item="snoozed-sub"]')).toBeNull();
    expect(document.querySelector('li[data-thread-item="archived-sub"]')).toBeNull();
    expect(document.querySelector('li[data-thread-item="orphan-crew-sub"]')).toBeNull();
  });

  it("clears bot focus when the focused parent thread is removed", async () => {
    load([thread("t1", "Fix login redirect"), thread("t2", "Other")]);
    useBotSessionFocus.getState().focus({
      id: "bot-1",
      role: "builder",
      label: "Builder",
      threadId: "t1",
      state: "working",
    });

    const view = render(<Sidebar route={{ name: "thread", id: "t1" }} />);
    expect(useBotSessionFocus.getState().focused?.id).toBe("bot-1");

    load([thread("t2", "Other")]);
    view.rerender(<Sidebar route={{ name: "home" }} />);
    await waitFor(() => {
      expect(useBotSessionFocus.getState().focused).toBeNull();
    });
  });

  it("resets overlayState across crewPreview true -> false -> true and avoids refetching on identical scoped arrays", async () => {
    let resolveSecond!: (value: Response) => void;
    let crewCalls = 0;
    const baseFetch = globalThis.fetch;
    vi.stubGlobal(
      "fetch",
      vi.fn((input: string, init?: RequestInit) => {
        if (input.startsWith("/api/crew/threads/")) {
          return Promise.resolve(new Response(JSON.stringify({ code: "not_found" }), { status: 404 }));
        }
        if (input.startsWith("/api/crew/flow/crews")) {
          crewCalls += 1;
          if (crewCalls === 1) {
            return Promise.resolve(
              new Response(
                JSON.stringify({
                  crews: [{ id: "t1", label: "Crew Builder", tasks: 1, finished: 0, updated_at: iso(0) }],
                  next_offset: null,
                }),
                { status: 200, headers: { "content-type": "application/json" } },
              ),
            );
          }
          return new Promise<Response>((resolve) => {
            resolveSecond = resolve;
          });
        }
        return baseFetch(input, init);
      }),
    );

    const t1 = thread("t1", "Fix login redirect");
    useConnection.setState({ crewPreview: true });
    const { result, rerender } = renderHook(
      ({ items, preview }: { items: Thread[]; preview: boolean }) => useThreadBots(items, preview),
      { initialProps: { items: [t1], preview: true } },
    );

    await waitFor(() => {
      expect(result.current.byThread.get("t1")?.map((b) => b.name)).toEqual(["Crew Builder"]);
    });
    expect(crewCalls).toBe(1);

    // Re-allocated array with identical requestKey must not re-fetch.
    rerender({ items: [t1], preview: true });
    await act(async () => {
      await Promise.resolve();
    });
    expect(crewCalls).toBe(1);

    // Toggle crewPreview true -> false -> true: stale overlayState must not flash before second fetch resolves.
    rerender({ items: [t1], preview: false });
    expect(result.current.byThread.get("t1")).toBeUndefined();

    rerender({ items: [t1], preview: true });
    expect(result.current.byThread.get("t1")).toBeUndefined();
    await waitFor(() => {
      expect(crewCalls).toBe(2);
    });

    resolveSecond(
      new Response(JSON.stringify({ crews: [], next_offset: null }), {
        status: 200,
        headers: { "content-type": "application/json" },
      }),
    );
    await act(async () => {
      await Promise.resolve();
    });
    expect(result.current.byThread.get("t1")).toBeUndefined();
  });

  it("keeps setup out of project folders and routes to Crew through Work", async () => {
    useUi.setState({ projectFolders: true });
    setThreadBotsAdapter({
      read: () => ({
        byThread: new Map(),
        unconfiguredProjects: new Set(["p1"]),
      }),
    });
    load([thread("t1", "Calendar feed token")], [project("p1", "orbyn-planner")]);

    const view = render(<Sidebar route={{ name: "home" }} />);
    await act(async () => {
      await Promise.resolve();
    });
    expect(screen.queryByRole("link", { name: "Set up team for orbyn-planner" })).toBeNull();

    useConnection.setState({ crewPreview: true });
    view.rerender(<Sidebar route={{ name: "home" }} />);
    expect(screen.queryByRole("link", { name: /Set up team/ })).toBeNull();
    expect(screen.getByRole("link", { name: "Crew" })).toBeVisible();
  });

  it("makes zero /api/crew/* requests when crewPreview is false", async () => {
    load([thread("t1", "Fix login redirect")]);
    render(<Sidebar route={{ name: "home" }} />);
    await waitFor(() => {
      const crewCalls = vi.mocked(fetch).mock.calls.filter(([url]) => String(url).includes("/api/crew"));
      expect(crewCalls).toHaveLength(0);
    });
    expect(await readCrewThreadBotsSafe("t1")).toEqual({ status: "unavailable" });
    expect(vi.mocked(fetch).mock.calls.filter(([url]) => String(url).includes("/api/crew"))).toHaveLength(0);
  });

  it("maps wire roles, shapes, session states, and DelegatedBotSummary records", () => {
    expect(mapWireBotRole("builder")).toBe("builder");
    expect(mapWireBotRole("reviewer")).toBe("reviewer");
    expect(mapWireBotRole("designer")).toBe("designer");
    expect(mapWireBotRole("tester")).toBe("qa");
    expect(mapWireBotRole("researcher")).toBe("researcher");
    expect(mapWireBotRole("architect")).toBe("custom");
    expect(mapWireBotRole("custom")).toBe("custom");

    expect(mapWireBotShape("diamond")).toBe("diamond");
    expect(mapWireBotShape("hex")).toBe("hex");
    expect(mapWireBotShape("squircle")).toBe("squircle");
    expect(mapWireBotShape("arch")).toBe("shield");
    expect(mapWireBotShape("pill")).toBe("block");
    expect(mapWireBotShape("circle")).toBe("cloud");

    expect(mapWireBotSessionState("executing")).toEqual({ state: "working", muted: false });
    expect(mapWireBotSessionState("acquiring")).toEqual({ state: "thinking", muted: false });
    expect(mapWireBotSessionState("compacting")).toEqual({ state: "compacting", muted: false });
    expect(mapWireBotSessionState("paused")).toEqual({ state: "waiting", muted: false });
    expect(mapWireBotSessionState("queued")).toEqual({ state: "idle", muted: true });
    expect(mapWireBotSessionState("dormant")).toEqual({ state: "idle", muted: true });
    expect(mapWireBotSessionState("retired")).toBeNull();

    const makeWire = (patch: Partial<WireDelegatedBotSummary>): WireDelegatedBotSummary => ({
      thread_id: "t1",
      bot_id: "bot-1",
      bot_name: "Builder",
      role: "builder",
      face_shape: "pill",
      face_color: "#2563eb",
      state: "executing",
      status_label: "Building",
      active_task_id: null,
      queue_depth: 0,
      ...patch,
    });

    const qaBot = mapWireDelegatedBot("t1", makeWire({ bot_id: "bot-qa", bot_name: "QA", role: "tester", state: "paused", status_label: "Waiting on you" }));
    expect(qaBot).toEqual({
      id: "bot-qa",
      parentThreadId: "t1",
      threadId: "t1",
      role: "qa", faceStyle: "mochi",
      name: "QA",
      state: "waiting",
      statusLabel: "Waiting on you",
      muted: false,
    });
    expect(qaBot?.shape).toBeUndefined();
    expect(qaBot?.color).toBeUndefined();

    const architectBot = mapWireDelegatedBot(
      "t1",
      makeWire({
        bot_id: "bot-arch",
        bot_name: " ",
        role: "architect",
        face_shape: "arch",
        face_color: " #0ea5e9 ",
        state: "queued",
        status_label: "",
      }),
    );
    expect(architectBot).toEqual({
      id: "bot-arch",
      parentThreadId: "t1",
      threadId: "t1",
      role: "custom", faceStyle: "mochi",
      name: "custom",
      state: "idle",
      statusLabel: "Queued",
      muted: true,
      shape: "shield",
      color: "#0ea5e9",
    });

    const customBot = mapWireDelegatedBot(
      "t1",
      makeWire({
        bot_id: "bot-custom",
        bot_name: "SecOps",
        role: "custom",
        face_shape: "circle",
        face_color: "#ef4444",
        state: "dormant",
        status_label: "",
        thread_id: "",
      }),
    );
    expect(customBot).toEqual({
      id: "bot-custom",
      parentThreadId: "t1",
      threadId: null,
      role: "custom", faceStyle: "mochi",
      name: "SecOps",
      state: "idle",
      statusLabel: "Idle",
      muted: true,
      shape: "cloud",
      color: "#ef4444",
    });

    expect(mapWireDelegatedBot("t1", makeWire({ state: "retired" }))).toBeNull();

    const withWorker = mapWireDelegatedBot("t1", makeWire({ worker_thread_id: " w-123 " }));
    expect(withWorker?.workerThreadId).toBe("w-123");
    const withExactWorker = mapWireDelegatedBot("t1", makeWire({ worker_thread_id: "w-123" }));
    expect(withExactWorker?.workerThreadId).toBe("w-123");
    expect(mapWireDelegatedBot("t1", makeWire({ face_style: "ahoge" }))?.faceStyle).toBe("ahoge");
    for (const blank of [undefined, null, "", "   "] as const) {
      const bot = mapWireDelegatedBot("t1", makeWire({ worker_thread_id: blank }));
      expect(bot).not.toBeNull(); expect("workerThreadId" in bot!).toBe(false);
    }
  });

  it("maps wire dormant state with Failed/Error status_label to failed and unmuted, preserving idle for Done", () => {
    const base: WireDelegatedBotSummary = {
      thread_id: "t1",
      bot_id: "bot-research",
      bot_name: "Researcher",
      role: "researcher",
      face_shape: "diamond",
      face_color: "#0ea5e9",
      state: "dormant",
      status_label: "Failed",
      active_task_id: null,
      queue_depth: 0,
    };
    expect(mapWireDelegatedBot("t1", base)).toMatchObject({
      state: "failed",
      muted: false,
      statusLabel: "Failed",
    });
    expect(mapWireDelegatedBot("t1", { ...base, status_label: "Error: timeout" })).toMatchObject({
      state: "failed",
      muted: false,
      statusLabel: "Error: timeout",
    });
    expect(mapWireDelegatedBot("t1", { ...base, status_label: "Done" })).toMatchObject({
      state: "idle",
      muted: true,
      statusLabel: "Done",
    });
    expect(
      mapWireDelegatedBot("t1", { ...base, status_label: "", last_error: "Token expired" }),
    ).toMatchObject({
      state: "failed",
      muted: false,
      statusLabel: "Failed",
    });
    expect(
      mapWireDelegatedBot("t1", {
        ...base,
        state: "executing",
        status_label: "Waiting on approval",
      }),
    ).toMatchObject({
      state: "waiting",
      muted: false,
      statusLabel: "Waiting on approval",
    });
    expect(
      mapWireDelegatedBot("t1", {
        ...base,
        state: "queued",
        status_label: "Queued · waiting on write lease",
      }),
    ).toMatchObject({
      state: "idle",
      muted: true,
      statusLabel: "Queued · waiting on write lease",
    });
  });

  it("renders live GET /api/crew/threads/{id}/bots responses with status_label, custom shape/color, and setup_gate", async () => {
    const baseFetch = globalThis.fetch;
    vi.stubGlobal(
      "fetch",
      vi.fn((input: string, init?: RequestInit) => {
        if (input === "/api/crew/threads/t1/bots") {
          return Promise.resolve(
            new Response(
              JSON.stringify({
                thread_id: "t1",
                state: "setup_gate",
                bots: [
                  {
                    thread_id: "t1",
                    bot_id: "bot-build",
                    bot_name: "Builder",
                    role: "builder",
                    face_shape: "pill",
                    face_color: "#2563eb",
                    state: "executing",
                    status_label: "Patching API",
                    active_task_id: "task-1",
                    queue_depth: 0,
                  },
                  {
                    thread_id: "t1",
                    bot_id: "bot-arch",
                    bot_name: "Architect",
                    role: "architect",
                    face_shape: "arch",
                    face_color: "#8b5cf6",
                    state: "acquiring",
                    status_label: "Planning schema",
                    active_task_id: null,
                    queue_depth: 1,
                  },
                  {
                    thread_id: "t1",
                    bot_id: "bot-old",
                    bot_name: "Retired",
                    role: "reviewer",
                    face_shape: "squircle",
                    face_color: "#10b981",
                    state: "retired",
                    status_label: "Retired",
                    active_task_id: null,
                    queue_depth: 0,
                  },
                ],
              }),
              { status: 200, headers: { "content-type": "application/json" } },
            ),
          );
        }
        if (input.startsWith("/api/crew/flow/crews")) {
          return Promise.resolve(
            new Response(JSON.stringify({ crews: [], next_offset: null }), {
              status: 200,
              headers: { "content-type": "application/json" },
            }),
          );
        }
        return baseFetch(input, init);
      }),
    );

    useUi.setState({ projectFolders: true });
    useConnection.setState({ crewPreview: true });
    load([thread("t1", "Fix login redirect")], [project("p1", "orbyn-planner")]);

    const { result } = botSource();
    await waitFor(() => expect(result.current.byThread.get("t1")).toHaveLength(2));
    expect(result.current.byThread.get("t1")).toEqual(expect.arrayContaining([
      expect.objectContaining({ name: "Builder", statusLabel: "Patching API" }),
      expect.objectContaining({ name: "Architect", statusLabel: "Planning schema", color: "#8b5cf6" }),
    ]));
    expect(result.current.unconfiguredProjects.has("p1")).toBe(true);
  });

  it("deduplicates by bot.id preferring live channel bot over matching subagent entry", async () => {
    const baseFetch = globalThis.fetch;
    vi.stubGlobal(
      "fetch",
      vi.fn((input: string, init?: RequestInit) => {
        if (input === "/api/crew/threads/parent/bots") {
          return Promise.resolve(
            new Response(
              JSON.stringify({
                thread_id: "parent",
                state: "dispatched",
                bots: [
                  {
                    thread_id: "parent",
                    bot_id: "sub-build",
                    bot_name: "Live Builder",
                    role: "builder",
                    face_shape: "pill",
                    face_color: "#2563eb",
                    state: "paused",
                    status_label: "Waiting on review",
                    active_task_id: null,
                    queue_depth: 0,
                  },
                ],
              }),
              { status: 200, headers: { "content-type": "application/json" } },
            ),
          );
        }
        if (input.startsWith("/api/crew/flow/crews")) {
          return Promise.resolve(
            new Response(JSON.stringify({ crews: [], next_offset: null }), {
              status: 200,
              headers: { "content-type": "application/json" },
            }),
          );
        }
        return baseFetch(input, init);
      }),
    );

    useConnection.setState({ crewPreview: true });
    const items = [
      thread("parent", "Fix login redirect"),
      thread("sub-build", "Stale Subagent", {}, { relation: "subagent", parent_thread_id: "parent" }),
      thread("sub-qa", "QA Subagent", {}, { relation: "subagent", parent_thread_id: "parent" }),
    ];

    const { result } = renderHook(() => useThreadBots(items, true));

    await waitFor(() => {
      expect(result.current.byThread.get("parent")?.map((b) => b.name)).toEqual(["Live Builder", "QA Subagent"]);
    });
    expect(result.current.byThread.get("parent")?.[0]?.statusLabel).toBe("Waiting on review");
  });

  it("deduplicates live delegated bot with worker_thread_id against matching subagent child thread in sidebar", async () => {
    const baseFetch = globalThis.fetch;
    vi.stubGlobal(
      "fetch",
      vi.fn((input: string, init?: RequestInit) => {
        if (input === "/api/crew/threads/parent/bots") {
          return Promise.resolve(
            new Response(
              JSON.stringify({
                thread_id: "parent",
                state: "dispatched",
                bots: [
                  {
                    thread_id: "parent",
                    bot_id: "bot-research",
                    bot_name: "Researcher",
                    role: "researcher",
                    face_shape: "diamond",
                    face_color: "#0ea5e9",
                    state: "dormant",
                    status_label: "Failed",
                    active_task_id: null,
                    queue_depth: 0,
                    worker_thread_id: "t-child",
                  },
                ],
              }),
              { status: 200, headers: { "content-type": "application/json" } },
            ),
          );
        }
        if (input.startsWith("/api/crew/flow/crews")) {
          return Promise.resolve(
            new Response(JSON.stringify({ crews: [], next_offset: null }), {
              status: 200,
              headers: { "content-type": "application/json" },
            }),
          );
        }
        return baseFetch(input, init);
      }),
    );

    useConnection.setState({ crewPreview: true });
    load([
      thread("parent", "Crew run"),
      thread("t-child", "Crew @research", { last_run_state: "failed" }, { relation: "subagent", parent_thread_id: "parent" }),
    ]);

    render(<Sidebar route={{ name: "home" }} />);

    expect(screen.queryByRole("group", { name: /Delegated bots/ })).toBeNull();
    const parentRow = document.querySelector<HTMLElement>('li[data-thread-item="parent"] > a.thread-row')!;
    await waitFor(() => expect(parentRow.querySelector(".sb-bot-face .bf-root")).toHaveAttribute("data-state", "failed"));
    expect(document.getElementById("thread-row-details-parent")).toHaveTextContent("Delegated bot failed");
  });

  it("deduplicates live delegated bot without worker_thread_id against Crew @mention subagent of matching explicit role", async () => {
    const baseFetch = globalThis.fetch;
    vi.stubGlobal(
      "fetch",
      vi.fn((input: string, init?: RequestInit) => {
        if (input === "/api/crew/threads/parent/bots") {
          return Promise.resolve(
            new Response(
              JSON.stringify({
                thread_id: "parent",
                state: "dispatched",
                bots: [
                  {
                    thread_id: "parent",
                    bot_id: "bot-research",
                    bot_name: "Researcher",
                    role: "researcher",
                    face_shape: "diamond",
                    face_color: "#0ea5e9",
                    state: "dormant",
                    status_label: "Failed",
                    active_task_id: null,
                    queue_depth: 0,
                    worker_thread_id: null,
                  },
                ],
              }),
              { status: 200, headers: { "content-type": "application/json" } },
            ),
          );
        }
        if (input.startsWith("/api/crew/flow/crews")) {
          return Promise.resolve(
            new Response(JSON.stringify({ crews: [], next_offset: null }), {
              status: 200,
              headers: { "content-type": "application/json" },
            }),
          );
        }
        return baseFetch(input, init);
      }),
    );

    useConnection.setState({ crewPreview: true });
    load([
      thread("parent", "Crew run"),
      thread("t-child", "Crew @research", { last_run_state: "failed" }, { relation: "subagent", parent_thread_id: "parent" }),
    ]);

    const { result } = botSource();
    await waitFor(() => expect(result.current.byThread.get("parent")).toMatchObject([{ name: "Researcher", state: "failed" }]));
  });

  it("does not suppress unrecognized Crew @custom mention subagent behind a Builder live bot", async () => {
    const baseFetch = globalThis.fetch;
    vi.stubGlobal(
      "fetch",
      vi.fn((input: string, init?: RequestInit) => {
        if (input === "/api/crew/threads/parent/bots") {
          return Promise.resolve(
            new Response(
              JSON.stringify({
                thread_id: "parent",
                state: "dispatched",
                bots: [
                  {
                    thread_id: "parent",
                    bot_id: "bot-build",
                    bot_name: "Builder",
                    role: "builder",
                    face_shape: "pill",
                    face_color: "#2563eb",
                    state: "executing",
                    status_label: "Building",
                    active_task_id: null,
                    queue_depth: 0,
                  },
                ],
              }),
              { status: 200, headers: { "content-type": "application/json" } },
            ),
          );
        }
        if (input.startsWith("/api/crew/flow/crews")) {
          return Promise.resolve(
            new Response(JSON.stringify({ crews: [], next_offset: null }), {
              status: 200,
              headers: { "content-type": "application/json" },
            }),
          );
        }
        return baseFetch(input, init);
      }),
    );

    useConnection.setState({ crewPreview: true });
    load([
      thread("parent", "Crew run"),
      thread("t-custom", "Crew @secops", { last_run_state: "failed" }, { relation: "subagent", parent_thread_id: "parent" }),
    ]);

    const { result } = botSource();
    await waitFor(() => expect(result.current.byThread.get("parent")?.map(bot => bot.name).sort()).toEqual(["Builder", "Crew @secops"]));
  });

  it("normalizes Crew @research subagent to Researcher when live delegated bots endpoint returns empty", async () => {
    let botsCalled = 0;
    const baseFetch = globalThis.fetch;
    vi.stubGlobal(
      "fetch",
      vi.fn((input: string, init?: RequestInit) => {
        if (input === "/api/crew/threads/parent/bots") {
          botsCalled += 1;
          return Promise.resolve(
            new Response(JSON.stringify({ thread_id: "parent", state: "idle", bots: [] }), {
              status: 200,
              headers: { "content-type": "application/json" },
            }),
          );
        }
        if (input.startsWith("/api/crew/flow/crews")) {
          return Promise.resolve(
            new Response(JSON.stringify({ crews: [], next_offset: null }), {
              status: 200,
              headers: { "content-type": "application/json" },
            }),
          );
        }
        return baseFetch(input, init);
      }),
    );

    useConnection.setState({ crewPreview: true });
    load([
      thread("parent", "Crew run"),
      thread("t-child", "Crew @research", { last_run_state: "failed" }, { relation: "subagent", parent_thread_id: "parent" }),
    ]);

    const { result } = botSource();
    await waitFor(() => expect(botsCalled).toBe(1));
    expect(result.current.byThread.get("parent")).toMatchObject([
      { id: "research", name: "Researcher", state: "failed", workerThreadId: "t-child" },
    ]);
  });

  it("does not let sibling subagents or numeric FlowCrewRow placeholders suppress normalized Crew @mention subagents", async () => {
    const baseFetch = globalThis.fetch;
    vi.stubGlobal(
      "fetch",
      vi.fn((input: string, init?: RequestInit) => {
        if (input === "/api/crew/threads/p1/bots") {
          return Promise.resolve(
            new Response(JSON.stringify({ thread_id: "p1", state: "idle", bots: [] }), {
              status: 200,
              headers: { "content-type": "application/json" },
            }),
          );
        }
        if (input === "/api/crew/threads/p2/bots") {
          return Promise.resolve(
            new Response(
              JSON.stringify({
                thread_id: "p2",
                state: "dispatched",
                bots: [
                  {
                    thread_id: "p2",
                    bot_id: "bot-build",
                    bot_name: "Builder",
                    role: "builder",
                    face_shape: "pill",
                    face_color: "#2563eb",
                    state: "executing",
                    status_label: "Building",
                    active_task_id: null,
                    queue_depth: 0,
                  },
                ],
              }),
              { status: 200, headers: { "content-type": "application/json" } },
            ),
          );
        }
        if (input.startsWith("/api/crew/flow/crews")) {
          return Promise.resolve(
            new Response(
              JSON.stringify({
                crews: [{ id: "p1", label: "Crew Builder", tasks: 1, finished: 0, updated_at: iso(0) }],
                next_offset: null,
              }),
              { status: 200, headers: { "content-type": "application/json" } },
            ),
          );
        }
        return baseFetch(input, init);
      }),
    );

    useConnection.setState({ crewPreview: true });
    load([
      thread("p1", "Thread One"),
      thread("sub1", "Research auth", {}, { relation: "subagent", parent_thread_id: "p1" }),
      thread("sub2", "Crew @research", { last_run_state: "completed" }, { relation: "subagent", parent_thread_id: "p1" }),
      thread("sub3", "Crew @build", { last_run_state: "completed" }, { relation: "subagent", parent_thread_id: "p1" }),
      thread("p2", "Thread Two"),
    ]);

    const { result } = botSource();
    await waitFor(() => expect(result.current.byThread.get("p2")?.some(bot => bot.name.includes("Builder"))).toBe(true));
    expect(result.current.byThread.get("p1")?.map(bot => bot.name)).toEqual(expect.arrayContaining(["Research auth", "Researcher", "Builder"]));
  });

  it("does not abort remaining /api/crew/threads/*/bots reads on a per-thread 404 and falls back cleanly", async () => {
    const botCalls: string[] = [];
    const baseFetch = globalThis.fetch;
    vi.stubGlobal(
      "fetch",
      vi.fn((input: string, init?: RequestInit) => {
        if (input === "/api/crew/threads/t1/bots") {
          botCalls.push(input);
          return Promise.resolve(new Response(JSON.stringify({ code: "not_found", message: "Not found" }), { status: 404 }));
        }
        if (input === "/api/crew/threads/t2/bots") {
          botCalls.push(input);
          return Promise.resolve(
            new Response(
              JSON.stringify({
                thread_id: "t2",
                state: "idle",
                bots: [
                  {
                    thread_id: "t2",
                    bot_id: "review",
                    bot_name: "Reviewer",
                    role: "reviewer",
                    face_shape: "hex",
                    face_color: "#22C55E",
                    state: "dormant",
                    status_label: "Done",
                    active_task_id: null,
                    queue_depth: 0,
                    worker_thread_id: "w-t2-rev",
                  },
                ],
              }),
              { status: 200, headers: { "content-type": "application/json" } },
            ),
          );
        }
        if (input === "/api/crew/threads/t3/bots") {
          botCalls.push(input);
          return Promise.resolve(new Response(JSON.stringify({ code: "not_found", message: "Not found" }), { status: 404 }));
        }
        if (input.startsWith("/api/crew/flow/crews")) {
          return Promise.resolve(
            new Response(
              JSON.stringify({
                crews: [{ id: "t1", label: "Flow Reviewer", tasks: 1, finished: 0, updated_at: iso(0) }],
                next_offset: null,
              }),
              { status: 200, headers: { "content-type": "application/json" } },
            ),
          );
        }
        return baseFetch(input, init);
      }),
    );

    useConnection.setState({ crewPreview: true });
    const items = [
      thread("t1", "Thread 1", { updated_at: iso(-1000) }),
      thread("t2", "Thread 2", { updated_at: iso(-2000) }),
      thread("t3", "Thread 3", { updated_at: iso(-3000) }),
      thread("s3", "Sub Builder", {}, { relation: "subagent", parent_thread_id: "t3" }),
    ];

    const { result } = renderHook(() => useThreadBots(items, true));

    await waitFor(() => {
      expect(result.current.byThread.get("t1")?.map((b) => b.name)).toEqual(["Flow Reviewer"]);
      expect(result.current.byThread.get("t2")?.map((b) => b.name)).toEqual(["Reviewer"]);
    });
    expect(result.current.byThread.get("t3")?.map((b) => b.name)).toEqual(["Sub Builder"]);
    expect(botCalls).toHaveLength(3);
  });

  it("caps live bot requests at 12 and prioritizes active_run threads", async () => {
    const botCalls: string[] = [];
    const baseFetch = globalThis.fetch;
    vi.stubGlobal(
      "fetch",
      vi.fn((input: string, init?: RequestInit) => {
        const match = /^\/api\/crew\/threads\/([^/]+)\/bots$/.exec(input);
        if (match) {
          const id = decodeURIComponent(match[1]!);
          botCalls.push(id);
          return Promise.resolve(
            new Response(JSON.stringify({ thread_id: id, state: "idle", bots: [] }), {
              status: 200,
              headers: { "content-type": "application/json" },
            }),
          );
        }
        if (input.startsWith("/api/crew/flow/crews")) {
          return Promise.resolve(
            new Response(JSON.stringify({ crews: [], next_offset: null }), {
              status: 200,
              headers: { "content-type": "application/json" },
            }),
          );
        }
        return baseFetch(input, init);
      }),
    );

    useConnection.setState({ crewPreview: true });
    const items: Thread[] = Array.from({ length: 15 }, (_, i) => {
      const id = `t${i + 1}`;
      const isActive = i >= 12; // older updated_at, but active_run !== null so must be prioritized
      return thread(id, `Thread ${i + 1}`, {
        updated_at: iso(-i * 10_000),
        active_run: isActive
          ? {
              id: `run-${id}`,
              thread_id: id,
              state: "running",
              error: null,
              started_at: iso(-1000),
              ended_at: null,
            }
          : null,
      });
    });

    renderHook(() => useThreadBots(items, true));

    await waitFor(() => {
      expect(botCalls).toHaveLength(12);
    });
    expect(botCalls).toContain("t13");
    expect(botCalls).toContain("t14");
    expect(botCalls).toContain("t15");
    expect(botCalls).not.toContain("t10");
    expect(botCalls).not.toContain("t11");
    expect(botCalls).not.toContain("t12");
  });

  it("skips numeric-task Flow fallback rows when live /api/crew/threads/{id}/bots entries exist", async () => {
    const baseFetch = globalThis.fetch;
    vi.stubGlobal(
      "fetch",
      vi.fn((input: string, init?: RequestInit) => {
        if (input === "/api/crew/threads/t1/bots") {
          return Promise.resolve(
            new Response(
              JSON.stringify({
                thread_id: "t1",
                state: "dispatched",
                bots: [
                  {
                    thread_id: "t1",
                    bot_id: "bot-build",
                    bot_name: "Builder",
                    role: "builder",
                    face_shape: "pill",
                    face_color: "#2563eb",
                    state: "executing",
                    status_label: "Building",
                    active_task_id: null,
                    queue_depth: 0,
                  },
                ],
              }),
              { status: 200, headers: { "content-type": "application/json" } },
            ),
          );
        }
        if (input.startsWith("/api/crew/flow/crews")) {
          return Promise.resolve(
            new Response(
              JSON.stringify({
                crews: [{ id: "t1", label: "Crew Builder", tasks: 2, finished: 0, updated_at: iso(0) }],
                next_offset: null,
              }),
              { status: 200, headers: { "content-type": "application/json" } },
            ),
          );
        }
        return baseFetch(input, init);
      }),
    );

    useConnection.setState({ crewPreview: true });
    const { result } = renderHook(() => useThreadBots([thread("t1", "Build OAuth")], true));

    await waitFor(() => {
      expect(result.current.byThread.get("t1")?.map((b) => b.id)).toEqual(["bot-build"]);
    });
  });

  it("does not re-fetch /bots or /flow/crews when updated_at bumps on the already-top active thread", async () => {
    let botCalls = 0;
    let crewCalls = 0;
    const baseFetch = globalThis.fetch;
    vi.stubGlobal(
      "fetch",
      vi.fn((input: string, init?: RequestInit) => {
        if (input === "/api/crew/threads/t1/bots" || input === "/api/crew/threads/t2/bots") {
          botCalls += 1;
          return Promise.resolve(
            new Response(JSON.stringify({ thread_id: "t1", state: "idle", bots: [] }), {
              status: 200,
              headers: { "content-type": "application/json" },
            }),
          );
        }
        if (input.startsWith("/api/crew/flow/crews")) {
          crewCalls += 1;
          return Promise.resolve(
            new Response(JSON.stringify({ crews: [], next_offset: null }), {
              status: 200,
              headers: { "content-type": "application/json" },
            }),
          );
        }
        return baseFetch(input, init);
      }),
    );

    const run = {
      id: "r1",
      thread_id: "t1",
      state: "running" as const,
      error: null,
      started_at: iso(-5000),
      ended_at: null,
    };
    const t1 = thread("t1", "Active top thread", { active_run: run, updated_at: iso(-4000) });
    const t2 = thread("t2", "Second thread", { updated_at: iso(-10_000) });
    useConnection.setState({ crewPreview: true });

    const { rerender } = renderHook(
      ({ items }: { items: Thread[] }) => useThreadBots(items, true),
      { initialProps: { items: [t1, t2] } },
    );

    await waitFor(() => {
      expect(botCalls).toBe(2);
      expect(crewCalls).toBe(1);
    });

    // Streaming updated_at bump on already-top active thread t1 must not re-fire /bots or /flow/crews.
    rerender({ items: [{ ...t1, updated_at: iso(-1000) }, t2] });
    await act(async () => {
      await Promise.resolve();
    });
    expect(botCalls).toBe(2);
    expect(crewCalls).toBe(1);

    // Structural change (title or run state) still refreshes immediately.
    rerender({ items: [{ ...t1, updated_at: iso(0), title: "Renamed active top thread" }, t2] });
    await waitFor(() => {
      expect(botCalls).toBe(4);
      expect(crewCalls).toBe(2);
    });
  });

  it("excludes chief_of_staff subagent threads, adapter entries, and Chief of Staff wire bots from nested child rows while keeping specialist roles", async () => {
    expect(inferBotRole("Chief coordinator")).toBe("chief_of_staff");
    expect(isChiefOfStaffBot({ role: "chief_of_staff", id: "x", name: "Coord" })).toBe(true);
    expect(isChiefOfStaffBot({ role: "custom", id: "chief", name: "Lead" })).toBe(true);
    expect(isChiefOfStaffBot({ role: "custom", id: "x", name: " Chief_of_Staff " })).toBe(true);
    expect(isChiefOfStaffBot({ role: "builder", id: "b1", name: "Builder" })).toBe(false);

    // 1. Subagent threads + adapter entries
    setThreadBotsAdapter({
      read: () => ({
        byThread: new Map([
          [
            "parent",
            [
              {
                id: "chief-adapter",
                parentThreadId: "parent",
                role: "chief_of_staff",
                name: "Chief of Staff",
                state: "working",
                statusLabel: "Coordinating",
              },
              {
                id: "custom-chief",
                parentThreadId: "parent",
                role: "custom",
                name: "chief-of-staff",
                state: "idle",
                statusLabel: "Idle",
              },
              {
                id: "bot-research",
                parentThreadId: "parent",
                role: "researcher",
                name: "Researcher",
                state: "working",
                statusLabel: "Researching",
              },
              {
                id: "bot-design",
                parentThreadId: "parent",
                role: "designer",
                name: "Designer",
                state: "working",
                statusLabel: "Designing",
              },
              {
                id: "bot-qa",
                parentThreadId: "parent",
                role: "qa", faceStyle: "mochi",
                name: "QA",
                state: "working",
                statusLabel: "Testing",
              },
            ],
          ],
        ]),
        unconfiguredProjects: new Set(),
      }),
    });

    load([
      thread("parent", "Fix login redirect"),
      thread("sub-chief", "Chief coordinator", {}, { relation: "subagent", parent_thread_id: "parent" }),
      thread("sub-build", "Builder", {}, { relation: "subagent", parent_thread_id: "parent" }),
      thread("sub-review", "Reviewer", {}, { relation: "subagent", parent_thread_id: "parent" }),
    ]);

    const view = botSource();
    await waitFor(() => {
      const names = view.result.current.byThread.get("parent")?.map(bot => bot.name);
      expect(names).toEqual(expect.arrayContaining(["Builder", "Reviewer", "Researcher", "Designer", "QA"]));
      expect(names?.some(name => name.includes("Chief"))).toBe(false);
    });
    view.unmount();

    // 2. Wire bots from /api/crew/threads/{id}/bots
    setThreadBotsAdapter(null);
    const baseFetch = globalThis.fetch;
    vi.stubGlobal(
      "fetch",
      vi.fn((input: string, init?: RequestInit) => {
        if (input === "/api/crew/threads/parent/bots") {
          return Promise.resolve(
            new Response(
              JSON.stringify({
                thread_id: "parent",
                state: "dispatched",
                bots: [
                  {
                    thread_id: "parent",
                    bot_id: "chief",
                    bot_name: "Chief of Staff",
                    role: "custom",
                    face_shape: "squircle",
                    face_color: "#64748b",
                    state: "executing",
                    status_label: "Coordinating",
                    active_task_id: null,
                    queue_depth: 0,
                  },
                  {
                    thread_id: "parent",
                    bot_id: "bot-build-wire",
                    bot_name: "Builder",
                    role: "builder",
                    face_shape: "pill",
                    face_color: "#2563eb",
                    state: "executing",
                    status_label: "Building",
                    active_task_id: null,
                    queue_depth: 0,
                  },
                ],
              }),
              { status: 200, headers: { "content-type": "application/json" } },
            ),
          );
        }
        if (input.startsWith("/api/crew/flow/crews")) {
          return Promise.resolve(
            new Response(JSON.stringify({ crews: [], next_offset: null }), {
              status: 200,
              headers: { "content-type": "application/json" },
            }),
          );
        }
        return baseFetch(input, init);
      }),
    );

    useConnection.setState({ crewPreview: true });
    load([thread("parent", "Fix login redirect")]);
    const live = botSource();
    await waitFor(() => expect(live.result.current.byThread.get("parent")?.map(bot => bot.name)).toEqual(["Builder"]));
  });

  it("keeps stale-while-revalidating live overlay bots without flashing back to fallback rows during refetch", async () => {
    let resolveSecond!: (value: Response) => void;
    let botCalls = 0;
    const baseFetch = globalThis.fetch;
    vi.stubGlobal(
      "fetch",
      vi.fn((input: string, init?: RequestInit) => {
        if (input === "/api/crew/threads/parent/bots") {
          botCalls += 1;
          if (botCalls === 1) {
            return Promise.resolve(
              new Response(
                JSON.stringify({
                  thread_id: "parent",
                  state: "dispatched",
                  bots: [
                    {
                      thread_id: "parent",
                      bot_id: "review",
                      bot_name: "Reviewer",
                      role: "reviewer",
                      face_shape: "hex",
                      face_color: "#22C55E",
                      state: "executing",
                      status_label: "Working · git diff",
                      active_task_id: "task-1",
                      queue_depth: 0,
                      worker_thread_id: "w-rev",
                    },
                  ],
                }),
                { status: 200, headers: { "content-type": "application/json" } },
              ),
            );
          }
          return new Promise<Response>((resolve) => {
            resolveSecond = resolve;
          });
        }
        if (input.startsWith("/api/crew/flow/crews")) {
          return Promise.resolve(
            new Response(JSON.stringify({ crews: [], next_offset: null }), {
              status: 200,
              headers: { "content-type": "application/json" },
            }),
          );
        }
        return baseFetch(input, init);
      }),
    );

    const parent = thread("parent", "Audit sidebar");
    const worker = thread(
      "w-rev",
      "Crew @review",
      { last_run_state: null },
      { relation: "subagent", parent_thread_id: "parent" },
    );
    useConnection.setState({ crewPreview: true });

    const { result, rerender } = renderHook(
      ({ items }: { items: Thread[] }) => useThreadBots(items, true),
      { initialProps: { items: [parent, worker] } },
    );

    await waitFor(() => {
      expect(result.current.byThread.get("parent")?.[0]?.statusLabel).toBe("Working · git diff");
    });

    // Trigger a thread state change that starts a background /bots refetch: must keep live status with zero flash!
    rerender({ items: [{ ...parent, title: "Audit sidebar (updated)" }, worker] });
    expect(result.current.byThread.get("parent")?.[0]).toMatchObject({
      id: "review",
      name: "Reviewer",
      statusLabel: "Working · git diff",
    });

    await waitFor(() => expect(botCalls).toBe(2));
    resolveSecond(
      new Response(
        JSON.stringify({
          thread_id: "parent",
          state: "idle",
          bots: [
            {
              thread_id: "parent",
              bot_id: "review",
              bot_name: "Reviewer",
              role: "reviewer",
              face_shape: "hex",
              face_color: "#22C55E",
              state: "dormant",
              status_label: "Done",
              active_task_id: null,
              queue_depth: 0,
              worker_thread_id: "w-rev",
            },
          ],
        }),
        { status: 200, headers: { "content-type": "application/json" } },
      ),
    );
    await waitFor(() => {
      expect(result.current.byThread.get("parent")?.[0]?.statusLabel).toBe("Done");
    });
  });

  it("counts running work once in its own project folder", () => {
    useUi.setState({ projectFolders: true });
    const run = {
      id: "r1",
      thread_id: "t-work",
      state: "running" as const,
      error: null,
      started_at: iso(-5000),
      ended_at: null,
    };
    load(
      [
        thread("t-work", "Running task", { project_id: "p1", active_run: run }),
        thread("t-settled", "Older settled", { project_id: "p3" }, { settled_at: iso(-10_000) }),
      ],
      [project("p1", "orbyn-engineering"), project("p2", "empty-repo"), project("p3", "settled-repo")],
    );

    render(<Sidebar route={{ name: "home" }} />);

    const engToggle = screen.getByRole("button", { name: /orbyn-engineering/ });
    expect(engToggle.querySelector(".group-count")).toHaveTextContent("1");
    if (engToggle.getAttribute("aria-expanded") === "false") fireEvent.click(engToggle);
    expect(screen.getAllByRole("link", { name: /Running task/ })).toHaveLength(1);
    expect(screen.queryByRole("button", { name: /^Working/ })).toBeNull();

    // p3's thread is in Settled: folder count must be 1 (not 0) and expanding shows "1 settled".
    const settledToggle = screen.getByRole("button", { name: /settled-repo/ });
    expect(settledToggle.querySelector(".group-count")).toHaveTextContent("1");
    fireEvent.click(settledToggle);
    expect(screen.getByText("1 settled")).toBeVisible();

    // Genuinely empty p2 still shows 0 and "No threads".
    const emptyToggle = screen.getByRole("button", { name: /empty-repo/ });
    expect(emptyToggle.querySelector(".group-count")).toHaveTextContent("0");
    fireEvent.click(emptyToggle);
    expect(screen.getByText("No threads")).toBeVisible();
  });
});
