import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../api/client";
import type { EngineStatus, Project, Thread } from "../../api/types";
import { useThreadLogs } from "../../product/state/threadLogs";
import { useUi } from "../../product/state/ui";
import { useWorkspace } from "../../product/state/workspace";
import { installMockFetch } from "../../test-support";
import { ThreadView } from "./ThreadView";

const layoutState = { current: "wide" as "phone" | "small" | "medium" | "wide" | "xwide" };

vi.mock("../../lib/useLayout", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../../lib/useLayout")>();
  return {
    ...actual,
    useLayoutWidth: () => layoutState.current,
    panelOverlays: (layout: string) => layout === "small" || layout === "medium",
  };
});

vi.mock("../../product/state/threadLogs", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../../product/state/threadLogs")>();
  return {
    ...actual,
    useThreadStream: () => undefined,
  };
});

vi.mock("../panels", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../panels")>();
  return {
    ...actual,
    PanelHost: () => <aside data-testid="thread-panel-host" />,
    TerminalBar: () => <div data-testid="thread-terminal-bar" />,
  };
});

const project: Project = {
  id: "p-ide",
  name: "IdeProj",
  path: "/repo/ide",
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

const thread: Thread = {
  id: "t-ide",
  project_id: "p-ide",
  title: "IDE panel suppression thread",
  engine: "claude",
  model: null,
  cwd: "/repo/ide",
  worktree: null,
  skill_profile: null,
  active_run: null,
  last_run_state: null,
  scratch: false,
  created_at: "2026-12-08T08:00:00Z",
  updated_at: "2026-12-08T08:59:35Z",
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
    visited_at: "2026-12-08T09:00:00Z",
  },
};

describe("ThreadView integrated IDE suppression", () => {
  beforeEach(() => {
    installMockFetch();
    layoutState.current = "wide";
    vi.spyOn(api, "thread").mockResolvedValue(thread);
    useWorkspace.setState({
      threads: { [thread.id]: thread },
      projects: { data: [project], loading: false, error: null },
      engines: { data: [claudeEngine], loading: false, error: null },
    });
    useThreadLogs.setState({ logs: {}, streams: { [thread.id]: { status: "live", failure: null } }, prompts: {} });
    useUi.setState({
      ideIntegrated: false,
      panelOpen: false,
      panelMaximized: false,
      panelTab: "diff",
      panelTabOrder: ["diff", "terminal"],
    });
  });

  afterEach(() => {
    useUi.getState().setIdeIntegrated(false);
    vi.restoreAllMocks();
    cleanup();
  });

  it("keeps .thread-main visible and suppresses PanelHost when ideIntegrated is true with panelMaximized", () => {
    useUi.setState({ panelOpen: true, panelMaximized: true, ideIntegrated: false });

    const { container } = render(<ThreadView id={thread.id} />);

    // In ADE mode with panelMaximized, .thread-main is hidden and PanelHost mounts.
    expect(container.querySelector(".thread-main")).toHaveAttribute("hidden");
    expect(screen.getByTestId("thread-panel-host")).toBeInTheDocument();

    // In integrated IDE mode, .thread-main stays visible and PanelHost does not mount.
    act(() => {
      useUi.getState().setIdeIntegrated(true);
    });

    expect(container.querySelector(".thread-main")).not.toHaveAttribute("hidden");
    expect(screen.queryByTestId("thread-panel-host")).toBeNull();
  });

  it("keeps .thread-main visible and suppresses PanelHost when ideIntegrated is true on phone", () => {
    layoutState.current = "phone";
    useUi.setState({ panelOpen: true, panelMaximized: false, ideIntegrated: true });

    const { container } = render(<ThreadView id={thread.id} />);

    // Force panelOpen true after setPanelNarrow(phone) runs on mount.
    act(() => {
      useUi.setState({ panelOpen: true });
    });

    expect(container.querySelector(".thread-main")).not.toHaveAttribute("hidden");
    expect(screen.queryByTestId("thread-panel-host")).toBeNull();
  });

  it("hides the header panel toggle and suppresses TerminalBar when ideIntegrated is true", () => {
    useUi.setState({ panelOpen: false, ideIntegrated: false });
    const { container } = render(<ThreadView id={thread.id} />);

    expect(container.querySelector("[data-panel-toggle]")).not.toBeNull();
    expect(screen.getByTestId("thread-terminal-bar")).toBeInTheDocument();

    act(() => {
      useUi.getState().setIdeIntegrated(true);
    });

    expect(container.querySelector("[data-panel-toggle]")).toBeNull();
    expect(screen.queryByTestId("thread-terminal-bar")).toBeNull();
  });

  it("applies compact IDE header, bot strip, and wrapping composer footer rules in ideWorkspace.css", () => {
    const ideCss = readFileSync(join(process.cwd(), "src/features/ide/ideWorkspace.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");

    const crumbsTitle = /\.ide-stage\[data-ide-active="true"\]\s*\.ide-thread-pane\s*\.thread-main > \.topbar \.crumbs h1\s*\{([^}]*)\}/.exec(ideCss)?.[1] ?? "";
    expect(crumbsTitle).toMatch(/min-width:\s*7ch;/);

    const botSvg = /\.ide-stage\[data-ide-active="true"\]\s*\.ide-thread-pane\s*\.crew-sbot \.bf-root,\s*\.ide-stage\[data-ide-active="true"\]\s*\.ide-thread-pane\s*\.crew-sbot \.bf-svg\s*\{([^}]*)\}/.exec(ideCss)?.[1] ?? "";
    expect(botSvg).toMatch(/width:\s*20px;/);
    expect(botSvg).toMatch(/height:\s*20px;/);

    const composerContext = /\.ide-stage\[data-ide-active="true"\]\s*\.ide-thread-pane\s*\.composer-context\s*\{([^}]*)\}/.exec(ideCss)?.[1] ?? "";
    expect(composerContext).toMatch(/padding:\s*6px 8px;/);
    expect(composerContext).toMatch(/gap:\s*4px 10px;/);
    expect(composerContext).toMatch(/justify-content:\s*flex-start;/);

    const composerBar = /\.ide-stage\[data-ide-active="true"\]\s*\.ide-thread-pane\s*\.composer-bar\s*\{([^}]*)\}/.exec(ideCss)?.[1] ?? "";
    expect(composerBar).toMatch(/flex-wrap:\s*wrap;/);
  });
});
