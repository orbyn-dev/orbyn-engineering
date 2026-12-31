import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { IdeStatus, Project, Thread } from "../../../api/types";
import type { ExplorerWorktree } from "../../../generated/ExplorerWorktree";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { TitleBar } from "../../../app/TitleBar";
import { Shell } from "../../../app/shell/Shell";
import { ideApi } from "../api";
import { useIdeMode } from "../ideModeStore";
import {
  formatCheckoutPill,
  formatFileContextLabel,
  resolveChatContextForCode,
} from "../chrome/chromeTypes";
import { NarrowIdeTabs } from "../chrome/NarrowIdeTabs";
import { NativeIdeFallback } from "../chrome/NativeIdeFallback";

const mocks = vi.hoisted(() => ({
  layout: "phone" as "phone" | "small" | "medium" | "wide" | "xwide",
  narrowMedia: true,
  codeRoots: vi.fn(),
  tree: vi.fn(),
  read: vi.fn(),
  diff: vi.fn(),
}));

vi.mock("../../../lib/useLayout", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../../../lib/useLayout")>();
  return {
    ...actual,
    useLayoutWidth: () => mocks.layout,
    useMediaQuery: (query: string) =>
      query.includes("max-width: 720px") ? mocks.narrowMedia : mocks.layout !== "phone",
    layoutForWidth: () => mocks.layout,
    panelOverlays: () => false,
  };
});

vi.mock("../api", () => ({
  checkoutApi: () => ({
    tree: mocks.tree,
    read: mocks.read,
    save: vi.fn(),
    search: vi.fn(),
    diff: mocks.diff,
    stage: vi.fn(),
    fileAction: vi.fn(),
    terminals: vi.fn(),
  }),
  codeRoots: mocks.codeRoots,
  ideApi: { status: vi.fn(), setMode: vi.fn(), openFile: vi.fn() },
}));

vi.mock("../../../app/shell/loading", () => ({
  lastFull: 0,
  loadAll: vi.fn(() => Promise.resolve()),
  loadEngines: vi.fn(() => Promise.resolve()),
}));

vi.mock("../../../app/shell/dataRefresh", () => ({
  startAppDataRefresh: () => () => undefined,
}));

vi.mock("../../../app/shell/polling", () => ({
  startShellPolling: () => () => undefined,
}));

vi.mock("../../repos", () => ({
  useRepos: () => ({ view: null, reload: vi.fn() }),
  canPickFolder: () => false,
}));

vi.mock("../CodeEditor", () => ({
  CodeEditor: ({ doc }: { doc: { file: { path: string }; text: string } }) => (
    <textarea aria-label={doc.file.path} readOnly value={doc.text} />
  ),
}));

vi.mock("../terminal/CodeTerminal", () => ({
  CodeTerminal: ({ onClose }: { onClose(): void }) => (
    <button type="button" onClick={onClose}>Close shell</button>
  ),
}));

vi.mock("../../../app/shell/routes", async () => {
  const React = await import("react");
  return {
    ScreenPainted: ({ screenKey, onScreen }: { screenKey: string; onScreen(key: string): void }) => {
      React.useEffect(() => { onScreen(screenKey); }, [screenKey, onScreen]);
      return null;
    },
    RouteView: () => <div data-testid="narrow-thread-surface">Live thread</div>,
  };
});

vi.mock("../../voice", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../../voice")>();
  return {
    ...actual,
    VoiceRuntime: () => null,
    LivePillCoordinator: () => null,
    FloatingVoicePill: () => null,
  };
});

const mainWorktree: ExplorerWorktree = {
  id: "wt-main",
  path: "/repo/atlas",
  branch: "main",
  name: "atlas",
  checkout_revision: "rev-1",
  is_main: true,
  detached: false,
  head: "abc1234",
  is_subfolder: false,
  read_only: false,
  read_only_reason: null,
  dirty: null,
  threads: [],
};

const projectA: Project = {
  id: "p-atlas",
  name: "Atlas",
  path: "/repo/atlas",
  trusted: true,
  is_git: true,
  created_at: "",
  managed: false,
  scratch: false,
};

const activeThread = {
  id: "t-narrow",
  project_id: "p-atlas",
  title: "Narrow shell",
  cwd: "/repo/atlas",
  worktree: null,
  scratch: false,
  project_removed: false,
  active_run: null,
} as unknown as Thread;

