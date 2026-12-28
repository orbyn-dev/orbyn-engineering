import { readFileSync } from "node:fs";
import { join } from "node:path";
import type { CSSProperties } from "react";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { EngineStatus, Project, Thread } from "../../../api/types";
import { DEFAULT_SIDEBAR_WIDTH, useUi } from "../../../product/state/ui";
import { useConnection } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import * as crewShell from "../../crew/shell";
import { installCrewShell } from "../crewShell";
import { Sidebar } from "./Sidebar";
import { SidebarRail } from "./SidebarChrome";
import { setThreadBotsAdapter } from "./threadBots";

installCrewShell(crewShell);

const flushMicrotasks = () =>
  act(async () => {
    await Promise.resolve();
    await Promise.resolve();
    await Promise.resolve();
  });

const project = (id: string, name: string): Project => ({
  id, name, path: `/code/${name}`, trusted: true, is_git: true, created_at: "2026-01-01T00:00:00Z", managed: false, scratch: false,
});
const thread = (id: string, title: string, project_id: string): Thread => ({
  id, project_id, title, engine: "claude", model: null, cwd: `/code/${id}`, worktree: null, skill_profile: null, active_run: null,
  last_run_state: "completed", created_at: "2026-01-01T00:00:00Z", updated_at: new Date().toISOString(), scratch: false,
  lifecycle: { pinned_at: null, archived_at: null, settled_at: null, snoozed_until: null, unread: false, auto_settle: null, position: 0,
    parent_thread_id: null, relation: null, permission_mode: "supervised" },
});

beforeEach(() => {
  installMockFetch();
  document.elementFromPoint = () => null;
  const threads = [thread("frame-sb-a", "Fix login redirect", "frame-sb-p1"), thread("frame-sb-b", "Usage cost filters", "frame-sb-p1")];
  useWorkspace.setState({
    projects: { data: [project("frame-sb-p1", "orbyn-engineering"), project("frame-sb-p2", "orbyn-planner")], error: null, loading: false },
    threadIds: {
      "frame-sb-p1": { data: threads.map((entry) => entry.id), error: null, loading: false },
      "frame-sb-p2": { data: [], error: null, loading: false },
    },
    threads: Object.fromEntries(threads.map((entry) => [entry.id, entry])),
    approvals: { data: [], error: null, loading: false },
  });
  useUi.setState({ workspaceLayout: "console", groups: {}, projectFilter: [], projectFolders: true, sidebarWidth: DEFAULT_SIDEBAR_WIDTH, sidebarWidthCustom: false });
});
afterEach(() => {
  setThreadBotsAdapter(null);
  useConnection.setState({ crewPreview: false });
  delete document.documentElement.dataset.windowFrame;
  cleanup();
});

