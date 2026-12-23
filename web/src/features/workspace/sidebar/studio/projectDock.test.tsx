import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { Project, Thread } from "../../../../api/types";
import type { ThreadLifecycle } from "../../../../generated/ThreadLifecycle";
import { useConnection } from "../../../../product/state/connection";
import { DEFAULT_SIDEBAR_WIDTH, useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch, setViewportWidth } from "../../../../test-support";
import { useCrewProfiles } from "../../../crew";
import { Sidebar } from "../Sidebar";
import { setThreadBotsAdapter } from "../threadBots";
import { projectTileIdentity, summarizeThreadCrewCluster } from "./projectDockModel";

const flushMicrotasks = () =>
  act(async () => {
    await Promise.resolve();
    await Promise.resolve();
    await Promise.resolve();
  });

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

const thread = (
  id: string,
  title: string,
  project_id: string,
  patch: Partial<Thread> = {},
): Thread => ({
  id,
  project_id,
  title,
  engine: "claude",
  model: null,
  cwd: `/code/${project_id}`,
  worktree: null,
  skill_profile: null,
  active_run: null,
  last_run_state: "completed",
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-12-23T00:00:00Z",
  scratch: false,
  lifecycle: lifecycle(),
  ...patch,
});

function seedStudioWorkspace() {
  const projects = [
    project("p-atlas", "Atlas"),
    project("p-prophet", "Prophet"),
    project("p-orbit", "Orbit"),
    project("p-harbor", "Harbor"),
  ];
  const rows: Thread[] = [
    thread("t-atlas-1", "Fix sidebar parent thread identity", "p-atlas", {
      active_run: {
        id: "r-atlas-1",
        thread_id: "t-atlas-1",
        state: "running",
        error: null,
        started_at: "2026-12-23T00:00:00Z",
        ended_at: null,
      },
    }),
    thread("t-prophet-1", "Approve forecast cache migration", "p-prophet", {
      active_run: {
        id: "r-prophet-1",
        thread_id: "t-prophet-1",
        state: "awaiting_approval",
        error: null,
        started_at: "2026-12-23T00:00:00Z",
        ended_at: null,
      },
    }),
    thread("t-orbit-1", "Review token refresh policy", "p-orbit", {
      active_run: {
        id: "r-orbit-1",
        thread_id: "t-orbit-1",
        state: "awaiting_approval",
        error: null,
        started_at: "2026-12-23T00:00:00Z",
        ended_at: null,
      },
    }),
    thread("t-harbor-1", "Fix TLS certificate rotation", "p-harbor", {
      last_run_state: "failed",
    }),
  ];
  useWorkspace.setState({
    projects: { data: projects, error: null, loading: false },
    threadIds: {
      "p-atlas": { data: ["t-atlas-1"], error: null, loading: false },
      "p-prophet": { data: ["t-prophet-1"], error: null, loading: false },
      "p-orbit": { data: ["t-orbit-1"], error: null, loading: false },
      "p-harbor": { data: ["t-harbor-1"], error: null, loading: false },
    },
    threads: Object.fromEntries(rows.map((entry) => [entry.id, entry])),
    approvals: {
      data: [
        { id: "a-1", thread_id: "t-prophet-1" } as never,
        { id: "a-2", thread_id: "t-orbit-1" } as never,
      ],
      error: null,
      loading: false,
    },
  });
}

beforeEach(() => {
  installMockFetch();
  document.elementFromPoint = () => null;
  window.location.hash = "#/threads/t-atlas-1";
  setViewportWidth(1280);
  useUi.setState({
    workspaceLayout: "console",
    leftBarView: "threads",
    groups: {},
    projectFilter: [],
    projectFolders: true,
    sidebarWidth: DEFAULT_SIDEBAR_WIDTH,
    sidebarWidthCustom: false,
  });
  useConnection.setState({ crewPreview: false });
  useCrewProfiles.setState({ projects: {} });
  seedStudioWorkspace();
});

afterEach(() => {
  setThreadBotsAdapter(null);
  useConnection.setState({ crewPreview: false });
  useCrewProfiles.setState({ projects: {} });
  cleanup();
});

