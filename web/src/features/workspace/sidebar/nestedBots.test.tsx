import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Project, Thread } from "../../../api/types";
import type { ThreadLifecycle } from "../../../generated/ThreadLifecycle";
import { useConnection } from "../../../product/state/connection";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { useBotSessionFocus } from "../../crew";
import { Sidebar } from "./Sidebar";
import { renderHook } from "@testing-library/react";
import {
  deriveChiefState,
  excludeNestedSubagents,
  inferBotRole,
  isNestedSubagentThread,
  mapThreadToBotState,
  setThreadBotsAdapter,
  useThreadBots,
  visibleParentIdsOf,
} from "./threadBots";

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

  it("nests subagent children under their parent thread and keeps fork and orphan subagents top-level", () => {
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
    expect(parentItem.querySelector(":scope > button.sb-thread-chv")).toHaveAttribute("aria-expanded", "true");

    const nestedGroup = within(parentItem).getByRole("group", { name: "Delegated bots for Fix login redirect" });
    expect(nestedGroup).toHaveClass("sb-nbots");
    expect(within(nestedGroup).getByRole("link", { name: /Builder/ })).toBeVisible();
    expect(within(nestedGroup).getByRole("link", { name: /Reviewer/ })).toBeVisible();

    expect(document.querySelector('li[data-thread-item="sub-build"]')).toBeNull();
    expect(document.querySelector('li[data-thread-item="sub-review"]')).toBeNull();
    expect(screen.getByRole("link", { name: /^Alternative login/ })).toBeVisible();
    expect(screen.getByRole("link", { name: /^Orphan worker/ })).toBeVisible();
  });

  it("toggles nested bots with chevron and supports ArrowLeft/ArrowRight/ArrowDown navigation", async () => {
    load([
      thread("parent", "Fix login redirect"),
      thread("sub-1", "Builder", {}, { relation: "subagent", parent_thread_id: "parent" }),
      thread("next", "Project icon picker"),
    ]);

    render(<Sidebar route={{ name: "home" }} />);

    const parentItem = document.querySelector<HTMLElement>('li[data-thread-item="parent"]')!;
    const parentLink = parentItem.querySelector<HTMLElement>(":scope > a.thread-row")!;
    const chevron = parentItem.querySelector<HTMLElement>(":scope > button.sb-thread-chv")!;
    const botBtn = parentItem.querySelector<HTMLElement>(".sb-nbot")!;

    parentLink.focus();
    fireEvent.keyDown(parentLink, { key: "ArrowRight" });
    expect(botBtn).toHaveFocus();

    fireEvent.keyDown(botBtn, { key: "ArrowLeft" });
    expect(parentLink).toHaveFocus();

    fireEvent.keyDown(parentLink, { key: "ArrowLeft" });
    expect(chevron).toHaveAttribute("aria-expanded", "false");
    expect(parentItem.querySelector(".sb-nbots")).toBeNull();

    fireEvent.keyDown(parentLink, { key: "ArrowRight" });
    expect(chevron).toHaveAttribute("aria-expanded", "true");
    const reopenedBot = parentItem.querySelector<HTMLElement>(".sb-nbot")!;
    expect(reopenedBot).toBeVisible();

    fireEvent.keyDown(parentLink, { key: "ArrowDown" });
    expect(reopenedBot).toHaveFocus();

    fireEvent.click(chevron);
    expect(chevron).toHaveAttribute("aria-expanded", "false");
  });

  it("focuses the bot session and navigates to the parent thread on bot click, and clears on parent click", async () => {
    setThreadBotsAdapter({
      read: () => ({
        byThread: new Map([
          [
            "t1",
            [
              {
                id: "bot-build",
                parentThreadId: "t1",
                threadId: "sub-t1",
                role: "builder",
                name: "Builder",
                state: "working",
                statusLabel: "Building",
              },
            ],
          ],
        ]),
        unconfiguredProjects: new Set(),
      }),
    });

    load([thread("t1", "Fix login redirect")]);
    const view = render(<Sidebar route={{ name: "thread", id: "t1" }} />);

    const botLink = await screen.findByRole("link", { name: /Builder/ });
    expect(botLink).toHaveAttribute("href", "#/threads/t1");
    let bubbledHref: string | null = null;
    const onParentClick = (e: MouseEvent) => {
      const anchor = (e.target as Element).closest("a[href]");
      bubbledHref = anchor?.getAttribute("href") ?? null;
    };
    document.addEventListener("click", onParentClick);
    try {
      fireEvent.click(botLink);
    } finally {
      document.removeEventListener("click", onParentClick);
    }
    expect(bubbledHref).toBe("#/threads/t1");

    expect(useBotSessionFocus.getState().focused?.id).toBe("bot-build");
    expect(window.location.hash).toBe("#/threads/t1");

    view.rerender(<Sidebar route={{ name: "thread", id: "t1" }} />);
    expect(screen.getByRole("link", { name: /Builder/ })).toHaveAttribute("aria-current", "true");
    const parentLink = document.querySelector<HTMLElement>('li[data-thread-item="t1"] > a.thread-row')!;
    expect(parentLink).toHaveAttribute("data-child-active", "true");

    fireEvent.click(parentLink);
    expect(useBotSessionFocus.getState().focused).toBeNull();
  });

  it("preserves bot focus on Cmd/Ctrl-click, clears data-child-active on collapse, and clears multi-select on selectBot", async () => {
    setThreadBotsAdapter({
      read: () => ({
        byThread: new Map([
          [
            "t1",
            [
              {
                id: "bot-build",
                parentThreadId: "t1",
                threadId: "sub-t1",
                role: "builder",
                name: "Builder",
                state: "waiting",
                statusLabel: "Waiting",
              },
            ],
          ],
        ]),
        unconfiguredProjects: new Set(),
      }),
    });

    load([thread("t1", "Fix login redirect"), thread("t2", "Other thread")]);
    render(<Sidebar route={{ name: "thread", id: "t1" }} />);

    const botLink = await screen.findByRole("link", { name: /Builder/ });
    const otherLink = screen.getByRole("link", { name: /^Other thread/ });
    const mod = /mac/i.test(navigator.platform) ? { metaKey: true } : { ctrlKey: true };

    fireEvent.click(otherLink, mod);
    const otherItem = document.querySelector<HTMLElement>('li[data-thread-item="t2"]')!;
    expect(otherItem).toHaveAttribute("data-selected", "true");

    fireEvent.click(botLink);
    expect(useBotSessionFocus.getState().focused?.id).toBe("bot-build");
    expect(otherItem).not.toHaveAttribute("data-selected");

    const parentItem = document.querySelector<HTMLElement>('li[data-thread-item="t1"]')!;
    const parentLink = parentItem.querySelector<HTMLElement>(":scope > a.thread-row")!;
    expect(parentLink).toHaveAttribute("data-child-active", "true");

    fireEvent.click(otherLink, mod);
    expect(otherItem).toHaveAttribute("data-selected", "true");
    expect(useBotSessionFocus.getState().focused?.id).toBe("bot-build");

    const chevron = parentItem.querySelector<HTMLElement>(":scope > button.sb-thread-chv")!;
    fireEvent.click(chevron);
    expect(parentLink).not.toHaveAttribute("data-child-active");
    expect(document.getElementById("thread-row-details-t1")).toHaveTextContent("Delegated bot waiting");

    fireEvent.click(chevron);
    expect(parentLink).toHaveAttribute("data-child-active", "true");
  });

  it("keeps 2-level grandchildren and active subagents under settled/snoozed parents visible", () => {
    const a = thread("a", "Top thread");
    const b = thread("b", "Child subagent", {}, { relation: "subagent", parent_thread_id: "a" });
    const c = thread("c", "Grandchild subagent", {}, { relation: "subagent", parent_thread_id: "b" });
    const settledParent = thread("settled-p", "Settled parent", {}, { settled_at: iso(-1000) });
    const settledSub = thread(
      "settled-sub",
      "Active under settled",
      {},
      { relation: "subagent", parent_thread_id: "settled-p" },
    );
    const snoozedParent = thread("snoozed-p", "Snoozed parent", {}, { snoozed_until: iso(600_000) });
    const snoozedSub = thread(
      "snoozed-sub",
      "Active under snoozed",
      {},
      { relation: "subagent", parent_thread_id: "snoozed-p" },
    );

    const all = [a, b, c, settledParent, settledSub, snoozedParent, snoozedSub];
    const parentIds = visibleParentIdsOf(all);
    expect(parentIds.has("a")).toBe(true);
    expect(parentIds.has("b")).toBe(false);
    expect(parentIds.has("settled-p")).toBe(false);
    expect(parentIds.has("snoozed-p")).toBe(false);

    const filtered = excludeNestedSubagents(
      { pinned: [], active: [a, b, c, settledSub, snoozedSub], working: [], snoozed: [snoozedParent], settled: [settledParent] },
      all,
    );
    expect(filtered.active.map((t) => t.id)).toEqual(["a", "c", "settled-sub", "snoozed-sub"]);

    load(all);
    render(<Sidebar route={{ name: "home" }} />);
    expect(screen.getByRole("link", { name: /^Grandchild subagent/ })).toBeVisible();
    expect(screen.getByRole("link", { name: /^Active under settled/ })).toBeVisible();
    expect(screen.getByRole("link", { name: /^Active under snoozed/ })).toBeVisible();
    expect(document.querySelector('li[data-thread-item="b"]')).toBeNull();
  });

  it("handles Arrow keys while focused on button.sb-thread-chv", () => {
    load([
      thread("parent", "Fix login redirect"),
      thread("sub-1", "Builder", {}, { relation: "subagent", parent_thread_id: "parent" }),
      thread("next", "Project icon picker"),
    ]);

    render(<Sidebar route={{ name: "home" }} />);
    const parentItem = document.querySelector<HTMLElement>('li[data-thread-item="parent"]')!;
    const parentLink = parentItem.querySelector<HTMLElement>(":scope > a.thread-row")!;
    const chevron = parentItem.querySelector<HTMLElement>(":scope > button.sb-thread-chv")!;
    const botLink = parentItem.querySelector<HTMLElement>(".sb-nbot")!;

    chevron.focus();
    fireEvent.keyDown(chevron, { key: "ArrowRight" });
    expect(botLink).toHaveFocus();

    chevron.focus();
    fireEvent.keyDown(chevron, { key: "ArrowDown" });
    expect(botLink).toHaveFocus();

    chevron.focus();
    fireEvent.keyDown(chevron, { key: "ArrowLeft" });
    expect(chevron).toHaveAttribute("aria-expanded", "false");
    expect(parentItem.querySelector(".sb-nbots")).toBeNull();

    fireEvent.keyDown(chevron, { key: "ArrowLeft" });
    expect(parentLink).toHaveFocus();

    chevron.focus();
    fireEvent.keyDown(chevron, { key: "ArrowRight" });
    expect(chevron).toHaveAttribute("aria-expanded", "true");
    expect(parentItem.querySelector(".sb-nbot")).toBeVisible();

    fireEvent.keyDown(chevron, { key: "ArrowUp" });
    expect(parentLink).toHaveFocus();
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

  it("shows Set up team under unconfigured project folders only when crewPreview is true", async () => {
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
    const setup = await screen.findByRole("link", { name: "Set up team for orbyn-planner" });
    expect(setup).toHaveAttribute("href", "#/settings/crew");
    expect(setup).toHaveTextContent("Set up team");
  });

  it("makes zero /api/crew/* requests when crewPreview is false", async () => {
    load([thread("t1", "Fix login redirect")]);
    render(<Sidebar route={{ name: "home" }} />);
    await waitFor(() => {
      const crewCalls = vi.mocked(fetch).mock.calls.filter(([url]) => String(url).includes("/api/crew"));
      expect(crewCalls).toHaveLength(0);
    });
  });
});