it("shell-thread-row-actions: every thread row carries Snooze and Settle after its age, the open row too, and the title keeps its own span", async () => {
  render(<Sidebar route={{ name: "thread", id: "frame-sb-a" }} />);
  await flushMicrotasks();
  const open = screen.getByRole("link", { name: /Fix login redirect/ });
  expect(open).toHaveAttribute("aria-current", "page");
  for (const row of [open, screen.getByRole("link", { name: /Usage cost filters/ })]) {
    expect(within(row).getByText(/Fix login redirect|Usage cost filters/)).toHaveClass("thread-row-title");
    const rest = row.querySelector(".row-rest")!;
    const actions = row.querySelector(".row-actions")!;
    expect(rest.querySelector("time")).not.toBeNull();
    expect(rest.compareDocumentPosition(actions) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(within(row).getByRole("button", { name: /^Snooze chat:/ })).toHaveAttribute("title", "Snooze");
    expect(within(row).getByRole("button", { name: /^Settle chat:/ })).toHaveAttribute("title", "Settle");
  }
});

it("shell-project-controls: Projects get filter and add buttons, a chosen-icon or swatch per project, a New chat in project plus, and Quick jump", async () => {
  render(<Sidebar route={{ name: "thread", id: "frame-sb-a" }} />);
  await flushMicrotasks();
  const searchTrigger = screen.getByRole("button", { name: /^Quick jump, search chats$/ });
  expect(searchTrigger).toBeVisible();
  expect(searchTrigger).toHaveTextContent(/Quick jump/);
  expect(searchTrigger.getAttribute("aria-label")?.startsWith("Quick jump")).toBe(true);
  expect(screen.queryByRole("button", { name: "Search threads" })).toBeNull();
  const projectsFilter = screen.getByRole("button", { name: "Projects, filter chats by project" });
  expect(projectsFilter).toHaveTextContent("Projects");
  expect(projectsFilter.getAttribute("aria-label")?.startsWith("Projects")).toBe(true);
  const tools = projectsFilter.closest<HTMLElement>(".sidebar-proj-hd")!;
  expect(within(tools).getAllByRole("button").map((button) => button.getAttribute("aria-label"))).toEqual([
    "Projects, filter chats by project", "Active chats only", "Sidebar display options", "Add project",
  ]);
  const projCtrls = tools.querySelector<HTMLElement>(".sidebar-proj-ctrls")!;
  expect(within(projCtrls).getAllByRole("button").every((button) => button.classList.contains("native-btn") && button.classList.contains("icon-btn"))).toBe(true);
  const first = screen.getByRole("button", { name: /orbyn-engineering/ }).closest("li")!;
  expect(first.querySelector(".project-swatch")).not.toBeNull();
  expect(within(first).getByRole("link", { name: "New chat in orbyn-engineering" })).toHaveAttribute("title", "New chat in orbyn-engineering");
  const plannerToggle = screen.getByRole("button", { name: /orbyn-planner/ });
  expect(plannerToggle).toHaveAttribute("aria-expanded", "false");
  expect(plannerToggle.querySelector(".group-count")).toHaveTextContent("0");
  expect(screen.queryByText("No threads yet")).toBeNull();
  const plannerHead = plannerToggle.closest("li")!;
  expect(within(plannerHead).getByRole("link", { name: "New chat in orbyn-planner" })).toHaveAttribute("title", "New chat in orbyn-planner");
  fireEvent.click(plannerToggle);
  expect(plannerToggle).toHaveAttribute("aria-expanded", "true");
  const emptyItem = plannerHead.nextElementSibling as HTMLElement;
  expect(emptyItem).toHaveClass("folder-empty");
  expect(emptyItem).toHaveTextContent("No threads");
  expect(screen.getByRole("separator", { name: "Resize sidebar" })).toHaveAttribute("aria-valuenow", "224");
  expect(screen.getByRole("separator", { name: "Resize sidebar" })).toHaveAttribute("aria-valuemin", "180");
  expect(screen.getByRole("separator", { name: "Resize sidebar" })).toHaveAttribute("aria-valuemax", "420");
});

it("shell-sidebar-dragging: drags the rail with live preview clamped to 180–420 px, commits on pointer release, double-clicks back to 224 px", () => {
  const { container } = render(
    <div className="shell" style={{ "--sidebar-w": `${DEFAULT_SIDEBAR_WIDTH}px` } as CSSProperties}>
      <SidebarRail />
    </div>,
  );
  const shell = container.querySelector<HTMLElement>(".shell")!;
  const rail = screen.getByRole("separator", { name: "Resize sidebar" });
  rail.setPointerCapture = vi.fn();

  expect(rail).not.toHaveAttribute("data-dragging");
  fireEvent.pointerDown(rail, { pointerId: 1, clientX: 224 });
  expect(rail.setPointerCapture).toHaveBeenCalledExactlyOnceWith(1);
  expect(rail).toHaveAttribute("data-dragging", "true");

  fireEvent.pointerMove(rail, { pointerId: 1, clientX: 90 });
  expect(shell.style.getPropertyValue("--sidebar-w")).toBe("180px");
  fireEvent.pointerMove(rail, { pointerId: 1, clientX: 600 });
  expect(shell.style.getPropertyValue("--sidebar-w")).toBe("420px");
  fireEvent.pointerMove(rail, { pointerId: 1, clientX: 272 });
  expect(shell.style.getPropertyValue("--sidebar-w")).toBe("272px");
  // Note: the live width pill (.sbpill) drawn in the shell-sidebar-dragging frame is not built yet.
  expect(container.querySelector(".sbpill")).toBeNull();

  fireEvent.lostPointerCapture(rail, { pointerId: 1 });
  expect(rail).not.toHaveAttribute("data-dragging");
  expect(useUi.getState().sidebarWidth).toBe(272);
  expect(rail).toHaveAttribute("aria-valuenow", "272");

  fireEvent.dblClick(rail);
  expect(useUi.getState().sidebarWidth).toBe(224);
  expect(rail).toHaveAttribute("aria-valuenow", "224");
});

it("keeps an explicit 224px sidebar width on Windows and resets to the Windows default on double-click", () => {
  document.documentElement.dataset.windowFrame = "windows";
  render(<SidebarRail />);
  const rail = screen.getByRole("separator", { name: "Resize sidebar" });
  expect(rail).toHaveAttribute("aria-valuenow", String(DEFAULT_SIDEBAR_WIDTH));

  act(() => useUi.getState().setSidebarWidth(240));
  expect(rail).toHaveAttribute("aria-valuenow", "240");
  fireEvent.keyDown(rail, { key: "ArrowLeft" });
  expect(useUi.getState().sidebarWidth).toBe(DEFAULT_SIDEBAR_WIDTH);
  expect(useUi.getState().sidebarWidthCustom).toBe(true);
  expect(rail).toHaveAttribute("aria-valuenow", String(DEFAULT_SIDEBAR_WIDTH));

  fireEvent.dblClick(rail);
  expect(useUi.getState().sidebarWidth).toBe(DEFAULT_SIDEBAR_WIDTH);
  expect(useUi.getState().sidebarWidthCustom).toBe(false);
  expect(rail).toHaveAttribute("aria-valuenow", String(DEFAULT_SIDEBAR_WIDTH));
});

it("stacks untrusted empty project status cleanly below the project name in the sidebar", async () => {
  useWorkspace.setState({
    projects: { data: [{ ...project("frame-sb-u1", "orbyn-core"), trusted: false }], error: null, loading: false },
    threadIds: { "frame-sb-u1": { data: [], error: null, loading: false } },
    threads: {},
  });
  render(<Sidebar route={{ name: "home" }} />);
  await flushMicrotasks();
  const link = screen.getByRole("link", { name: "Review trust for orbyn-core" });
  expect(link).toHaveAttribute("data-untrusted", "true");
  const stack = link.querySelector<HTMLElement>(".empty-project-text");
  expect(stack).not.toBeNull();
  expect(within(stack!).getByText("orbyn-core")).toHaveClass("thread-row-title");
  expect(within(stack!).getByText("Not trusted")).toBeVisible();
  expect(link.querySelector(".row-status.tone-warn")).not.toBeNull();
});

const engine = (id: string, name: string, installed = true, instance_of?: string): EngineStatus => ({
  id,
  name,
  tier: "native",
  capabilities: {
    streaming: true,
    approvals: true,
    resume: true,
    mcp: true,
    sandbox: true,
    managed: true,
    skill_delivery: [],
    goal_control: true,
    decline_feedback: true,
    permission_modes: [],
    background_tasks: false,
    stop_task: false,
    steer: false,
    fork: false,
    revert: false,
  },
  installed,
  path: installed ? `/usr/local/bin/${id}` : null,
  version: installed ? "1.0.0" : null,
  auth: "logged_in",
  installer: "unknown",
  latest: null,
  support: "tested",
  update_command: null,
  manual_hint: null,
  sign_in_command: null,
  updating: false,
  problem: null,
  ...(instance_of ? { instance_of } : {}),
});

it("does not count installed providers as active and hides a disabled account destination", async () => {
  useWorkspace.setState({
    engines: {
      data: [
        engine("claude", "Claude"),
        engine("claude-work", "Claude · Work", true, "claude"),
        engine("codex", "Codex"),
        engine("gemini", "Gemini"),
        engine("cursor", "Cursor"),
        engine("aider", "Aider", false),
      ],
      error: null,
      loading: false,
    },
  });
  const { rerender } = render(<Sidebar route={{ name: "home" }} />);
  await flushMicrotasks();

  expect(screen.queryByRole("link", { name: /active engine/ })).toBeNull();
  expect(screen.queryByRole("link", { name: "Account" })).toBeNull();
  expect(screen.getByRole("link", { name: "Settings" })).toHaveAttribute("href", "#/settings");
  rerender(<Sidebar route={{ name: "pulls" }} />);
  expect(screen.queryByRole("link", { name: "Back to Chat" })).toBeNull();
  expect(screen.queryByRole("link", { name: "Back to project" })).toBeNull();
  expect(screen.getByText("Fix login redirect")).toBeVisible();
});

it("preserves the chat list and its active filter when Reviews opens", async () => {
  const running: Thread = {
    ...thread("frame-sb-run", "Running deploy", "frame-sb-p1"),
    active_run: { id: "r1", thread_id: "frame-sb-run", state: "running", error: null, started_at: new Date().toISOString(), ended_at: null },
  };
  const failed: Thread = {
    ...thread("frame-sb-fail", "Broken migration", "frame-sb-p1"),
    last_run_state: "failed",
  };
  const idle = thread("frame-sb-idle", "Finished cleanup", "frame-sb-p1");
  useWorkspace.setState({
    threadIds: {
      "frame-sb-p1": { data: [running.id, failed.id, idle.id], error: null, loading: false },
      "frame-sb-p2": { data: [], error: null, loading: false },
    },
    threads: { [running.id]: running, [failed.id]: failed, [idle.id]: idle },
  });
  useUi.setState({ workingSection: true });

  const { rerender } = render(<Sidebar route={{ name: "home" }} />);
  await flushMicrotasks();

  expect(screen.getByRole("link", { name: /Finished cleanup/ })).toBeVisible();
  expect(screen.getByRole("link", { name: /Running deploy/ })).toBeVisible();
  expect(screen.getByRole("link", { name: /Broken migration/ })).toBeVisible();

  fireEvent.click(screen.getByRole("button", { name: "Active chats only" }));
  expect(screen.getByRole("button", { name: "Active chats only" })).toHaveAttribute("aria-pressed", "true");
  expect(screen.queryByRole("link", { name: /Finished cleanup/ })).toBeNull();
  expect(screen.getByRole("link", { name: /Running deploy/ })).toBeVisible();
  expect(screen.getByRole("link", { name: /Broken migration/ })).toBeVisible();
  expect(screen.queryByRole("button", { name: /Working/ })).toBeNull();

  const tools = screen.getByRole("button", { name: "Tools & Apps" });
  expect(tools).toHaveAttribute("aria-expanded", "false");
  fireEvent.click(tools);
  expect(tools).toHaveAttribute("aria-expanded", "true");
  expect(screen.getByRole("link", { name: /^Reviews/ })).toHaveAttribute("href", "#/pulls");
  rerender(<Sidebar route={{ name: "pulls" }} />);
  expect(screen.getByRole("link", { name: /^Reviews/ })).toHaveAttribute("aria-current", "page");
  expect(screen.queryByRole("link", { name: "Back to Chat" })).toBeNull();
  for (const [name, href] of [["Usage", "#/usage"], ["Skills", "#/skills"], ["Memory", "#/memory"], ["Security review", "#/security-review"]]) {
    expect(screen.getByRole("link", { name })).toHaveAttribute("href", href);
  }
  expect(screen.getByText("Running deploy")).toBeVisible();
  expect(screen.getByRole("button", { name: "Active chats only" })).toHaveAttribute("aria-pressed", "true");
  fireEvent.click(tools);
  expect(tools).toHaveAttribute("aria-expanded", "false");
  expect(screen.queryByRole("link", { name: /^Reviews/ })).toBeNull();
});

it("opens Work and marks the current row for Usage, Skills, Memory and Security review", async () => {
  const cases: [string, { name: "usage" | "skills" | "memory" | "security-review" }][] = [
    ["Usage", { name: "usage" }], ["Skills", { name: "skills" }], ["Memory", { name: "memory" }], ["Security review", { name: "security-review" }],
  ];
  for (const [label, route] of cases) {
    const view = render(<Sidebar route={route} />);
    await flushMicrotasks();
    expect(screen.getByRole("button", { name: "Tools & Apps" })).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByRole("link", { name: label })).toHaveAttribute("aria-current", "page");
    view.unmount();
  }
});

