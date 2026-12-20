import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { EngineStatus, Project, Thread } from "../../../../../api/types";
import { useConnection } from "../../../../../product/state/connection";
import { useThreadLogs } from "../../../../../product/state/threadLogs";
import { useUi } from "../../../../../product/state/ui";
import { useWorkspace } from "../../../../../product/state/workspace";
import { installMockFetch, setViewportWidth } from "../../../../../test-support";
import { ThreadView } from "../../../ThreadView";

vi.mock("../../../../../product/state/threadLogs", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../../../../../product/state/threadLogs")>();
  return { ...actual, useThreadStream: () => undefined };
});

const project: Project = {
  id: "p-conn",
  name: "Atlas",
  path: "/repo/atlas",
  trusted: true,
  is_git: true,
  created_at: "2026-12-08T00:00:00Z",
  managed: false,
  scratch: false,
};

const engine = {
  id: "claude",
  name: "Claude Code",
  tier: "managed",
  installed: true,
  auth: "logged_in",
  capabilities: {
    managed: true, approvals: true, permission_modes: ["supervised"], skill_delivery: [], streaming: true,
    resume: true, mcp: true, sandbox: true, goal_control: false, decline_feedback: true,
  },
} as unknown as EngineStatus;

const thread: Thread = {
  id: "t-conn",
  project_id: "p-conn",
  title: "Remember notifications",
  engine: "claude",
  model: null,
  cwd: "/repo/atlas",
  worktree: null,
  skill_profile: null,
  active_run: null,
  last_run_state: null,
  scratch: false,
  created_at: "2026-12-08T08:00:00Z",
  updated_at: "2026-12-08T08:59:35.408251Z",
  lifecycle: {
    pinned_at: null, archived_at: null, settled_at: null, snoozed_until: null, unread: false, auto_settle: null,
    position: 0, parent_thread_id: null, relation: null, permission_mode: "supervised",
  },
};

const view = {
  thread_id: "t-conn",
  project_id: "p-conn",
  generated_at: new Date(2026, 11, 16, 11, 0).toISOString(),
  environment: { project_name: "Atlas", trusted: true, branch: "main" },
  workers: [
    { bot_id: "build", bot_name: "U2", role: "builder", group: "running", status_label: "Working", queue_depth: 0, source: "channel", worker_thread_id: "w2", last_activity_at: new Date(2026, 11, 16, 10, 41).toISOString() },
  ],
  shared_tasks: [
    { id: "T1", title: "Shared controls", kind: "work", state: "in_progress", depends_on: [], blocked_by: [], owner_bot_id: "build", owner_bot_name: "U2", verification: "pending", attempts: [] },
  ],
  background_jobs: [],
  notices: [],
};

let calls: Array<{ url: string; method: string }> = [];

beforeEach(() => {
  installMockFetch();
  const base = globalThis.fetch;
  calls = [];
  vi.stubGlobal("fetch", vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
    const method = init?.method ?? "GET";
    calls.push({ url, method });
    if (url === "/api/crew/threads/t-conn/session") return new Response(JSON.stringify(view), { status: 200 });
    return base(input, init);
  }));
  useConnection.setState({ offline: false, serviceDown: false, restarting: false, remote: false, crewPreview: true });
  useThreadLogs.setState({ logs: {}, streams: { [thread.id]: { status: "live", failure: null } }, prompts: {} });
  useWorkspace.setState({
    threads: { [thread.id]: thread },
    projects: { data: [project], loading: false, error: null },
    engines: { data: [engine], loading: false, error: null },
  });
  useUi.setState({ panelOpen: false, panelTab: null, panelAnimationMs: 0 });
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  useThreadLogs.setState({ logs: {}, streams: {}, prompts: {} });
  useConnection.setState({ offline: false, serviceDown: false, restarting: false, remote: false, crewPreview: false });
});

