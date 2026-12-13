import { readFileSync } from "node:fs";
import { join } from "node:path";
import type { CSSProperties } from "react";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { EngineStatus, Project, Thread } from "../../../api/types";
import { WINDOWS_SIDEBAR_WIDTH } from "../../../product/shell/sidebarWidth";
import { DEFAULT_SIDEBAR_WIDTH, useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { Sidebar } from "./Sidebar";
import { SidebarRail } from "./SidebarChrome";
import { setThreadBotsAdapter } from "./threadBots";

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
  useUi.setState({ workspaceLayout: "console", leftBarView: "threads", groups: {}, projectFilter: [], projectFolders: true, sidebarWidth: DEFAULT_SIDEBAR_WIDTH, sidebarWidthCustom: false });
});
afterEach(() => {
  setThreadBotsAdapter(null);
  delete document.documentElement.dataset.windowFrame;
  cleanup();
});

it("shell-thread-row-actions: every thread row carries Snooze and Settle after its age, the open row too, and the title keeps its own span", async () => {
  render(<Sidebar route={{ name: "thread", id: "frame-sb-a" }} />);
  await act(async () => { await new Promise((resolve) => setTimeout(resolve, 20)); });
  const open = screen.getByRole("link", { name: /Fix login redirect/ });
  expect(open).toHaveAttribute("aria-current", "page");
  for (const row of [open, screen.getByRole("link", { name: /Usage cost filters/ })]) {
    expect(within(row).getByText(/Fix login redirect|Usage cost filters/)).toHaveClass("thread-row-title");
    const rest = row.querySelector(".row-rest")!;
    const actions = row.querySelector(".row-actions")!;
    expect(rest.querySelector("time")).not.toBeNull();
    expect(rest.compareDocumentPosition(actions) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(within(row).getByRole("button", { name: "Snooze thread" })).toHaveAttribute("title", "Snooze");
    expect(within(row).getByRole("button", { name: "Settle thread" })).toHaveAttribute("title", "Settle");
  }
});

it("shell-project-controls: Projects get filter and add buttons, a chosen-icon or swatch per project, a New thread in project plus, and Quick jump", async () => {
  render(<Sidebar route={{ name: "thread", id: "frame-sb-a" }} />);
  await act(async () => { await new Promise((resolve) => setTimeout(resolve, 20)); });
  expect(screen.getByRole("button", { name: /Quick jump/ })).toBeVisible();
  expect(screen.queryByRole("button", { name: "Search threads" })).toBeNull();
  const tools = screen.getByRole("button", { name: "Filter threads by project" }).closest<HTMLElement>(".side-label-tools")!;
  expect(within(tools).getAllByRole("button").map((button) => button.getAttribute("aria-label"))).toEqual([
    "Toggle project files", "Filter threads by project", "Add project",
  ]);
  const first = screen.getByRole("button", { name: /orbyn-engineering/ }).closest("li")!;
  expect(first.querySelector(".project-swatch")).not.toBeNull();
  expect(within(first).getByRole("link", { name: "New thread in orbyn-engineering" })).toHaveAttribute("title", "New thread in orbyn-engineering");
  const plannerToggle = screen.getByRole("button", { name: /orbyn-planner/ });
  expect(plannerToggle).toHaveAttribute("aria-expanded", "false");
  expect(plannerToggle.querySelector(".group-count")).toHaveTextContent("0");
  expect(screen.queryByText("No threads yet")).toBeNull();
  const plannerHead = plannerToggle.closest("li")!;
  expect(within(plannerHead).getByRole("link", { name: "New thread in orbyn-planner" })).toHaveAttribute("title", "New thread in orbyn-planner");
  fireEvent.click(plannerToggle);
  expect(plannerToggle).toHaveAttribute("aria-expanded", "true");
  const emptyItem = plannerHead.nextElementSibling as HTMLElement;
  expect(emptyItem).toHaveClass("folder-empty");
  expect(emptyItem).toHaveTextContent("No threads");
  expect(screen.getByRole("separator", { name: "Resize sidebar" })).toHaveAttribute("aria-valuenow", "224");
  expect(screen.getByRole("separator", { name: "Resize sidebar" })).toHaveAttribute("aria-valuemin", "180");
  expect(screen.getByRole("separator", { name: "Resize sidebar" })).toHaveAttribute("aria-valuemax", "420");
});

it("shell-sidebar-dragging: drags the rail with live preview clamped to 180–420 px, commits on pointer release, double-clicks back to 224 px, and checks shell.css rail rules", () => {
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

  const shellCss = readFileSync(join(process.cwd(), "src/styles/shell.css"), "utf8");
  expect(shellCss).toMatch(/\.shell\s*\{[^}]*grid-template-columns:\s*var\(--sidebar-w\)\s+minmax\(0,\s*1fr\);/s);
  expect(shellCss).toMatch(/\.sidebar-rail::after\s*\{[^}]*opacity:\s*0;/s);
  expect(shellCss).toMatch(/\.sidebar-rail\[data-dragging\]::after\s*\{[^}]*opacity:\s*0\.6;/s);
});

it("keeps an explicit 224px sidebar width on Windows and resets to the Windows default on double-click", () => {
  document.documentElement.dataset.windowFrame = "windows";
  render(<SidebarRail />);
  const rail = screen.getByRole("separator", { name: "Resize sidebar" });
  expect(rail).toHaveAttribute("aria-valuenow", String(WINDOWS_SIDEBAR_WIDTH));

  // Stepping down from 240px with ArrowLeft lands on 224px and stays there instead of snapping back to 252px.
  act(() => useUi.getState().setSidebarWidth(240));
  expect(rail).toHaveAttribute("aria-valuenow", "240");
  fireEvent.keyDown(rail, { key: "ArrowLeft" });
  expect(useUi.getState().sidebarWidth).toBe(DEFAULT_SIDEBAR_WIDTH);
  expect(useUi.getState().sidebarWidthCustom).toBe(true);
  expect(rail).toHaveAttribute("aria-valuenow", String(DEFAULT_SIDEBAR_WIDTH));

  // Double-click resets back to the Windows frame default (252px) while keeping stored width at 224px.
  fireEvent.dblClick(rail);
  expect(useUi.getState().sidebarWidth).toBe(DEFAULT_SIDEBAR_WIDTH);
  expect(useUi.getState().sidebarWidthCustom).toBe(false);
  expect(rail).toHaveAttribute("aria-valuenow", String(WINDOWS_SIDEBAR_WIDTH));
});

it("keeps sidebar rows contained at narrow widths and prevents hidden folder-new buttons from capturing taps", () => {
  const shellCss = readFileSync(join(process.cwd(), "src/styles/shell.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
  expect(shellCss).toMatch(/\.sidebar-scroll\s*\{[^}]*overflow-x:\s*hidden;/s);
  expect(shellCss).toMatch(/\.thread-row\s*\{[^}]*min-width:\s*0;[^}]*overflow:\s*hidden;/s);
  const projects = readFileSync(join(process.cwd(), "src/features/workspace/sidebar/sidebarRedesign.css"), "utf8");
  expect(projects).toMatch(/@container thread-row \(max-width: 240px\)\s*\{\s*\.thread-row:has\(\.row-woke,\s*\.row-pin\) \.thread-row-title\s*\{\s*flex-basis: calc\(100% - 24px\);/);
  expect(projects).toMatch(/@container projects-heading [^{]*\{[^@]*\.sidebar-thread-filter\s*\{[^}]*flex-basis: 100%;/);
  expect(shellCss).toMatch(/\.folder-toggle\s*\{[^}]*padding:\s*0 28px 0 18px;/s);
  expect(shellCss).toMatch(/\.folder-head > \.folder-new\s*\{[^}]*opacity:\s*0;[^}]*pointer-events:\s*none;/s);
  expect(shellCss).toMatch(/@media \(hover: none\)\s*\{\s*\.folder-head > \.folder-new\s*\{\s*opacity:\s*1;\s*pointer-events:\s*auto;/);
  expect(shellCss).toMatch(/\.update-pill\s*\{[^}]*height:\s*28px;[^}]*white-space:\s*nowrap;/s);
  expect(shellCss).toMatch(/\.update-pill > span\s*\{[^}]*overflow:\s*hidden;[^}]*text-overflow:\s*ellipsis;[^}]*white-space:\s*nowrap;/s);
  expect(shellCss).toMatch(/\.thread-row\[data-untrusted\]\s*\{[^}]*height:\s*auto;[^}]*min-height:\s*40px;/s);
  expect(shellCss).toMatch(/\.empty-project-text\s*\{[^}]*flex-direction:\s*column;/s);
  expect(shellCss).toMatch(/\.empty-project-text \.row-status\s*\{[^}]*font-size:\s*var\(--text-label\);/s);
});

it("stacks untrusted empty project status cleanly below the project name in the sidebar", async () => {
  useWorkspace.setState({
    projects: { data: [{ ...project("frame-sb-u1", "orbyn-core"), trusted: false }], error: null, loading: false },
    threadIds: { "frame-sb-u1": { data: [], error: null, loading: false } },
    threads: {},
  });
  render(<Sidebar route={{ name: "home" }} />);
  await act(async () => { await new Promise((resolve) => setTimeout(resolve, 20)); });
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

it("renders the sidebar footer Engines pill with 13px ProviderLogo marks when active engines exist, and omits it when none are active", async () => {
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
  await act(async () => { await new Promise((resolve) => setTimeout(resolve, 20)); });

  const pill = screen.getByRole("link", { name: "5 active engines: Claude, Claude · Work, Codex, Gemini, Cursor" });
  expect(pill).toHaveAttribute("href", "#/settings/providers");
  expect(pill).toHaveAttribute("title", "Claude, Claude · Work, Codex, Gemini, Cursor active");
  expect(pill.querySelector(".sidebar-engines-count")).toHaveTextContent("5");
  expect(pill.querySelector(".sidebar-engines-label")).toHaveTextContent("Engines");
  const logos = [...pill.querySelectorAll<SVGElement>("svg.provider-logo")];
  expect(logos).toHaveLength(3);
  expect(logos.map((svg) => svg.getAttribute("data-provider"))).toEqual(["claude", "codex", "gemini"]);
  for (const svg of logos) {
    expect(svg).toHaveAttribute("width", "13");
    expect(svg).toHaveAttribute("height", "13");
    expect(svg).toHaveAttribute("aria-hidden", "true");
  }

  rerender(<Sidebar route={{ name: "settings", section: "providers" }} />);
  expect(screen.getByRole("link", { name: /5 active engines/ })).toHaveAttribute("aria-current", "page");

  act(() => {
    useWorkspace.setState({
      engines: { data: [engine("aider", "Aider", false)], error: null, loading: false },
    });
  });
  rerender(<Sidebar route={{ name: "home" }} />);
  expect(screen.queryByRole("link", { name: /active engine/ })).toBeNull();
});

it("filters threads inline under their project folder when Active is selected and toggles Workspace open/closed", async () => {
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
  await act(async () => { await new Promise((resolve) => setTimeout(resolve, 20)); });

  expect(screen.getByRole("link", { name: /Finished cleanup/ })).toBeVisible();
  expect(screen.getByRole("link", { name: /Running deploy/ })).toBeVisible();
  expect(screen.getByRole("link", { name: /Broken migration/ })).toBeVisible();

  fireEvent.click(screen.getByRole("tab", { name: "Active" }));
  expect(screen.getByRole("tab", { name: "Active" })).toHaveAttribute("aria-selected", "true");
  expect(screen.queryByRole("link", { name: /Finished cleanup/ })).toBeNull();
  expect(screen.getByRole("link", { name: /Running deploy/ })).toBeVisible();
  expect(screen.getByRole("link", { name: /Broken migration/ })).toBeVisible();
  expect(screen.queryByRole("button", { name: /Working/ })).toBeNull();

  const wsBtn = screen.getByRole("button", { name: "Workspace" });
  expect(wsBtn).toHaveAttribute("aria-expanded", "false");
  fireEvent.click(wsBtn);
  expect(wsBtn).toHaveAttribute("aria-expanded", "true");
  expect(screen.getByRole("link", { name: /Skills/ })).toBeVisible();
  fireEvent.click(wsBtn);
  expect(wsBtn).toHaveAttribute("aria-expanded", "false");
  expect(screen.queryByRole("link", { name: /Skills/ })).toBeNull();

  rerender(<Sidebar route={{ name: "skills" }} />);
  const wsOnSkills = screen.getByRole("button", { name: "Workspace" });
  expect(wsOnSkills).toHaveAttribute("aria-expanded", "true");
  expect(screen.getByRole("link", { name: /Skills/ })).toBeVisible();
  // Clicking Workspace while on a workspace route collapses it cleanly without drift.
  fireEvent.click(wsOnSkills);
  expect(wsOnSkills).toHaveAttribute("aria-expanded", "false");
  expect(screen.queryByRole("link", { name: /Skills/ })).toBeNull();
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
  await act(async () => { await new Promise((resolve) => setTimeout(resolve, 20)); });

  // Both folders render in All mode, and the selected thread owns tabIndex 0.
  expect(screen.getByRole("button", { name: /orbyn-planner/ })).toBeVisible();
  expect(screen.getByRole("link", { name: /Selected idle thread/ })).toHaveAttribute("tabindex", "0");

  fireEvent.click(screen.getByRole("tab", { name: "Active" }));
  // Empty project folder is omitted, idle selected thread is hidden, idle parent with active Crew bot remains and gets tabIndex 0.
  expect(screen.queryByRole("button", { name: /orbyn-planner/ })).toBeNull();
  expect(screen.queryByRole("link", { name: /Selected idle thread/ })).toBeNull();
  const visibleParent = screen.getByRole("link", { name: /Parent with working bot/ });
  expect(visibleParent).toBeVisible();
  expect(visibleParent).toHaveAttribute("tabindex", "0");
});

it("All | Active tablist responds to ArrowRight and ArrowLeft with roving tabIndex", async () => {
  render(<Sidebar route={{ name: "home" }} />);
  await act(async () => { await new Promise((resolve) => setTimeout(resolve, 20)); });

  const allTab = screen.getByRole("tab", { name: "All" });
  const activeTab = screen.getByRole("tab", { name: "Active" });
  expect(allTab).toHaveAttribute("aria-selected", "true");
  expect(allTab).toHaveAttribute("tabindex", "0");
  expect(activeTab).toHaveAttribute("tabindex", "-1");

  allTab.focus();
  fireEvent.keyDown(allTab, { key: "ArrowRight" });
  expect(activeTab).toHaveAttribute("aria-selected", "true");
  expect(activeTab).toHaveAttribute("tabindex", "0");
  expect(activeTab).toHaveFocus();
  expect(allTab).toHaveAttribute("tabindex", "-1");

  fireEvent.keyDown(activeTab, { key: "ArrowLeft" });
  expect(allTab).toHaveAttribute("aria-selected", "true");
  expect(allTab).toHaveAttribute("tabindex", "0");
  expect(allTab).toHaveFocus();
  expect(activeTab).toHaveAttribute("tabindex", "-1");
});