it("Active filter omits empty project folders, keeps an idle parent with an active Crew bot, and preserves roving tabIndex when the selected thread is hidden", async () => {
  const idleSelected = thread("frame-sb-sel", "Selected idle thread", "frame-sb-p1");
  const botParent = thread("frame-sb-parent", "Parent with working bot", "frame-sb-p1");
  useWorkspace.setState({
    threadIds: {
      "frame-sb-p1": { data: [idleSelected.id, botParent.id], error: null, loading: false },
      "frame-sb-p2": { data: [], error: null, loading: false },
    },
    threads: { [idleSelected.id]: idleSelected, [botParent.id]: botParent },
  });
  setThreadBotsAdapter({
    read: () => ({
      byThread: new Map([
        [
          botParent.id,
          [{ id: "b1", parentThreadId: botParent.id, role: "builder", name: "Builder", state: "working", statusLabel: "Working" }],
        ],
      ]),
      unconfiguredProjects: new Set(),
    }),
  });

  render(<Sidebar route={{ name: "thread", id: idleSelected.id }} />);
  await flushMicrotasks();

  // Both folders render in All mode, and the selected thread owns tabIndex 0.
  expect(screen.getByRole("button", { name: /orbyn-planner/ })).toBeVisible();
  expect(screen.getByRole("link", { name: /Selected idle thread/ })).toHaveAttribute("tabindex", "0");

  fireEvent.click(screen.getByRole("button", { name: "Active chats only" }));
  // Empty project folder is omitted, idle selected thread is hidden, idle parent with active Crew bot remains and gets tabIndex 0.
  expect(screen.queryByRole("button", { name: /orbyn-planner/ })).toBeNull();
  expect(screen.queryByRole("link", { name: /Selected idle thread/ })).toBeNull();
  const visibleParent = screen.getByRole("link", { name: /Parent with working bot/ });
  expect(visibleParent).toBeVisible();
  expect(visibleParent).toHaveAttribute("tabindex", "0");
});