describe("ThreadView session panel trigger", () => {
  it("uses one panel toggle instead of dual Session and Show side panel buttons, and opens the Crew session in place", async () => {
    useConnection.setState({ crewPreview: false });
    const off = render(<ThreadView id={thread.id} />);
    expect(document.querySelector("[data-crew-session-trigger]")).toBeNull();
    expect(screen.queryByRole("button", { name: "Session" })).toBeNull();
    off.unmount();

    useConnection.setState({ crewPreview: true });
    render(<ThreadView id={thread.id} />);
    expect(screen.queryByRole("button", { name: "Session" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Session plan" })).toBeNull();
    const trigger = await screen.findByRole("button", { name: "Show side panel" });
    expect(trigger).toHaveAttribute("aria-pressed", "false");
    const user = userEvent.setup();
    await user.click(trigger);
    expect(trigger).toHaveAttribute("aria-pressed", "true");
    expect(await screen.findByRole("complementary", { name: "Session panel" })).toBeInTheDocument();
    expect(await screen.findByText("Shared controls")).toBeInTheDocument();
    expect(screen.getByText("U2 · Builder")).toBeInTheDocument();
    expect(calls.some((call) => call.method === "POST" && call.url.includes("/runs"))).toBe(false);
  });

  it("closes the session panel on Escape and returns focus to the one panel toggle", async () => {
    render(<ThreadView id={thread.id} />);
    const user = userEvent.setup();
    const trigger = await screen.findByRole("button", { name: "Show side panel" });
    await user.click(trigger);
    expect(await screen.findByRole("complementary", { name: "Session panel" })).toBeInTheDocument();
    trigger.blur();
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("complementary", { name: "Session panel" })).toBeNull());
    expect(document.activeElement).toBe(trigger);
    expect(trigger).toHaveAttribute("aria-pressed", "false");
  });

  it("opens the generic panel when Crew Preview is off and returns focus to the same toggle on Escape", async () => {
    useConnection.setState({ crewPreview: false });
    setViewportWidth(800);
    render(<ThreadView id={thread.id} />);
    const user = userEvent.setup();
    const panelToggle = await screen.findByRole("button", { name: "Show side panel" });
    await user.click(panelToggle);
    expect(await screen.findByRole("complementary", { name: "Thread context" })).toBeInTheDocument();
    panelToggle.blur();
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("complementary", { name: "Thread context" })).toBeNull());
    expect(document.activeElement).toBe(panelToggle);
  });

  it("switches from the session panel to Terminal while open and returns focus to the panel toggle", async () => {
    setViewportWidth(800);
    render(<ThreadView id={thread.id} />);
    const user = userEvent.setup();
    const panelToggle = await screen.findByRole("button", { name: "Show side panel" });
    await user.click(panelToggle);
    expect(await screen.findByRole("complementary", { name: "Session panel" })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Thread menu" }));
    await user.click(await screen.findByRole("menuitem", { name: "Terminal" }));
    expect(await screen.findByRole("complementary", { name: "Thread context" })).toBeInTheDocument();
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("complementary", { name: "Thread context" })).toBeNull());
    expect(document.activeElement).toBe(panelToggle);
  });

  it("returns focus from the panel close button to the panel toggle without rendering a duplicate close button", async () => {
    setViewportWidth(800);
    render(<ThreadView id={thread.id} />);
    const user = userEvent.setup();
    const panelToggle = await screen.findByRole("button", { name: "Show side panel" });
    await user.click(panelToggle);
    expect(await screen.findByRole("complementary", { name: "Session panel" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Close session panel" })).toBeNull();
    await user.click(screen.getByRole("button", { name: "Close side panel" }));
    await waitFor(() => expect(screen.queryByRole("complementary", { name: "Session panel" })).toBeNull());
    expect(document.activeElement).toBe(panelToggle);

    await user.click(panelToggle);
    await user.click(await screen.findByRole("button", { name: "Close side panel" }));
    await waitFor(() => expect(screen.queryByRole("complementary", { name: "Session panel" })).toBeNull());
    expect(document.activeElement).toBe(panelToggle);
  });

  it("keeps one pressed panel toggle whether the session or another panel tab is open", async () => {
    render(<ThreadView id={thread.id} />);
    const user = userEvent.setup();
    const side = await screen.findByRole("button", { name: "Show side panel" });
    expect(side).toHaveAttribute("aria-pressed", "false");
    await user.click(side);
    expect(await screen.findByRole("complementary", { name: "Session panel" })).toBeInTheDocument();
    expect(side).toHaveAttribute("aria-pressed", "true");
    await user.click(screen.getByRole("button", { name: "Thread menu" }));
    await user.click(await screen.findByRole("menuitem", { name: "Terminal" }));
    expect(await screen.findByRole("complementary", { name: "Thread context" })).toBeInTheDocument();
    expect(side).toHaveAttribute("aria-pressed", "true");
    await user.click(side);
    await waitFor(() => expect(screen.queryByRole("complementary")).toBeNull());
  });

  it("closes a maximized Session from the single toggle and exits maximize", async () => {
    useUi.setState({ panelOpen: true, panelTab: "session-panel", panelMaximized: true, panelAnimationMs: 0 });
    render(<ThreadView id={thread.id} />);
    const trigger = document.querySelector<HTMLElement>("[data-panel-toggle]");
    expect(trigger).not.toBeNull();
    fireEvent.click(trigger!);
    await waitFor(() => expect(useUi.getState().panelOpen).toBe(false));
    expect(useUi.getState().panelMaximized).toBe(false);
  });

  it("closes a maximized panel on Escape and exits maximize", async () => {
    setViewportWidth(1400);
    render(<ThreadView id={thread.id} />);
    const user = userEvent.setup();
    await user.click(await screen.findByRole("button", { name: "Show side panel" }));
    expect(await screen.findByRole("complementary", { name: "Session panel" })).toBeInTheDocument();
    fireEvent.contextMenu(screen.getByRole("tab", { name: "Session" }));
    await user.click(await screen.findByRole("menuitem", { name: "Maximise panel" }));
    expect(useUi.getState().panelMaximized).toBe(true);
    await user.keyboard("{Escape}");
    await waitFor(() => expect(useUi.getState().panelOpen).toBe(false));
    expect(useUi.getState().panelMaximized).toBe(false);
  });

  it("closes a docked right pane of any tab on Escape and returns focus to its trigger", async () => {
    useConnection.setState({ crewPreview: false });
    setViewportWidth(1400);
    render(<ThreadView id={thread.id} />);
    const user = userEvent.setup();
    const panelToggle = await screen.findByRole("button", { name: "Show side panel" });
    await user.click(panelToggle);
    expect(await screen.findByRole("complementary", { name: "Thread context" })).toBeInTheDocument();
    panelToggle.blur();
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("complementary", { name: "Thread context" })).toBeNull());
    expect(document.activeElement).toBe(panelToggle);
  });
});
