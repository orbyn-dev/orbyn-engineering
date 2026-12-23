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
  it("renders Multi-Project Dock with monograms, live dot, approval count badge, failed badge, and 1-click project filtering", async () => {
    const { container } = render(<Sidebar route={{ name: "thread", id: "t-atlas-1" }} />);
    await flushMicrotasks();

    const dock = container.querySelector<HTMLElement>('[data-studio-plane="dock"]')!;
    expect(dock).not.toBeNull();
    const inboxBtn = within(dock).getByRole("button", { name: "All projects and Inbox" });
    expect(inboxBtn).toHaveAttribute("aria-pressed", "true");

    const atlasTab = within(dock).getByRole("tab", { name: "Atlas, active run" });
    expect(atlasTab).toHaveAttribute("aria-selected", "false");
    expect(atlasTab.querySelector('[data-project-live="true"]')).toHaveAttribute("aria-hidden", "true");

    const prophetTab = within(dock).getByRole("tab", { name: "Prophet, 1 approval waiting" });
    const prophetBadge = prophetTab.querySelector('[data-project-badge="1"]');
    expect(prophetBadge).not.toBeNull();
    expect(prophetBadge).toHaveAttribute("aria-hidden", "true");

    const harborTab = within(dock).getByRole("tab", { name: "Harbor, 1 failed check" });
    const harborBadge = harborTab.querySelector('[data-project-badge="!"]');
    expect(harborBadge).not.toBeNull();
    expect(harborBadge).toHaveAttribute("aria-hidden", "true");

    // 1-click project filtering
    fireEvent.click(atlasTab);
    expect(useUi.getState().projectFilter).toEqual(["p-atlas"]);
    expect(atlasTab).toHaveAttribute("aria-selected", "true");
    expect(inboxBtn).toHaveAttribute("aria-pressed", "false");
    expect(screen.getByRole("link", { name: /Fix sidebar parent thread identity/ })).toBeVisible();
    expect(screen.queryByRole("link", { name: /Approve forecast cache migration/ })).toBeNull();

    // Inbox button returns to All Projects
    fireEvent.click(inboxBtn);
    expect(useUi.getState().projectFilter).toEqual([]);
    expect(inboxBtn).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByRole("link", { name: /Approve forecast cache migration/ })).toBeVisible();
  });

  it("switches to horizontally scrollable project pill strip on phone/narrow drawer", async () => {
    setViewportWidth(390);
    const { container } = render(<Sidebar route={{ name: "thread", id: "t-atlas-1" }} />);
    await flushMicrotasks();

    const strip = container.querySelector<HTMLElement>('[data-drawer-project-switcher="true"]');
    expect(strip).not.toBeNull();
    const prophetPill = within(strip!).getByRole("tab", { name: /Prophet/ });
    fireEvent.click(prophetPill);
    expect(useUi.getState().projectFilter).toEqual(["p-prophet"]);
  });

  it("shows cross-project attention nudge when focused on one project and jumps to other project or All Projects Inbox", async () => {
    useUi.setState({ projectFilter: ["p-atlas"] });
    const { container, rerender } = render(<Sidebar route={{ name: "thread", id: "t-atlas-1" }} />);
    await flushMicrotasks();

    const nudge = container.querySelector<HTMLAnchorElement>('[data-cross-project-nudge="true"]');
    expect(nudge).not.toBeNull();
    expect(nudge!.tagName).toBe("A");
    expect(nudge).not.toHaveAttribute("role", "status");
    const statusInner = nudge!.querySelector('[role="status"]');
    expect(statusInner).not.toBeNull();
    expect(statusInner).toHaveTextContent("2 approvals · 1 failed");
    expect(nudge).toHaveTextContent("Inbox →");

    // Clicking multi-project nudge clears filter to All Projects
    fireEvent.click(nudge!);
    expect(useUi.getState().projectFilter).toEqual([]);
    expect(container.querySelector('[data-cross-project-nudge="true"]')).toBeNull();

    // Single other project needing attention jumps directly to that project
    const onlyTwoProjects = [project("p-atlas", "Atlas"), project("p-prophet", "Prophet")];
    useWorkspace.setState({
      projects: { data: onlyTwoProjects, error: null, loading: false },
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
    useUi.setState({ projectFilter: ["p-atlas"] });
    rerender(<Sidebar route={{ name: "thread", id: "t-atlas-1" }} />);
    await flushMicrotasks();

    const singleNudge = container.querySelector<HTMLAnchorElement>('[data-cross-project-nudge="true"]')!;
    expect(singleNudge).toHaveTextContent("Prophet · 1 approval");
    expect(singleNudge).toHaveTextContent("Open →");
    fireEvent.click(singleNudge);
    expect(useUi.getState().projectFilter).toEqual(["p-prophet"]);
  });

  it("shows compact Project Crew strip when Crew is enabled for focused project and hides it for Solo-only projects", async () => {
    useConnection.setState({ crewPreview: true });
    useUi.setState({ projectFilter: ["p-atlas"] });
    setThreadBotsAdapter({
      read: () => ({
        byThread: new Map([
          [
            "t-atlas-1",
            [
              {
                id: "build",
                parentThreadId: "t-atlas-1",
                role: "builder",
                name: "Builder",
                state: "working",
                statusLabel: "Building",
              },
              {
                id: "review",
                parentThreadId: "t-atlas-1",
                role: "reviewer",
                name: "Reviewer",
                state: "working",
                statusLabel: "Reviewing",
              },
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

    // Clustered mini-avatar indicator appears on the active team thread while keeping Chief of Staff identity
    const threadLink = screen.getByRole("link", { name: /Fix sidebar parent thread identity/ });
    expect(threadLink.querySelector(".thread-row-name")).toHaveTextContent("Chief of Staff");
    expect(threadLink.querySelector(".sb-bot-face .bf-root")).toHaveAttribute("data-role", "chief_of_staff");
    const cluster = threadLink.querySelector('[data-thread-crew-cluster="true"]');
    expect(cluster).not.toBeNull();
    expect(within(cluster as HTMLElement).getByRole("group", { name: /Active crew:/ })).toBeInTheDocument();

    // Auto-hidden in Solo-only project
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

  it("renders Connections footer pill inside .sidebar-foot linking directly to #/plugins", async () => {
    const { container } = render(<Sidebar route={{ name: "home" }} />);
    await flushMicrotasks();

    const foot = container.querySelector<HTMLElement>(".sidebar-foot")!;
    const pill = within(foot).getByRole("link", { name: "Connections — open Plugins" });
    expect(pill).toHaveAttribute("href", "#/plugins");
    expect(pill).toHaveAttribute("data-connections-pill", "true");
    expect(pill).toHaveTextContent("Connections");
  });

  it("enforces CSS token hygiene in projectDock.css (zero hardcoded colors, zero faint text, zero infinite loops)", () => {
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
  });
});