it("keeps focus on the active filter when showing all conversations again", async () => {
  render(<Sidebar route={{ name: "home" }} />);
  await flushMicrotasks();
  const filter = screen.getByRole("button", { name: "Active chats only" });
  filter.focus();
  fireEvent.click(filter);
  expect(filter).toHaveAttribute("aria-pressed", "true");
  fireEvent.click(filter);
  expect(filter).toHaveAttribute("aria-pressed", "false");
  expect(filter).toHaveFocus();
  expect(screen.getByText("Fix login redirect")).toBeVisible();
});


it("keeps search keyboard-accessible while the expanded tree is inert", async () => {
  const view = render(<Sidebar route={{ name: "home" }} />);
  const tree = view.container.querySelector(".sidebar-scroll")!;
  tree.scrollTop = 80;
  view.rerender(<Sidebar route={{ name: "tasks" }} inert />);
  const rail = screen.getByRole("navigation", { name: "Chat shortcuts" });
  const search = within(rail).getByRole("button", { name: "Quick jump, search chats" });
  fireEvent.click(search);
  expect(useUi.getState().palette).toBe("root");
  act(() => useUi.getState().setPalette(null));
  view.rerender(<Sidebar route={{ name: "archive" }} />);
  expect(view.container.querySelector(".sidebar-scroll")).toBe(tree);
  expect(tree.scrollTop).toBe(80);
  expect(screen.queryByRole("link", { name: "Back to Chat" })).toBeNull();
  await flushMicrotasks();
});