describe("Phase 2 Multi-Project Dock, Project Crew strip, cross-project nudge, and Connections pill", () => {
  it("uses first 2 letters for single-word project monograms and initials for multi-word names", () => {
    expect(projectTileIdentity(project("1", "Atlas")).monogram).toBe("AT");
    expect(projectTileIdentity(project("2", "Prophet")).monogram).toBe("PR");
    expect(projectTileIdentity(project("3", "Orbit")).monogram).toBe("OR");
    expect(projectTileIdentity(project("4", "Harbor")).monogram).toBe("HA");
    expect(projectTileIdentity(project("5", "orbyn-engineering")).monogram).toBe("OE");
    expect(projectTileIdentity(project("6", "marketing site")).monogram).toBe("MS");
  });

  it("renders semantic nav Multi-Project Dock with monograms, live dot, approval/failed badges, and 1-click project filtering", async () => {
    const { container } = render(<Sidebar route={{ name: "thread", id: "t-atlas-1" }} />);
    await flushMicrotasks();

    const dock = screen.getByRole("navigation", { name: "Projects" });
    expect(dock).toHaveAttribute("data-studio-plane", "dock");
    expect(dock.querySelector('[role="tablist"]')).toBeNull();
    expect(within(dock).getByRole("group", { name: "Project workspaces" })).toBeInTheDocument();

    const inboxBtn = within(dock).getByRole("button", { name: "All projects and Inbox" });
    expect(inboxBtn).toHaveAttribute("aria-pressed", "true");

    const atlasLink = within(dock).getByRole("link", { name: "Atlas, active run" });
    expect(atlasLink).toHaveTextContent("AT");
    expect(atlasLink).not.toHaveAttribute("aria-current");
    expect(atlasLink.querySelector('[data-project-live="true"]')).toHaveAttribute("aria-hidden", "true");

    const prophetLink = within(dock).getByRole("link", { name: "Prophet, 1 approval waiting" });
    expect(prophetLink).toHaveTextContent("PR");
    const prophetBadge = prophetLink.querySelector('[data-project-badge="1"]');
    expect(prophetBadge).not.toBeNull();
    expect(prophetBadge).toHaveAttribute("aria-hidden", "true");

    const harborLink = within(dock).getByRole("link", { name: "Harbor, 1 failed check" });
    const harborBadge = harborLink.querySelector('[data-project-badge="!"]');
    expect(harborBadge).not.toBeNull();
    expect(harborBadge).toHaveAttribute("aria-hidden", "true");

    // 1-click project filtering
    fireEvent.click(atlasLink);
    expect(useUi.getState().projectFilter).toEqual(["p-atlas"]);
    expect(atlasLink).toHaveAttribute("aria-current", "page");
    expect(inboxBtn).toHaveAttribute("aria-pressed", "false");
    expect(screen.getByRole("link", { name: /Fix sidebar parent thread identity/ })).toBeVisible();
    expect(screen.queryByRole("link", { name: /Approve forecast cache migration/ })).toBeNull();

    // Inbox button returns to All Projects
    fireEvent.click(inboxBtn);
    expect(useUi.getState().projectFilter).toEqual([]);
    expect(inboxBtn).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByRole("link", { name: /Approve forecast cache migration/ })).toBeVisible();
    expect(container.querySelector('[role="tab"]')).toBeNull();
  });

  it("reads cross-project delegated bot states even when focused on a single project", async () => {
    useUi.setState({ projectFilter: ["p-atlas"] });
    useWorkspace.setState({
      projects: { data: [project("p-atlas", "Atlas"), project("p-prophet", "Prophet")], error: null, loading: false },
      threads: {
        "t-atlas-1": thread("t-atlas-1", "Atlas idle task", "p-atlas"),
        "t-prophet-1": thread("t-prophet-1", "Prophet idle parent", "p-prophet"),
      },
      approvals: { data: [], error: null, loading: false },
    });
    setThreadBotsAdapter({
      read: ({ threads }) => {
        const hasProphet = threads.some((t) => t.id === "t-prophet-1");
        return {
          byThread: hasProphet
            ? new Map([
                [
                  "t-prophet-1",
                  [{ id: "rev", parentThreadId: "t-prophet-1", role: "reviewer", name: "Reviewer", state: "waiting", statusLabel: "Waiting" }],
                ],
              ])
            : new Map(),
          unconfiguredProjects: new Set(),
        };
      },
    });

    const { container } = render(<Sidebar route={{ name: "thread", id: "t-atlas-1" }} />);
    await flushMicrotasks();

    const dock = screen.getByRole("navigation", { name: "Projects" });
    expect(within(dock).getByRole("link", { name: "Prophet, 1 approval waiting" })).toBeInTheDocument();
    const nudge = container.querySelector<HTMLAnchorElement>('[data-cross-project-nudge="true"]');
    expect(nudge).not.toBeNull();
    expect(nudge).toHaveTextContent("Prophet · 1 approval");
  });

  it("renders narrow drawer project pill strip with All label and pinned add button outside scroll nav", async () => {
    setViewportWidth(390);
    const { container } = render(<Sidebar route={{ name: "thread", id: "t-atlas-1" }} />);
    await flushMicrotasks();

    const wrap = container.querySelector<HTMLElement>('[data-drawer-project-switcher="true"]')!;
    expect(wrap).not.toBeNull();
    const nav = within(wrap).getByRole("navigation", { name: "Projects" });
    const allPill = within(nav).getByRole("button", { name: "All projects" });
    expect(allPill).toHaveTextContent("All");
    const addBtn = within(wrap).getByRole("button", { name: "Add project workspace" });
    expect(nav.contains(addBtn)).toBe(false);

    const prophetPill = within(nav).getByRole("link", { name: /Prophet/ });
    fireEvent.click(prophetPill);
    expect(useUi.getState().projectFilter).toEqual(["p-prophet"]);
  });

  it("renders CrossProjectNudge with sibling status, preserves modifier clicks, and switches project + route on plain click", async () => {
    useUi.setState({ projectFilter: ["p-atlas"] });
    const { container, rerender } = render(<Sidebar route={{ name: "thread", id: "t-atlas-1" }} />);
    await flushMicrotasks();

    const nudge = container.querySelector<HTMLAnchorElement>('[data-cross-project-nudge="true"]')!;
    expect(nudge.tagName).toBe("A");
    expect(nudge).not.toHaveAttribute("role", "status");
    expect(nudge.querySelector('[role="status"]')).toBeNull();
    expect(nudge.previousElementSibling).toHaveAttribute("role", "status");
    expect(nudge.previousElementSibling).toHaveTextContent("2 approvals · 1 failed");
    expect(nudge).toHaveTextContent("Inbox →");

    // Modifier click does not hijack browser navigation
    fireEvent.click(nudge, { metaKey: true });
    expect(useUi.getState().projectFilter).toEqual(["p-atlas"]);

    // Plain click switches to All Projects and navigates
    fireEvent.click(nudge);
    expect(useUi.getState().projectFilter).toEqual([]);
    expect(window.location.hash).toBe("#/threads/t-prophet-1");
    expect(container.querySelector('[data-cross-project-nudge="true"]')).toBeNull();

    // Single other project needing attention switches directly to that project + its thread
    useWorkspace.setState({
      projects: { data: [project("p-atlas", "Atlas"), project("p-prophet", "Prophet")], error: null, loading: false },
      threads: {
        "t-atlas-1": thread("t-atlas-1", "Atlas work", "p-atlas"),
        "t-prophet-1": thread("t-prophet-1", "Prophet approval", "p-prophet", {
          active_run: {
            id: "r-p",
            thread_id: "t-prophet-1",
            state: "awaiting_approval",
            error: null,
            started_at: "2026-12-23T00:00:00Z",
            ended_at: null,
          },
        }),
      },
    });
    window.location.hash = "#/threads/t-atlas-1";
    useUi.setState({ projectFilter: ["p-atlas"] });
    rerender(<Sidebar route={{ name: "thread", id: "t-atlas-1" }} />);
    await flushMicrotasks();

    const singleNudge = container.querySelector<HTMLAnchorElement>('[data-cross-project-nudge="true"]')!;
    expect(singleNudge).toHaveTextContent("Prophet · 1 approval");
    expect(singleNudge).toHaveTextContent("Open →");
    expect(singleNudge).toHaveAttribute("href", "#/threads/t-prophet-1");
    fireEvent.click(singleNudge);
    expect(useUi.getState().projectFilter).toEqual(["p-prophet"]);
    expect(window.location.hash).toBe("#/threads/t-prophet-1");
  });

  it("shows compact Project Crew strip when Crew is enabled, filters idle bots from ThreadCrewCluster, and hides strip in Solo-only projects", async () => {
    const clusterModel = summarizeThreadCrewCluster([
      { id: "b1", parentThreadId: "t-1", role: "builder", name: "Builder", state: "working", statusLabel: "Building" },
      { id: "q1", parentThreadId: "t-1", role: "qa", name: "QA", state: "idle", statusLabel: "Idle" },
    ]);
    expect(clusterModel?.avatars.map((b) => b.id)).toEqual(["b1"]);
    expect(clusterModel?.groupLabel).toBe("Active crew: Builder");

    useConnection.setState({ crewPreview: true });
    useUi.setState({ projectFilter: ["p-atlas"] });
    setThreadBotsAdapter({
      read: () => ({
        byThread: new Map([
          [
            "t-atlas-1",
            [
              { id: "build", parentThreadId: "t-atlas-1", role: "builder", name: "Builder", state: "working", statusLabel: "Building" },
              { id: "review", parentThreadId: "t-atlas-1", role: "reviewer", name: "Reviewer", state: "working", statusLabel: "Reviewing" },
              { id: "qa", parentThreadId: "t-atlas-1", role: "qa", name: "QA", state: "idle", statusLabel: "Idle" },
            ],
          ],
        ]),
        unconfiguredProjects: new Set(),
      }),
    });

    const { container, rerender } = render(<Sidebar route={{ name: "thread", id: "t-atlas-1" }} />);
    await flushMicrotasks();

    const strip = container.querySelector<HTMLElement>('[data-crew-strip="true"]');
    expect(strip).not.toBeNull();
    expect(strip).toHaveTextContent("Project Crew");
    expect(strip).toHaveTextContent("3 active");
    const links = within(strip!).getAllByRole("link");
    expect(links.length).toBeGreaterThanOrEqual(3);
    expect(links[0]).toHaveAttribute("href", "#/crew/team?project=p-atlas");

    const threadLink = screen.getByRole("link", { name: /Fix sidebar parent thread identity/ });
    expect(threadLink.querySelector(".thread-row-name")).toHaveTextContent("Chief of Staff");
    expect(threadLink.querySelector(".sb-bot-face .bf-root")).toHaveAttribute("data-role", "chief_of_staff");
    const cluster = threadLink.querySelector<HTMLElement>('[data-thread-crew-cluster="true"]')!;
    expect(within(cluster).getByRole("group", { name: "Active crew: Builder, Reviewer" })).toBeInTheDocument();

    act(() => {
      useCrewProfiles.setState((state) => ({
        projects: {
          ...state.projects,
          "p-atlas": {
            projectId: "p-atlas",
            status: "ready",
            useGlobalDefaults: false,
            workMode: "isolated",
            maxParallelBots: 1,
            checks: [],
            roles: [],
            defaultThreadMode: "solo",
          },
        },
      }));
    });
    rerender(<Sidebar route={{ name: "thread", id: "t-atlas-1" }} />);
    await flushMicrotasks();
    expect(container.querySelector('[data-crew-strip="true"]')).toBeNull();
  });

  it("renders honest Connections footer pill inside .sidebar-foot linking to #/plugins without fake status pills", async () => {
    const { container } = render(<Sidebar route={{ name: "home" }} />);
    await flushMicrotasks();

    const foot = container.querySelector<HTMLElement>(".sidebar-foot")!;
    const pill = within(foot).getByRole("link", { name: "Connections — open Plugins" });
    expect(pill).toHaveAttribute("href", "#/plugins");
    expect(pill).toHaveAttribute("data-connections-pill", "true");
    expect(pill).toHaveTextContent("Connections");
    expect(pill.textContent).not.toMatch(/GH|MC|CR/);
    expect(pill.querySelector(".studio-live-dot")).toBeNull();
  });

  it("enforces CSS token hygiene and AA warning badge tokens in projectDock.css", () => {
    const css = readFileSync(
      join(process.cwd(), "src/features/workspace/sidebar/studio/projectDock.css"),
      "utf8",
    );
    const stripped = css.replace(/\/\*[\s\S]*?\*\//g, "");
    expect(stripped.match(/#[0-9a-f]{3,8}\b/gi)).toBeNull();
    expect(stripped.match(/\b(?:rgb|rgba|hsl|hsla)\s*\(/gi)).toBeNull();
    const faintColorRule = new RegExp(`color:\\s*[^;]*--color-${"faint"}`);
    expect(stripped).not.toMatch(faintColorRule);
    expect(stripped).not.toMatch(/animation:[^;]*\binfinite\b/);
    expect(stripped).toMatch(/\.studio-proj-badge\s*\{[^}]*color:\s*var\(--color-warnText\)/s);
    expect(stripped).toMatch(/\.studio-dpill-badge\s*\{[^}]*color:\s*var\(--color-warnText\)/s);
  });
});
