import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, fireEvent, render, renderHook, screen, waitFor, within } from "@testing-library/react";
import { createElement } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import type { Thread } from "../../../api/types";
import { App } from "../../../app/App";
import { useConnection } from "../../../product/state/connection";
import { useAttention } from "../../panels/terminal/attention/store";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { SidebarNav, SlimSidebar } from "./SidebarChrome";
import { setThreadBotsAdapter, useThreadBots } from "./threadBots";

let mock: MockApi;
beforeEach(() => {
  mock = installMockFetch();
  useConnection.setState({ remote: false, crewPreview: false });
  window.location.hash = "";
});

const labels = () => within(document.querySelector(".sidebar-nav") as HTMLElement).queryAllByRole("link").map((link) => link.textContent);
/**
 * The window takes focus. The app listens for it from a passive effect that runs after the Crew row is on screen, so a focus sent the
 * moment the row shows can arrive before the listener exists and be lost. Letting React flush its effects first makes the event land.
 */
const focusWindow = async () => {
  await act(async () => {});
  await act(async () => {
    window.dispatchEvent(new Event("focus"));
  });
};
const crewCalls = () => vi.mocked(fetch).mock.calls.filter(([url]) => String(url).includes("/api/crew"));

describe("the Crew row of the left bar", () => {
  it("puts Inbox and Crew at top level and collapses secondary tools into Tools & Apps", () => {
    useConnection.setState({ crewPreview: true });
    render(<SidebarNav route={{ name: "home" }} />);
    expect(labels().slice(0, 2)).toEqual([expect.stringMatching(/^Inbox/), "Crew"]);
    fireEvent.click(screen.getByRole("button", { name: "Tools & Apps" }));
    const names = labels();
    expect(names[0]).toMatch(/^Inbox/);
    expect(screen.getByRole("link", { name: /^Inbox/ }).getAttribute("href")).toMatch(/^#\/crew\/inbox/);
    expect(names.indexOf("Crew")).toBe(1);
    expect(names.indexOf("Reviews")).toBe(2);
    // The crews and the Flow, Crew map and Taskboard entries under the row are Planned in the design.
    for (const planned of ["Flow", "Crew map", "Taskboard"]) expect(names).not.toContain(planned);
  });

  it("is not there while Crew Preview is off, and the shell asks no Crew route", () => {
    render(<SidebarNav route={{ name: "home" }} />);
    expect(labels()).not.toContain("Crew");
    expect(crewCalls()).toHaveLength(0);
  });

  it("is known from the info the app reads at start: on in a Crew scenario, off otherwise, with no Crew request either way", async () => {
    mock.reset("crew");
    const on = render(createElement(App));
    expect(await screen.findByRole("link", { name: /^Inbox/ })).toBeVisible();
    expect(crewCalls().filter(([url]) => String(url).includes("/api/crew/preview"))).toHaveLength(0);
    on.unmount();
    useConnection.setState({ crewPreview: false });
    mock.reset("default");
    render(createElement(App));
    await screen.findByRole("button", { name: "Tools & Apps" });
    await waitFor(() => expect(vi.mocked(fetch).mock.calls.some(([url]) => String(url).includes("/api/info"))).toBe(true));
    expect(screen.queryByRole("link", { name: /^Inbox/ })).toBeNull();
  });

  it("follows a service restarted with Crew Preview switched: the next focus reads the info again", async () => {
    mock.reset("crew");
    render(createElement(App));
    expect(await screen.findByRole("link", { name: /^Inbox/ })).toBeVisible();
    mock.reset("default");
    await focusWindow();
    await waitFor(() => expect(screen.queryByRole("link", { name: /^Inbox/ })).toBeNull());
    expect(useConnection.getState().crewPreview).toBe(false);
    mock.reset("crew");
    await focusWindow();
    expect(await screen.findByRole("link", { name: /^Inbox/ })).toBeVisible();
  });

  it("turns the Crew row off when the re-check on focus fails, and does not keep the old flag", async () => {
    mock.reset("crew");
    render(createElement(App));
    expect(await screen.findByRole("link", { name: /^Inbox/ })).toBeVisible();
    expect(useConnection.getState().crewPreview).toBe(true);
    // Other readers of the info (the quit check on focus, thread streams) draw from the same queue in no fixed order, so a short
    // queue can be spent before the re-check asks. Every read from now on fails, whoever asks first.
    mock.fail("/api/info", Number.MAX_SAFE_INTEGER);
    await focusWindow();
    await waitFor(() => expect(useConnection.getState().crewPreview).toBe(false));
    await waitFor(() => expect(screen.queryByRole("link", { name: /^Inbox/ })).toBeNull());
  });

  it("fails closed: a start whose info cannot be read shows no Crew row, and the flag stays off", async () => {
    mock.reset("crew");
    mock.fail("/api/info", 20);
    render(createElement(App));
    await waitFor(() => expect(vi.mocked(fetch).mock.calls.some(([url]) => String(url).includes("/api/info"))).toBe(true));
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(screen.queryByRole("link", { name: /^Inbox/ })).toBeNull();
    expect(useConnection.getState().crewPreview).toBe(false);
    expect(crewCalls()).toHaveLength(0);
  });

  it("keeps Crew nav, unread counts and badges out of the collapsed rail and matches the design rail metrics", async () => {
    mock.reset("crew-worker-stopped-twice");
    useConnection.setState({ crewPreview: true });
    render(<SlimSidebar route={{ name: "home" }} />);
    await act(async () => { await Promise.resolve(); });
    const rail = screen.getByRole("navigation", { name: "Chat shortcuts" });
    expect(within(rail).queryByRole("link", { name: /Inbox/ })).toBeNull();
    expect(rail.querySelector(".fv-nav-count")).toBeNull();
    expect(within(rail).getByRole("button", { name: "Quick jump, search chats" })).toBeVisible();
    expect(within(rail).getByRole("link", { name: "New chat" })).toBeVisible();
    expect(within(rail).getByRole("link", { name: "Settings" })).toBeVisible();
    expect(crewCalls().filter(([url]) => String(url).includes("/api/crew/needs-you"))).toHaveLength(0);

    const css = readFileSync(join(process.cwd(), "src/features/workspace/sidebar/sidebarRedesign.css"), "utf8");
    for (const pattern of [
      /\.sidebar-hd-ic\s*\{[^}]*width:\s*24px;[^}]*height:\s*24px;/s,
      /\.sidebar-proj-hd\s+\.sidebar-proj-ctrls\s+\.icon-btn\s*\{[^}]*width:\s*24px;[^}]*height:\s*24px;/s,
      /\.shell\[data-nav="hidden"\]:has\(> \.sidebar-slim\)\s*\{[^}]*grid-template-columns:\s*56px minmax\(0, 1fr\);/s,
      /\.sidebar-slim\s*\{[^}]*width:\s*56px;[^}]*gap:\s*6px;/s,
      /\.sidebar-slim\s+\.nav-row\s*\{[^}]*width:\s*40px;[^}]*height:\s*40px;[^}]*min-height:\s*40px;[^}]*border-radius:\s*10px;/s,
      /\.sidebar-slim\s+\.sidebar-rail-bots\s*\{[^}]*gap:\s*4px;/s,
      /\.sidebar-slim\s+\.sidebar-rail-face\s*\{[^}]*width:\s*40px;[^}]*height:\s*40px;[^}]*border-radius:\s*10px;/s,
    ]) expect(css).toMatch(pattern);
    expect(css).not.toMatch(/\.sidebar-slim\s+\.fv-nav-count/);
  });

  it("marks SlimSidebar Settings current on settings routes and keeps closed Work disclosure inert", () => {
    const { rerender } = render(<SlimSidebar route={{ name: "home" }} />);
    expect(screen.getByRole("link", { name: "Settings" })).not.toHaveAttribute("aria-current");

    rerender(<SlimSidebar route={{ name: "settings", section: null }} />);
    expect(screen.getByRole("link", { name: "Settings" })).toHaveAttribute("aria-current", "page");

    rerender(<SidebarNav route={{ name: "home" }} />);
    const tools = screen.getByRole("button", { name: "Tools & Apps" });
    const panel = document.getElementById(tools.getAttribute("aria-controls")!)!;
    expect(tools).toHaveAttribute("aria-expanded", "false");
    expect(panel).toHaveAttribute("data-open", "false");
    expect(panel).toHaveAttribute("aria-hidden", "true");
    expect(panel).toHaveAttribute("inert");
    expect(panel.querySelector(".sidebar-ws-list")).not.toBeNull();
  });

  it("differentiates SlimSidebar shortcuts with distinct monograms and ink/warn/danger status dots only for own run state", async () => {
    const base = mock.threads[0]!;
    const mk = (id: string, title: string, updated_at: string, patch: Partial<typeof base> = {}) => ({
      ...base,
      id,
      project_id: "p-rail",
      title,
      updated_at,
      active_run: null,
      last_run_state: "completed" as const,
      lifecycle: { ...base.lifecycle!, archived_at: null, relation: null, settled_at: null },
      ...patch,
    });
    const run = mk("r1", "Fix login redirect", "2026-12-20T00:00:04Z", {
      active_run: { id: "run-1", thread_id: "r1", state: "running", error: null, started_at: "2026-12-20T00:00:04Z", ended_at: null },
    });
    const wait = mk("r2", "Fix login redirect", "2026-12-20T00:00:03Z", {
      active_run: { id: "run-2", thread_id: "r2", state: "awaiting_approval", error: null, started_at: "2026-12-20T00:00:03Z", ended_at: null },
    });
    const fail = mk("r3", "Usage cost filters", "2026-12-20T00:00:02Z", { last_run_state: "failed" });
    const idleWithBot = mk("r4", "Audit auth headers", "2026-12-20T00:00:01Z");
    useConnection.setState({ crewPreview: true });
    setThreadBotsAdapter({
      read: () => ({
        byThread: new Map([
          ["r4", [{ id: "b4", parentThreadId: "r4", role: "builder", name: "Builder", state: "working", statusLabel: "Building" }]],
        ]),
        unconfiguredProjects: new Set(),
      }),
    });
    useWorkspace.setState({
      projects: { data: [{ id: "p-rail", name: "App", path: "/app", trusted: true, is_git: true, created_at: "2026-01-01T00:00:00Z", managed: false, scratch: false }], error: null, loading: false },
      threads: { r1: run, r2: wait, r3: fail, r4: idleWithBot },
      threadIds: { "p-rail": { data: ["r1", "r2", "r3", "r4"], error: null, loading: false } },
    });
    try {
      render(<SlimSidebar route={{ name: "home" }} />);
      await act(async () => { await Promise.resolve(); });
      const rail = screen.getByRole("navigation", { name: "Chat shortcuts" });
      const links = [...rail.querySelectorAll<HTMLAnchorElement>(".sidebar-rail-face")];
      expect(links).toHaveLength(4);
      expect(new Set(links.map((link) => link.querySelector(".sidebar-rail-badge")?.textContent)).size).toBe(4);
      expect(rail.textContent).not.toMatch(/\d/);
      expect(links[0]?.querySelector(".sidebar-rail-status")).toHaveClass("tone-running");
      expect(links[1]?.querySelector(".sidebar-rail-status")).toHaveClass("tone-warn");
      expect(links[2]?.querySelector(".sidebar-rail-status")).toHaveClass("tone-danger");
      expect(links[3]?.querySelector(".sidebar-rail-status")).toBeNull();
      const css = readFileSync(join(process.cwd(), "src/features/workspace/sidebar/sidebarRedesign.css"), "utf8");
      expect(css).toMatch(/\.sidebar-slim \.sidebar-rail-status\.tone-running\s*\{\s*background:\s*var\(--color-text\);\s*\}/);
      const faceCss = readFileSync(join(process.cwd(), "src/features/crew/bot-faces/styles/babyFounder.css"), "utf8");
      expect(faceCss).toMatch(/\.sidebar-rail-face:has\(\.sidebar-rail-status\.tone-danger\) \.bf-fail-dot/);
    } finally {
      setThreadBotsAdapter(null);
    }
  });

  it("handles Unicode/numbered titles and terminal-waiting warn dots in SlimSidebar", async () => {
    const base = mock.threads[0]!;
    const mk = (id: string, title: string, updated_at: string) => ({
      ...base,
      id,
      project_id: "p-rail",
      title,
      updated_at,
      active_run: null,
      last_run_state: "completed" as const,
      lifecycle: { ...base.lifecycle!, archived_at: null, relation: null, settled_at: null },
    });
    const t1 = mk("u1", "Fix 1", "2026-12-20T00:00:04Z");
    const t2 = mk("u2", "Fix 2", "2026-12-20T00:00:03Z");
    const t3 = mk("u3", "Fix 3", "2026-12-20T00:00:02Z");
    const t4 = mk("u4", "修复登录", "2026-12-20T00:00:01Z");
    useWorkspace.setState({
      projects: { data: [{ id: "p-rail", name: "App", path: "/app", trusted: true, is_git: true, created_at: "2026-01-01T00:00:00Z", managed: false, scratch: false }], error: null, loading: false },
      threads: { u1: t1, u2: t2, u3: t3, u4: t4 },
      threadIds: { "p-rail": { data: ["u1", "u2", "u3", "u4"], error: null, loading: false } },
    });
    useAttention.getState().reset();
    useAttention.getState().receive({
      seq: 1,
      ts: "2026-12-20T00:00:05Z",
      thread_id: "u4",
      event: {
        type: "CUSTOM",
        name: "orbyn.terminal_attention",
        value: { v: 1, op: "waiting", id: "a1", terminal_id: "tm1", terminal_title: "dev", engine: "claude", kind: "yes_no", since: "2026-12-20T00:00:05Z", excerpt: ["Continue?"] },
      },
    } as never);
    try {
      render(<SlimSidebar route={{ name: "home" }} />);
      await act(async () => { await Promise.resolve(); });
      const links = [...screen.getByRole("navigation", { name: "Chat shortcuts" }).querySelectorAll<HTMLAnchorElement>(".sidebar-rail-face")];
      expect(links.map((l) => l.querySelector(".sidebar-rail-badge")?.textContent)).toEqual(["F1", "F2", "F3", "修复"]);
      expect(links[3]?.querySelector(".sidebar-rail-status")).toHaveClass("tone-warn");
    } finally {
      useAttention.getState().reset();
    }
  });

  it("batches up to 12 candidate threads into 1 bulk bots-summary request", async () => {
    const bulk: string[] = [];
    const single: string[] = [];
    const baseFetch = globalThis.fetch;
    vi.stubGlobal("fetch", vi.fn((input: string, init?: RequestInit) => {
      if (input.startsWith("/api/crew/threads/bots-summary")) {
        bulk.push(input);
        const ids = new URL(input, "http://localhost").searchParams.get("ids")?.split(",") ?? [];
        const bot = (id: string) => ({ thread_id: id, bot_id: "b1", bot_name: "Builder", role: "builder", face_shape: "pill", face_color: "#2563eb", state: "executing", status_label: "Building", active_task_id: null, queue_depth: 0 });
        const threads = Object.fromEntries(ids.map((id, i) => [id, { thread_id: id, state: i === 0 ? "dispatched" : "idle", bots: i === 0 ? [bot(id)] : [] }]));
        return Promise.resolve(new Response(JSON.stringify({ threads }), { status: 200, headers: { "content-type": "application/json" } }));
      }
      if (/^\/api\/crew\/threads\/[^/]+\/bots$/.test(input)) single.push(input);
      if (input.startsWith("/api/crew/flow/crews")) return Promise.resolve(new Response(JSON.stringify({ crews: [], next_offset: null }), { status: 200, headers: { "content-type": "application/json" } }));
      return baseFetch(input, init);
    }));
    useConnection.setState({ crewPreview: true });
    const now = new Date().toISOString();
    const items: Thread[] = Array.from({ length: 12 }, (_, i) => ({ id: `t-${i + 1}`, project_id: "p1", title: `T${i + 1}`, engine: "claude", model: "sonnet", created_at: now, updated_at: now, cwd: "/w", active_run: null, unread: false, worktree: null, skill_profile: null, last_run_state: null, scratch: false }));
    try {
      const { result } = renderHook(() => useThreadBots(items, true));
      await waitFor(() => expect(result.current.byThread.get("t-1")?.map((b) => b.name)).toEqual(["Builder"]));
      expect(bulk).toHaveLength(1);
      expect(single).toHaveLength(0);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("logs a warning when a thread bots adapter rejects without abort, and stays silent when aborted", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => undefined);
    const failure = new Error("adapter failed");
    const now = new Date().toISOString();
    const items: Thread[] = [{ id: "t-err", project_id: "p1", title: "Err", engine: "claude", model: "sonnet", created_at: now, updated_at: now, cwd: "/w", active_run: null, worktree: null, skill_profile: null, last_run_state: null, scratch: false }];
    try {
      setThreadBotsAdapter({
        read: () => Promise.reject(failure),
      });
      const first = renderHook(() => useThreadBots(items, true));
      await waitFor(() => expect(warn).toHaveBeenCalledWith("useThreadBots: adapter read failed", failure));
      first.unmount();

      warn.mockClear();
      let rejectAborted!: (reason: unknown) => void;
      setThreadBotsAdapter({
        read: () => new Promise((_, reject) => { rejectAborted = reject; }),
      });
      const second = renderHook(() => useThreadBots(items, true));
      second.unmount();
      rejectAborted(new DOMException("Aborted", "AbortError"));
      await act(async () => { await Promise.resolve(); });
      expect(warn).not.toHaveBeenCalled();
    } finally {
      setThreadBotsAdapter(null);
      warn.mockRestore();
    }
  });
});