it("reuses project headers on an Inbox round trip while updating selection and project data", async () => {
  const drops = await import("./projectFileDrop");
  const renders = vi.spyOn(drops, "useProjectFileDrop");
  const projects = Array.from({ length: 100 }, (_, index) => project(`frame-sb-p${index + 1}`, `Project ${index + 1}`));
  useWorkspace.setState({ projects: { data: projects, error: null, loading: false } });
  try {
    const view = render(<Sidebar route={{ name: "thread", id: "frame-sb-a" }} />);
    await flushMicrotasks();
    expect(view.container.querySelectorAll(".folder-head")).toHaveLength(100);
    const row = view.container.querySelector('a[href="#/threads/frame-sb-a"]')!;
    renders.mockClear();
    view.rerender(<Sidebar route={{ name: "crew", tab: "inbox" }} />);
    expect(row).not.toHaveAttribute("aria-current");
    view.rerender(<Sidebar route={{ name: "thread", id: "frame-sb-a" }} />);
    expect(row).toHaveAttribute("aria-current", "page");
    expect(renders).not.toHaveBeenCalled();
    act(() => useWorkspace.setState({ projects: {
      data: [project("frame-sb-p1", "Renamed"), ...projects.slice(1)], error: null, loading: false,
    } }));
    await flushMicrotasks();
    expect(view.container.querySelector('a[aria-label="New chat in Renamed"]')).not.toBeNull();
    view.unmount();
  } finally {
    renders.mockRestore();
  }
});
it("keeps the collapsed rail to recent visible non-side threads with their bot faces and no badges under Crew Preview", async () => {
  installMockFetch().reset("crew-worker-stopped-twice");
  useConnection.setState({ crewPreview: true });
  const bot = (id: string, parentThreadId: string, role: "builder" | "qa", faceStyle: "peek_a_boo" | "pixel", name: string, state: "working" | "idle", statusLabel: string) =>
    ({ id, parentThreadId, role, faceStyle, name, state, statusLabel, muted: false });
  setThreadBotsAdapter({
    read: () => ({
      byThread: new Map([
        ["t1", [bot("build", "t1", "builder", "peek_a_boo", "Builder", "working", "Building")]],
        ["t2", [bot("qa", "t2", "qa", "pixel", "QA", "idle", "Done")]],
      ]),
      unconfiguredProjects: new Set(),
    }),
  });
  const seed = (id: string, title: string, p: string, updated_at: string, relation: "side" | null = null) =>
    ({ ...thread(id, title, p), updated_at, lifecycle: { ...thread(id, title, p).lifecycle!, relation } });
  useWorkspace.setState({
    projects: { data: [project("p1", "Atlas"), project("p2", "Planner")], error: null, loading: false },
    threadIds: { p1: { data: ["t1", "t2", "t-side"], error: null, loading: false }, p2: { data: ["t3"], error: null, loading: false } },
    threads: {
      t1: seed("t1", "Remember notifications", "p1", "2026-12-20T00:00:01Z"),
      t2: seed("t2", "Fix login", "p1", "2026-12-20T00:00:00Z"),
      "t-side": seed("t-side", "Side chat", "p1", "2026-12-20T00:00:02Z", "side"),
      "t-hidden": seed("t-hidden", "Hidden project chat", "p-hidden", "2026-12-20T00:00:03Z"),
      t3: seed("t3", "Planner work", "p2", "2026-12-20T00:00:04Z"),
    },
  });
  useUi.setState({ projectFilter: ["p1"] });
  render(<Sidebar route={{ name: "thread", id: "t1" }} inert />);
  await waitFor(() => expect(vi.mocked(fetch).mock.calls.some(([url]) => String(url).includes("/api/crew/needs-you"))).toBe(true));
  await flushMicrotasks();
  const rail = screen.getByRole("navigation", { name: "Chat shortcuts" });
  expect(within(rail).getByRole("link", { name: "Remember notifications" })).toHaveAttribute("aria-current", "page");
  for (const name of ["Side chat", "Hidden project chat", "Planner work", /^Inbox/] as const) expect(within(rail).queryByRole("link", { name })).toBeNull();
  expect(rail.querySelector(".fv-nav-count")).toBeNull();
  expect(rail.textContent).not.toMatch(/\d/);
  for (const [name, role, state] of [
    ["Remember notifications", "chief_of_staff", "working"],
    ["Fix login", "chief_of_staff", "idle"],
  ] as const) {
    const link = within(rail).getByRole("link", { name });
    expect(link).toHaveAttribute("title", name);
    for (const [attr, value] of [["data-role", role], ["data-state", state]] as const) {
      expect(link.querySelector(".bf-root")).toHaveAttribute(attr, value);
    }
  }
});
it("draws teammate-first rows and labels the flat conversation list Active chats", async () => {
  const row = thread("frame-sb-bot", "Keep explicit notification choices", "frame-sb-p1");
  useWorkspace.setState({
    threadIds: {
      "frame-sb-p1": { data: [row.id], error: null, loading: false },
      "frame-sb-p2": { data: [], error: null, loading: false },
    },
    threads: { [row.id]: row },
  });
  setThreadBotsAdapter({
    read: () => ({
      byThread: new Map([[row.id, [{ id: "b1", parentThreadId: row.id, role: "builder", name: "Builder", state: "working", statusLabel: "Building" }]]]),
      unconfiguredProjects: new Set(),
    }),
  });
  render(<Sidebar route={{ name: "thread", id: row.id }} />);
  await flushMicrotasks();
  const link = screen.getByRole("link", { name: /Keep explicit notification choices/ });
  expect(link).toHaveClass("teammate-row");
  expect(link.querySelector(".thread-row-title")).toHaveTextContent("Keep explicit notification choices");
  expect(link.querySelector(".thread-row-name")).toBeNull();
  expect(link).toHaveAttribute("title", expect.stringContaining("Builder · Building"));
  expect(link.querySelector(".row-rest time")).not.toBeNull();
  const face = link.querySelector(".sb-bot-face .bf-root");
  expect(face).toHaveAttribute("data-role", "chief_of_staff");
  expect(face).toHaveAttribute("data-state", "working");
  expect(face).toHaveAttribute("data-size", "24");

  cleanup();
  useUi.setState({ projectFolders: false });
  render(<Sidebar route={{ name: "home" }} />);
  await flushMicrotasks();
  expect(screen.getByText("Active chats")).toBeVisible();
  expect(screen.queryByText("Teammates")).toBeNull();
});
it("uses single-line 28px/6px sidebar rows, raised Quick jump pill, full-width Tools & Apps trigger, unpadded folder headers, and tokenized bottom fade", () => {
  const css = readFileSync(join(process.cwd(), "src/features/workspace/sidebar/sidebarRedesign.css"), "utf8");
  const layoutCss = readFileSync(join(process.cwd(), "src/features/workspace/sidebar/styles/sidebar-layout.css"), "utf8");
  const groupsCss = readFileSync(join(process.cwd(), "src/features/workspace/sidebar/styles/sidebar-groups.css"), "utf8");
  expect(css).toMatch(/\.sidebar \.teammate-row\s*\{[^}]*gap:\s*8px;[^}]*min-height:\s*28px;[^}]*padding:\s*4px 8px;[^}]*border-radius:\s*var\(--radius-sm\);/s);
  expect(css).toMatch(/\.sidebar \.teammate-row \.thread-row-body\s*\{[^}]*align-items:\s*baseline;/s);
  expect(css).toMatch(/\.sidebar \.teammate-row \.thread-row-title\s*\{[^}]*color:\s*var\(--color-text\);[^}]*font-size:\s*13px;[^}]*font-weight:\s*500;/s);
  expect(css).toMatch(/\.sidebar \.teammate-row\[data-multiline\] \.thread-row-title\s*\{\s*white-space:\s*normal;\s*\}/s);
  expect(css).not.toMatch(/\.sidebar\s+\.thread-row\s*\{/);
  expect(css).not.toMatch(/\.sidebar \.thread-row-title\s*\{/);
  expect(css).toMatch(/\.sidebar \.nav-row\s*\{\s*flex:\s*none;\s*\}/s);
  expect(css).toMatch(/\.sidebar-ws-disclosure \.native-disclosure-trigger\s*\{[^}]*flex:\s*1 1 auto;\s*width:\s*100%;/s);
  expect(css).toMatch(/\.sidebar \.sidebar-actions > button\.nav-row:not\(\.sidebar-search-trigger\)/);
  expect(css).toMatch(/\.sidebar \.sidebar-top \.sidebar-search-trigger\s*\{[^}]*border-radius:\s*var\(--radius-9\);[^}]*background:\s*var\(--color-raised\);/s);
  expect(css).toMatch(/\.sidebar-slim \.sidebar-new-chat\s*\{\s*order:\s*1;\s*\}/s);
  expect(css).toMatch(/\.sidebar-slim \.sidebar-search-trigger\s*\{\s*order:\s*2;\s*\}/s);
  expect(css).toMatch(/\.shell\[data-nav-mode="drawer"\] \.sidebar\s*\{[^}]*max-width:\s*82%;[^}]*box-shadow:\s*16px 0 48px var\(--color-panelShadow\);/s);
  expect(layoutCss).toMatch(/\.sidebar\s*\{[^}]*overflow-x:\s*hidden;/s);
  expect(groupsCss).not.toMatch(/\.folder-head(?::hover|:has\(:focus-visible\)|\[data-empty\])\s*\{[^}]*padding-inline-end/s);
  expect(groupsCss).toMatch(/\.folder-head\s*\{[^}]*padding-inline-end:\s*26px;/s);
  expect(groupsCss).toMatch(/\.folder-needs\s*\{[^}]*text-decoration:\s*none;/s);
  expect(css).toMatch(/\.thread-row-disambig\s*\{[^}]*max-width:\s*45%;[^}]*text-overflow:\s*ellipsis;/s);
  expect(groupsCss).toMatch(/\.sidebar-foot::before\s*\{[^}]*background:\s*linear-gradient\(to bottom, transparent, var\(--color-sidebar\)\);/s);
  expect(groupsCss).toMatch(/\.sidebar > \.sidebar-rail-wrap \.sidebar-rail\s*\{[^}]*right:\s*0;[^}]*width:\s*8px;/s);
});
it("centers narrow trailing indicators and tightens nested teammate indent (#4535)", () => {
  const css = readFileSync(join(process.cwd(), "src/features/workspace/sidebar/sidebarRedesign.css"), "utf8");
  expect(css).toMatch(/\.sidebar \.teammate-row\[data-nested\]\s*\{\s*padding-inline-start:\s*14px;\s*\}/s);
  expect(css).toMatch(/\.sidebar \.teammate-row \.row-rest\s*\{[^}]*min-height:\s*16px;[^}]*display:\s*inline-flex;[^}]*align-items:\s*center;/s);
  const narrowBlock = css.match(/@container teammate-row \(max-width: 200px\)\s*\{([\s\S]*?)\n\}/);
  expect(narrowBlock).not.toBeNull();
  const body = narrowBlock![1];
  expect(body).toMatch(/\.sidebar \.teammate-row\s*\{\s*gap:\s*7px;\s*min-height:\s*28px;\s*padding-block:\s*4px;\s*\}/);
  expect(body).toMatch(/\.sidebar \.teammate-row \.sb-bot-face\s*\{\s*width:\s*20px;\s*height:\s*20px;\s*\}/);
  expect(body).toMatch(/\.sidebar \.teammate-row \.row-trailing\s*\{\s*align-self:\s*center;\s*padding-top:\s*0;\s*\}/);
});

