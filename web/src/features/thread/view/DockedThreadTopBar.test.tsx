import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { cleanup, fireEvent, render, renderHook, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Project, Thread } from "../../../api/types";
import { DockedThreadHeaderContext, type DockedThreadHeaderState } from "../../../product/shell/dockedThreadHeader";
import { useWorkspace } from "../../../product/state/workspace";
import { useIdeMode } from "../../ide/ideModeStore";
import { useDockedThreadHeaderValue } from "../../ide/chrome/useDockedThreadHeaderValue";
import { TopBar } from "./ThreadTopBar";

vi.mock("../../../lib/useLayout", () => ({
  useLayoutWidth: () => "wide",
}));

vi.mock("../../issues", () => ({
  IssueChip: () => <span data-testid="issue-chip">Issue</span>,
}));

vi.mock("../../repos", () => ({
  ReposChip: () => <span data-testid="repos-chip">Repos</span>,
}));

vi.mock("../../workspace", () => ({
  useThreadBranch: () => "main",
}));

vi.mock("../header/GitControl", () => ({
  GitActions: () => <span data-testid="git-actions">Git</span>,
  BranchShortcut: () => <span data-testid="branch-shortcut">main</span>,
}));

vi.mock("../header/PullChip", () => ({
  PullChip: () => <span data-testid="pull-chip">PRs</span>,
}));

vi.mock("../header/ThreadHeaderMenu", () => ({
  ThreadHeaderMenu: () => <button type="button" aria-label="More thread actions">…</button>,
}));

vi.mock("../session/SessionFollow", () => ({
  SessionFollowTitle: ({ thread }: { thread: Thread }) => <h1>{thread.title}</h1>,
  useSessionHeader: () => ({ connection: null, follow: null }),
}));

const project: Project = {
  id: "proj-1",
  name: "orbyn-app",
  path: "/repo",
  trusted: true,
} as Project;

function makeThread(overrides: Partial<Thread> = {}): Thread {
  return {
    id: "t-dock",
    project_id: "proj-1",
    title: "Explain how the event log resumes",
    worktree: { path: "/repo", branch: "main" },
    ...overrides,
  } as Thread;
}

describe("Docked ThreadTopBar and useDockedThreadHeaderValue (#4843)", () => {
  beforeEach(() => {
    useWorkspace.setState({ threads: { "t-dock": makeThread() } });
    useIdeMode.setState({ localDock: "docked", chrome: null });
  });

  afterEach(cleanup);

  it("suppresses project prefix, chips, and branch controls in docked desktop mode and wires Fix/Close", () => {
    const onFix = vi.fn();
    const onClose = vi.fn();
    const header: DockedThreadHeaderState = {
      active: true,
      narrow: false,
      hasActiveFile: true,
      fileLabel: "Cargo.toml:1",
      filePath: "Cargo.toml",
      canFix: true,
      fixTitle: "Fix with Orbyn (Cargo.toml:1)",
      onFix,
      onClose,
    };

    const { container } = render(
      <DockedThreadHeaderContext.Provider value={header}>
        <TopBar
          thread={makeThread()}
          project={project}
          detailsShown={false}
          panelShown={false}
          onToggleDetails={vi.fn()}
          onTogglePanel={vi.fn()}
        />
      </DockedThreadHeaderContext.Provider>,
    );

    expect(container.querySelector("header.topbar")).toHaveAttribute("data-docked-ide", "true");
    expect(screen.queryByText("orbyn-app")).toBeNull();
    expect(screen.queryByTestId("git-actions")).toBeNull();
    expect(screen.queryByTestId("branch-shortcut")).toBeNull();
    expect(screen.queryByTestId("pull-chip")).toBeNull();
    expect(screen.queryByTestId("repos-chip")).toBeNull();
    expect(screen.queryByTestId("issue-chip")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Fix with Orbyn" }));
    expect(onFix).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByRole("button", { name: "Hide Thread pane" }));
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("hides Fix with Orbyn when no file is open on narrow and hides Hide Thread pane on narrow", () => {
    const header: DockedThreadHeaderState = {
      active: true,
      narrow: true,
      hasActiveFile: false,
      fileLabel: null,
      filePath: null,
      canFix: false,
      fixTitle: "Open a file in Code first",
      onFix: vi.fn(),
      onClose: vi.fn(),
    };

    render(
      <DockedThreadHeaderContext.Provider value={header}>
        <TopBar
          thread={makeThread()}
          project={project}
          detailsShown={false}
          panelShown={false}
          onToggleDetails={vi.fn()}
          onTogglePanel={vi.fn()}
        />
      </DockedThreadHeaderContext.Provider>,
    );

    expect(screen.queryByRole("button", { name: "Fix with Orbyn" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Hide Thread pane" })).toBeNull();
  });

  it("enforces archived/project-mismatch guards in useDockedThreadHeaderValue and gates Shell drop hint", () => {
    useWorkspace.setState({
      threads: {
        "t-arch": makeThread({ id: "t-arch", lifecycle: { archived_at: 123 } as unknown as Thread["lifecycle"] }),
        "t-other": makeThread({ id: "t-other", project_id: "proj-2" }),
      },
    });
    useIdeMode.setState({
      chrome: {
        projectId: "proj-1",
        activeFile: { path: "src/main.rs", line: 12 },
      } as ReturnType<typeof useIdeMode.getState>["chrome"],
    });

    const { result: archived } = renderHook(() =>
      useDockedThreadHeaderValue({ integratedIde: true, dockedThreadId: "t-arch", narrowIde: false }),
    );
    expect(archived.current?.canFix).toBe(false);
    expect(archived.current?.fixTitle).toMatch(/Archived/i);

    const { result: mismatch } = renderHook(() =>
      useDockedThreadHeaderValue({ integratedIde: true, dockedThreadId: "t-other", narrowIde: false }),
    );
    expect(mismatch.current?.canFix).toBe(false);
    expect(mismatch.current?.fixTitle).toMatch(/this project/i);

    const shellSrc = readFileSync(resolve(process.cwd(), "src/app/shell/Shell.tsx"), "utf8");
    expect(shellSrc).toContain("integratedIde && dockedThreadId !== null && dropHint.active");
  });
});