describe("IDE-P08 narrow 390px 4-tab layout, Windows breakpoints, vibrancy tokens, and fallback cards", () => {
  beforeEach(() => {
    installMockFetch();
    mocks.layout = "phone";
    mocks.narrowMedia = true;
    sessionStorage.clear();
    localStorage.clear();
    window.location.hash = "#/threads/t-narrow";
    document.documentElement.classList.remove("window-translucent");
    delete document.documentElement.dataset.platform;
    delete document.documentElement.dataset.windowFrame;
    useUi.setState({ ideIntegrated: false, palette: null, sidebarCollapsed: false });
    useWorkspace.setState({
      projects: { data: [projectA], loading: false, error: null },
      threads: { [activeThread.id]: activeThread },
    });
    useIdeMode.setState({
      status: null,
      location: null,
      projectName: null,
      chrome: null,
      topBarHosted: false,
      backToChat: false,
      inheritedContext: null,
      narrowThreadActive: false,
      localMode: "ide",
      localDock: "docked",
      busy: false,
      lastError: null,
    });
    mocks.codeRoots.mockResolvedValue({
      project_id: projectA.id,
      git: true,
      worktrees: [mainWorktree],
    });
    mocks.tree.mockResolvedValue({ entries: [{ path: "src/App.tsx", name: "App.tsx", kind: "file" }] });
    mocks.read.mockResolvedValue({
      path: "src/App.tsx",
      content: "export const App = () => null;\n",
      revision: "r1",
      read_only: false,
      size: 32,
      max_bytes: 1024,
      binary: false,
      truncated: false,
    });
    mocks.diff.mockResolvedValue([]);
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
    document.documentElement.classList.remove("window-translucent");
    delete document.documentElement.dataset.platform;
    delete document.documentElement.dataset.windowFrame;
    useUi.getState().setIdeIntegrated(false);
  });

  it("switches Explorer, Editor, Terminal, and Thread panes cleanly on narrow 390px viewports with >=44px targets and backdrop scrim", async () => {
    const { container } = render(<Shell />);

    const tablist = screen.getByRole("tablist", { name: "Code workspace views" });
    for (const label of ["Explorer", "Editor", "Terminal", "Chat"]) {
      expect(tablist).toContainElement(screen.getByRole("tab", { name: label }));
    }

    // Explorer opens with backdrop scrim + Close pane button.
    await screen.findByRole("button", { name: "App.tsx" });
    expect(container.querySelector(".code-narrow-scrim")).toBeVisible();
    expect(screen.getByRole("tab", { name: "Explorer" })).toHaveAttribute("aria-selected", "true");

    // Dismissing via backdrop scrim returns cleanly to Editor.
    fireEvent.click(container.querySelector(".code-narrow-scrim")!);
    await waitFor(() => {
      expect(container.querySelector(".code-narrow-scrim")).toBeNull();
      expect(screen.getByRole("tab", { name: "Editor" })).toHaveAttribute("aria-selected", "true");
    });

    // Switching to Terminal mounts the checkout terminal pane.
    fireEvent.click(screen.getByRole("tab", { name: "Terminal" }));
    expect(await screen.findByRole("button", { name: "Close shell" })).toBeVisible();
    expect(screen.getByRole("tab", { name: "Terminal" })).toHaveAttribute("aria-selected", "true");

    // Switching to Chat shows live docked chat pane and hides workspace pane cleanly.
    fireEvent.click(screen.getByRole("tab", { name: "Chat" }));
    expect(screen.getByRole("tab", { name: "Chat" })).toHaveAttribute("aria-selected", "true");
    expect(container.querySelector(".ide-workspace-pane")).toHaveAttribute("hidden");
    expect(container.querySelector(".ide-thread-pane")).not.toHaveAttribute("hidden");
    expect(screen.getByTestId("narrow-thread-surface")).toBeVisible();

    // Switching back to Editor restores workspace pane.
    fireEvent.click(screen.getByRole("tab", { name: "Editor" }));
    expect(container.querySelector(".ide-workspace-pane")).not.toHaveAttribute("hidden");
    expect(container.querySelector(".ide-thread-pane")).toHaveAttribute("hidden");

    // Verify >=44px touch targets, full-bleed narrow sheet (zero clipped slivers), and zero-overflow guards in stylesheets.
    const dockCss = readFileSync(join(process.cwd(), "src/features/ide/chrome/ideDock.css"), "utf8");
    const ideCss = readFileSync(join(process.cwd(), "src/features/ide/ideWorkspace.css"), "utf8");
    expect(dockCss).toMatch(/\.ide-narrow-tab\s*\{[^}]*min-height:\s*44px;/s);
    expect(dockCss).toMatch(/\.ide-dock-fix\s*\{[^}]*min-height:\s*44px;/s);
    expect(ideCss).toMatch(/\.code-grid\[data-narrow\] \.code-tools\s*\{[^}]*width:\s*100% !important;/s);
    expect(ideCss).toMatch(/\.code-narrow-close\s*\{[^}]*min-height:\s*44px;/s);
    expect(ideCss).toMatch(/@media \(max-width: 720px\)\s*\{[^}]*overflow-x:\s*clip;/s);
  });

  it("supports keyboard arrow navigation on NarrowIdeTabs and disables Terminal in read-only browser mode", () => {
    const onSelect = vi.fn();
    render(<NarrowIdeTabs activeTab="editor" terminalDisabled onSelect={onSelect} />);
    expect(screen.getByRole("tab", { name: "Terminal" })).toBeDisabled();
    fireEvent.keyDown(screen.getByRole("tab", { name: "Editor" }), { key: "ArrowRight" });
    expect(onSelect).toHaveBeenCalledWith("thread");
  });

  it("aligns Windows titlebar breakpoints (<1160px, >=1160px, <=599px), layers Dark/Light/Dim surfaces, and renders styled #ide-mode-unavailable-narrow", async () => {
    const fetchMock = vi.spyOn(globalThis, "fetch");
    const origFetch = fetchMock.getMockImplementation();
    fetchMock.mockImplementation(async (input, init) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      if (url.includes("/api/shell")) {
        return new Response(JSON.stringify({ attached: true }), { status: 200, headers: { "content-type": "application/json" } });
      }
      if (url.includes("/api/info")) {
        return new Response(JSON.stringify({ platform: "windows", version: "1.0.0", remote: false }), { status: 200, headers: { "content-type": "application/json" } });
      }
      return origFetch ? origFetch(input, init) : new Response("{}", { status: 200 });
    });

    const winBar = render(<TitleBar layout="medium" navShown={false} code />);
    await waitFor(() => {
      expect(document.documentElement.dataset.windowFrame).toBe("windows");
      expect(document.documentElement.dataset.platform).toBe("windows");
      expect(document.documentElement.classList.contains("window-translucent")).toBe(true);
    });
    for (const bp of ["medium", "wide", "phone"] as const) {
      winBar.rerender(<TitleBar layout={bp} navShown={false} code />);
      const bar = winBar.container.querySelector(".titlebar");
      expect(bar).toHaveAttribute("data-frame", "windows");
      expect(bar).toHaveAttribute("data-code", "true");
      expect(bar).toHaveAttribute("data-bar", "row");
      expect(bar?.querySelector(".logo")).toBeNull();
    }
    winBar.unmount();

    const windowFrameCss = readFileSync(join(process.cwd(), "src/styles/windowFrame.css"), "utf8");
    const shellCss = readFileSync(join(process.cwd(), "src/styles/shell.css"), "utf8");
    const ideWorkspaceCss = readFileSync(join(process.cwd(), "src/features/ide/ideWorkspace.css"), "utf8");
    const tokensCss = readFileSync(join(process.cwd(), "src/styles/tokens.css"), "utf8");

    expect(ideWorkspaceCss).not.toMatch(/max\(140px/);
    expect(shellCss).toContain('html.window-translucent[data-platform="windows"] body');
    expect(shellCss).toContain('html.window-translucent[data-platform="windows"] .shell');
    expect(windowFrameCss).toMatch(/\[data-ide-integrated="true"\]:not\(\[data-settings="true"\]\)\s*\{\s*--titlebar-h:\s*44px;/);
    // The bar never has a row of its own above the page, so Code has no padding to undo.
    expect(windowFrameCss).not.toMatch(/\.shell[^{]*\{[^}]*padding-top:\s*var\(--titlebar-h\)/);
    expect(windowFrameCss).toMatch(/\.titlebar\[data-code="true"\]\[data-frame="windows"\]\s*\.window-controls\s*\{\s*position:\s*static;/);
    expect(windowFrameCss).toMatch(/@media \(max-width: 599px\)\s*\{[\s\S]*\.titlebar\[data-code="true"\]\[data-frame="windows"\]\s*>\s*\.titlebar-end\s*\{[\s\S]*padding-right:\s*0;[\s\S]*overflow:\s*visible;/);

    const darkBlock = tokensCss.slice(tokensCss.indexOf(':root[data-theme="dark"] {'));
    expect(darkBlock).toContain("--color-background: #0a0a0a;");
    expect(darkBlock).toContain("--color-surface: #111113;");
    expect(darkBlock).toContain("--color-raised: #18181b;");
    expect(darkBlock).toContain("--color-sidebar: #000000;");
    expect(darkBlock).toContain("--surface-vibrancy:");

    const status: IdeStatus = {
      available: true,
      mode: "ide",
      dock: "hidden",
      host: "rscode-gpui",
      project_id: "p-atlas",
      worktree_path: "/repo/atlas",
      active_file: { path: "src/main.rs", line: 42, column: 1 },
      reason: null,
    };
    const { container, rerender } = render(<NativeIdeFallback status={status} narrow />);
    expect(container.querySelector("#ide-mode-unavailable-narrow")).toBeVisible();
    expect(screen.getByRole("heading", { name: "Code needs a wider window" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Return to Chat" })).toBeVisible();

    rerender(<NativeIdeFallback status={status} narrow={false} />);
    expect(container.querySelector("#ide-mode-unavailable-narrow")).toBeNull();
    expect(screen.getByRole("heading", { name: "Code is open in the desktop IDE" })).toBeVisible();
    expect(screen.getByText("src/main.rs:42")).toBeVisible();

    useIdeMode.setState({ status });
    vi.mocked(ideApi.setMode).mockResolvedValueOnce({ ...status, mode: "ade" });

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Return to Chat" }));
    });
    expect(ideApi.setMode).toHaveBeenCalledWith({ mode: "ade", dock: null });
    expect(useIdeMode.getState().status?.mode).toBe("ade");
  });

  it("formats checkout pills without repeating the project name and resolves active Chat context", () => {
    expect(
      formatCheckoutPill({
        projectName: "Atlas",
        branch: "main",
        repoName: "Atlas",
        worktreeName: "atlas",
        isMainWorktree: true,
        repoCount: 1,
      }),
    ).toEqual({ project: "Atlas", branch: "main", badge: null });

    expect(
      formatCheckoutPill({
        projectName: "Atlas",
        branch: "feat/nav",
        repoName: "orbyn-web",
        worktreeName: "feat-nav",
        isMainWorktree: false,
        repoCount: 2,
      }),
    ).toEqual({ project: "Atlas", branch: "feat/nav", badge: "orbyn-web" });

    expect(formatFileContextLabel({ path: "src/a/b.ts", line: 8, endLine: 8 })).toBe("b.ts:8");
    expect(formatFileContextLabel({ path: "src/a/b.ts", line: 8, endLine: 15 })).toBe("b.ts:8–15");
    expect(resolveChatContextForCode({ name: "thread", id: "t-narrow" }, { "t-narrow": activeThread })).toEqual({
      projectId: "p-atlas",
      worktreePath: "/repo/atlas",
      threadId: "t-narrow",
    });
  });

  it("restores focus off document.body when dismissing narrow tool drawer via Close pane or Escape", async () => {
    render(<Shell />);
    await waitFor(() => expect(useIdeMode.getState().chrome?.projectId).toBe("p-atlas"));
    fireEvent.click(screen.getByRole("tab", { name: "Explorer" }));
    await screen.findByRole("button", { name: "App.tsx" });

    // Dismissing via Close pane moves focus off document.body to active NarrowIdeTabs button.
    const closeBtn = screen.getByRole("button", { name: "Close pane" });
    closeBtn.focus();
    fireEvent.click(closeBtn);
    await waitFor(() => expect(screen.queryByRole("button", { name: "Close pane" })).toBeNull());
    await waitFor(() => expect(screen.getByRole("tab", { name: "Editor" })).toHaveFocus());

    // Re-open Explorer and dismiss via Escape; focus returns cleanly off document.body.
    fireEvent.click(screen.getByRole("tab", { name: "Explorer" }));
    const fileBtn = await screen.findByRole("button", { name: "App.tsx" });
    fileBtn.focus();
    fireEvent.keyDown(window, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("button", { name: "Close pane" })).toBeNull());
    await waitFor(() => expect(screen.getByRole("tab", { name: "Editor" })).toHaveFocus());
  });
});