it("exposes project grouping, project order, chat order, and wrap long titles in the sidebar display menu without a dead working section toggle", async () => {
  useUi.setState({
    projectGrouping: "separate",
    projectSort: "updated_at",
    threadSort: "updated_at",
    multilineRows: false,
  });
  render(<Sidebar route={{ name: "home" }} />);
  await flushMicrotasks();

  const trigger = screen.getByRole("button", { name: "Sidebar display options" });
  expect(trigger).toHaveAttribute("aria-expanded", "false");
  fireEvent.click(trigger);
  expect(trigger).toHaveAttribute("aria-expanded", "true");

  const menu = screen.getByRole("menu", { name: "Sidebar display options" });
  expect(within(menu).queryByRole("menuitemcheckbox", { name: "Working section" })).toBeNull();
  expect(within(menu).queryByText("Working section")).toBeNull();
  const wrapItem = within(menu).getByRole("menuitemcheckbox", { name: "Wrap long chat titles" });
  expect(wrapItem).toHaveAttribute("aria-checked", "false");
  fireEvent.click(wrapItem);
  expect(useUi.getState().multilineRows).toBe(true);

  const groupingTrigger = within(menu).getByRole("menuitem", { name: "Project grouping" });
  expect(groupingTrigger.querySelector(".menu-value")).toHaveTextContent("Separate");
  expect(within(menu).getByRole("menuitem", { name: "Project order" }).querySelector(".menu-value")).toHaveTextContent("Last user message");
  expect(within(menu).getByRole("menuitem", { name: "Chat order" }).querySelector(".menu-value")).toHaveTextContent("Last user message");
  expect(within(menu).queryByRole("menuitem", { name: "Thread order" })).toBeNull();
  fireEvent.click(groupingTrigger);
  const groupingMenu = screen.getByRole("menu", { name: "Project grouping" });
  const separateRadio = within(groupingMenu).getByRole("menuitemradio", { name: "Separate" });
  const repoRadio = within(groupingMenu).getByRole("menuitemradio", { name: "Repository" });
  expect(separateRadio).toHaveAttribute("aria-checked", "true");
  expect(repoRadio).toHaveAttribute("aria-checked", "false");
  fireEvent.click(repoRadio);
  expect(useUi.getState().projectGrouping).toBe("repository");
  // Live submenu stays open and reflects the updated checked state and summary value immediately.
  expect(groupingTrigger).toHaveAttribute("aria-expanded", "true");
  expect(groupingTrigger.querySelector(".menu-value")).toHaveTextContent("Repository");
  expect(within(groupingMenu).getByRole("menuitemradio", { name: "Repository" })).toHaveAttribute("aria-checked", "true");
  expect(within(groupingMenu).getByRole("menuitemradio", { name: "Separate" })).toHaveAttribute("aria-checked", "false");

  fireEvent.click(within(menu).getByRole("menuitem", { name: "Project order" }));
  const projectOrderMenu = screen.getByRole("menu", { name: "Project order" });
  fireEvent.click(within(projectOrderMenu).getByRole("menuitemradio", { name: "Created" }));
  expect(useUi.getState().projectSort).toBe("created_at");
  expect(within(menu).getByRole("menuitem", { name: "Project order" }).querySelector(".menu-value")).toHaveTextContent("Created");

  fireEvent.click(within(menu).getByRole("menuitem", { name: "Chat order" }));
  const chatOrderMenu = screen.getByRole("menu", { name: "Chat order" });
  fireEvent.click(within(chatOrderMenu).getByRole("menuitemradio", { name: "Created" }));
  expect(useUi.getState().threadSort).toBe("created_at");
  expect(within(menu).getByRole("menuitem", { name: "Chat order" }).querySelector(".menu-value")).toHaveTextContent("Created");
});

it("hides Archived chats in the sticky sidebar footer when the workspace has zero projects (UX-069)", async () => {
  useWorkspace.setState({ projects: { data: [], error: null, loading: false }, threadIds: {}, threads: {} });
  render(<Sidebar route={{ name: "home" }} />);
  await flushMicrotasks();
  expect(screen.queryByRole("link", { name: "Archived chats" })).toBeNull();
  expect(screen.getByRole("link", { name: "Settings" })).toBeVisible();
});

it("disambiguates colliding thread titles within the same folder without suppressing sr-only status or repeating idle age", async () => {
  const first = { ...thread("dup-a", "Fix login redirect", "frame-sb-p1"), updated_at: "2026-11-02T10:12:00Z" };
  const second = { ...thread("dup-b", "Fix login redirect", "frame-sb-p1"), updated_at: "2026-11-02T10:05:00Z", last_run_state: "failed" as const };
  useWorkspace.setState({
    threadIds: { "frame-sb-p1": { data: [first.id, second.id], error: null, loading: false }, "frame-sb-p2": { data: [], error: null, loading: false } },
    threads: { [first.id]: first, [second.id]: second },
  });
  render(<Sidebar route={{ name: "home" }} />);
  await flushMicrotasks();
  const dupLinks = screen.getAllByRole("link", { name: /^Fix login redirect/ });
  expect(dupLinks).toHaveLength(2);
  expect(dupLinks[0]).not.toHaveAttribute("aria-label");
  expect(dupLinks[0]?.querySelector(".row-age")).toBeNull();
  expect(dupLinks[1]?.querySelector(".status-dot.tone-danger")).not.toBeNull();
  expect(dupLinks[1]?.querySelector(".sr-only")).toHaveTextContent("Failed");
  expect(dupLinks[0]?.querySelector(".thread-row-disambig")?.textContent).not.toBe(dupLinks[1]?.querySelector(".thread-row-disambig")?.textContent);
});
