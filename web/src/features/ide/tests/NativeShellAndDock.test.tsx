import { EditorView } from "@codemirror/view";
import { EditorState } from "@codemirror/state";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Project, Thread } from "../../../api/types";
import type { ExplorerWorktree } from "../../../generated/ExplorerWorktree";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { fireAltGr, installMockFetch } from "../../../test-support";
import { TitleBar } from "../../../app/TitleBar";
import { Shell } from "../../../app/shell/Shell";
import { useIdeMode } from "../ideModeStore";
import { DockedThreadBar } from "../chrome/DockedThreadBar";
import { SessionChromeSync } from "../chrome/SessionChromeSync";
import { sessionFor } from "../session/codeSession";
import { offerToChat } from "../tools/chatDrop";

const mocks = vi.hoisted(() => ({
  layout: "wide" as "phone" | "small" | "medium" | "wide" | "xwide",
  narrowMedia: false,
  codeRoots: vi.fn(),
  tree: vi.fn(),
  read: vi.fn(),
  diff: vi.fn(),
  routeMountCount: 0,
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
    RouteView: ({
      route,
      onScreen,
    }: {
      route: { name: string; id?: string };
      onScreen(key: string): void;
    }) => {
      const [draft, setDraft] = React.useState("");
      React.useEffect(() => { mocks.routeMountCount += 1; }, []);
      React.useEffect(() => {
        onScreen(route.name === "thread" ? `#/threads/${route.id}` : `#/${route.name}`);
      }, [route, onScreen]);
      return (
        <div data-testid="live-route-view" data-route={route.name}>
          <div className="composer">
            <textarea
              aria-label="Docked thread composer"
              value={draft}
              onChange={(e) => setDraft(e.target.value)}
            />
          </div>
        </div>
      );
    },
  };
});

vi.mock("../../voice", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../../voice")>();
  return {
    ...actual,
    VoiceRuntime: () => <div data-testid="voice-runtime" />,
    LivePillCoordinator: () => null,
    FloatingVoicePill: () => <div data-testid="floating-voice-pill" />,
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

const featureWorktree: ExplorerWorktree = {
  ...mainWorktree,
  id: "wt-feat",
  path: "/repo/atlas-wt/feat-nav",
  branch: "feat/nav",
  name: "feat-nav",
  is_main: false,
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
  id: "t-chat",
  project_id: "p-atlas",
  title: "Ship native shell",
  cwd: "/repo/atlas-wt/feat-nav",
  worktree: { path: "/repo/atlas-wt/feat-nav", branch: "feat/nav", base: "main" },
  scratch: false,
  project_removed: false,
  active_run: null,
} as unknown as Thread;

describe("IDE-P08 unified native topbar and docked live thread", () => {
  beforeEach(() => {
    installMockFetch();
    mocks.layout = "wide";
    mocks.narrowMedia = false;
    mocks.routeMountCount = 0;
    sessionStorage.clear();
    localStorage.clear();
    window.location.hash = "#/threads/t-chat";
    document.documentElement.classList.remove("window-translucent");
    delete document.documentElement.dataset.platform;
    delete document.documentElement.dataset.windowFrame;
    delete window.__TAURI_INTERNALS__;
    useComposerChips.setState({ chips: {}, sent: {}, reviewDrafts: {} });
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
      localMode: "ade",
      localDock: "docked",
      busy: false,
      lastError: null,
    });
    mocks.codeRoots.mockResolvedValue({
      project_id: projectA.id,
      git: true,
      worktrees: [mainWorktree, featureWorktree],
    });
    mocks.tree.mockResolvedValue({ entries: [{ path: "src/Shell.tsx", name: "Shell.tsx", kind: "file" }] });
    mocks.read.mockResolvedValue({
      path: "src/Shell.tsx",
      content: "export function Shell() {\n  return null;\n}\n",
      revision: "r1",
      read_only: false,
      size: 42,
      max_bytes: 1024,
      binary: false,
      truncated: false,
    });
    mocks.diff.mockResolvedValue([]);
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
    delete window.__TAURI_INTERNALS__;
    document.documentElement.classList.remove("window-translucent");
    delete document.documentElement.dataset.platform;
    delete document.documentElement.dataset.windowFrame;
    useUi.getState().setIdeIntegrated(false);
  });

  it("renders a single unified draggable Code topbar with zero Logo, single project · branch pill, Back to Chat cue, and Settings-over-Code reset", async () => {
    const invoke = vi.fn();
    window.__TAURI_INTERNALS__ = { invoke };
    const fetchMock = vi.spyOn(globalThis, "fetch");
    const origFetch = fetchMock.getMockImplementation();
    fetchMock.mockImplementation(async (input, init) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      if (url.includes("/api/shell")) {
        return new Response(JSON.stringify({ attached: true }), { status: 200, headers: { "content-type": "application/json" } });
      }
      if (url.includes("/api/info")) {
        return new Response(JSON.stringify({ platform: "macos", version: "1.0.0", remote: false }), { status: 200, headers: { "content-type": "application/json" } });
      }
      return origFetch ? origFetch(input, init) : new Response("{}", { status: 200 });
    });

    const toggleExplorer = vi.fn();
    const openQuickOpen = vi.fn();
    const switchFolder = vi.fn();
    useIdeMode.setState({
      localMode: "ide",
      backToChat: true,
      chrome: {
        projectId: "p-atlas",
        projectName: "Atlas",
        projectPath: "/repo/atlas",
        branch: "feat/nav",
        repoName: "Atlas",
        worktreeId: "wt-feat",
        worktreeName: "feat-nav",
        isMainWorktree: false,
        repos: [{ id: "p-atlas", name: "Atlas" }],
        checkouts: [
          { id: "wt-main", name: "atlas", branch: "main", path: "/repo/atlas", isMain: true },
          { id: "wt-feat", name: "feat-nav", branch: "feat/nav", path: "/repo/atlas-wt/feat-nav", isMain: false },
        ],
        explorerOpen: true,
        terminalOpen: false,
        browserReadOnly: false,
        activeFile: { path: "src/Shell.tsx", line: 12 },
        switchFolder,
        selectRepo: vi.fn(),
        selectCheckout: vi.fn(),
        refreshCheckout: vi.fn(),
        toggleExplorer,
        toggleTerminal: vi.fn(),
        openExplorer: vi.fn(),
        openEditor: vi.fn(),
        openTerminal: vi.fn(),
        openQuickOpen,
        readSelection: () => null,
      },
    });

    const { container, rerender } = render(<TitleBar layout="wide" navShown={false} code />);

    // Forbidden <Logo /> must never appear in Code titlebar.
    expect(container.querySelector(".logo")).toBeNull();
    const header = container.querySelector(".titlebar");
    expect(header).toHaveAttribute("data-code", "true");
    expect(header).toHaveAttribute("data-bar", "row");

    await waitFor(() => {
      expect(document.documentElement.classList.contains("window-translucent")).toBe(true);
      expect(document.documentElement.dataset.platform).toBe("macos");
    });

    const pill = screen.getByRole("button", { name: "Atlas · feat/nav · feat-nav" });
    expect(pill).toBeVisible();
    expect((pill.textContent?.match(/Atlas/g) ?? []).length).toBe(1);

    const dragLayer = container.querySelector<HTMLElement>(".titlebar-drag")!;
    expect(dragLayer).toHaveAttribute("data-hot");
    fireEvent.mouseDown(dragLayer, { button: 0, clientX: 200, clientY: 16 });
    expect(invoke).toHaveBeenCalledWith("plugin:window|start_dragging");
    fireEvent.mouseDown(dragLayer, { button: 0, clientX: 200, clientY: 16 });
    fireEvent.mouseUp(dragLayer, { button: 0, clientX: 200, clientY: 16 });
    expect(invoke).toHaveBeenCalledWith("plugin:window|internal_toggle_maximize");

    fireEvent.click(screen.getByRole("button", { name: "Quick open" }));
    expect(openQuickOpen).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByRole("button", { name: "Toggle Explorer" }));
    expect(toggleExplorer).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("button", { name: "Back to Chat" })).toBeVisible();

    fireEvent.click(pill);
    const popover = screen.getByRole("dialog", { name: "Switch folder or checkout" });
    expect(popover).toBeVisible();
    // Portaled to document.body so it escapes .titlebar's z-index: 6 stacking context.
    expect(popover.parentElement).toBe(document.body);
    fireEvent.click(screen.getByRole("button", { name: /Switch folder/ }));
    expect(switchFolder).toHaveBeenCalledTimes(1);

    // Settings-over-Code resets TitleBar to code={false}.
    rerender(<TitleBar layout="wide" navShown={true} code={false} settings />);
    expect(container.querySelector(".titlebar")).not.toHaveAttribute("data-code");
    expect(dragLayer).not.toHaveAttribute("data-hot");
    expect(screen.getByRole("button", { name: "Hide sidebar" })).toBeVisible();
    expect(screen.queryByRole("button", { name: "Atlas · feat/nav · feat-nav" })).toBeNull();

    // Returning to Code restores data-hot on the drag layer and clears any stale Chat tooltip.
    dragLayer.title = "Switch to Code";
    rerender(<TitleBar layout="wide" navShown={false} code />);
    expect(dragLayer).toHaveAttribute("data-hot");
    expect(dragLayer.title).toBe("");
  });

  it("saves the current dock width on each arrow press without moving focus", async () => {
    useIdeMode.setState({ localMode: "ide" });
    const { container } = render(<Shell />);
    const splitter = await screen.findByRole("separator", { name: "Resize docked chat" });
    splitter.focus();
    fireEvent.keyDown(splitter, { key: "ArrowLeft" });
    expect(container.querySelector(".ide-thread-pane")).toHaveStyle({ width: "396px" });
    expect(localStorage.getItem("orbyn.ide.threadDockWidth")).toBe("396");
    fireEvent.keyDown(splitter, { key: "ArrowRight", shiftKey: true });
    expect(localStorage.getItem("orbyn.ide.threadDockWidth")).toBe("348");
    expect(splitter).toHaveFocus();
  });

  it("keeps live RouteView mounted across Chat -> Code -> Chat, toggles ideIntegrated, inherits Chat project/worktree, and gates FloatingVoicePill", async () => {
    const visit = (hash: string) => {
      act(() => {
        window.location.hash = hash;
        window.dispatchEvent(new HashChangeEvent("hashchange"));
      });
    };
    window.location.hash = "#/pulls";
    const { container } = render(<Shell />);
    expect(screen.getByTestId("floating-voice-pill")).toBeInTheDocument();

    visit("#/threads/t-chat");
    const routeView = await screen.findByTestId("live-route-view");
    const composer = screen.getByLabelText("Docked thread composer");
    fireEvent.change(composer, { target: { value: "keep this live draft" } });
    expect(mocks.routeMountCount).toBe(1);
    expect(useUi.getState().ideIntegrated).toBe(false);

    await act(async () => {
      await useIdeMode.getState().setMode("ide");
    });

    // RouteView stays mounted (zero unmount, composer text & exact DOM node preserved).
    expect(mocks.routeMountCount).toBe(1);
    expect(screen.getByTestId("live-route-view")).toBe(routeView);
    expect(screen.getByLabelText("Docked thread composer")).toHaveValue("keep this live draft");
    expect(useUi.getState().ideIntegrated).toBe(true);

    // Inherits active Chat project & worktree automatically (zero stacked .code-title, zero Launchpad).
    await waitFor(() => {
      expect(screen.getByRole("button", { name: "Atlas · feat/nav · feat-nav" })).toBeVisible();
    });
    expect(container.querySelector(".code-title")).toBeNull();
    expect(screen.queryByText("What are we working on today?")).toBeNull();

    // FloatingVoicePill is gated off in Code mode even on non-thread underlying routes.
    visit("#/pulls");
    expect(screen.queryByTestId("floating-voice-pill")).toBeNull();
    expect(screen.getByTestId("voice-runtime")).toBeInTheDocument();

    // Toggle docked Chat pane via button, Ctrl+Alt+B, and macOS Cmd+Option+B (event.key === "∫", code === "KeyB").
    const threadToggle = screen.getByRole("button", { name: "Toggle Chat" });
    expect(threadToggle).toHaveAttribute("aria-pressed", "true");
    fireEvent.click(threadToggle);
    expect(threadToggle).toHaveAttribute("aria-pressed", "false");
    expect(container.querySelector(".ide-thread-pane")).toHaveAttribute("hidden");
    expect(fireAltGr("{", "KeyB").defaultPrevented).toBe(false);
    expect(threadToggle).toHaveAttribute("aria-pressed", "false");
    fireEvent.keyDown(window, { key: "b", ctrlKey: true, altKey: true });
    expect(threadToggle).toHaveAttribute("aria-pressed", "true");
    expect(container.querySelector(".ide-thread-pane")).not.toHaveAttribute("hidden");
    const origPlatform = Object.getOwnPropertyDescriptor(Navigator.prototype, "platform");
    Object.defineProperty(navigator, "platform", { configurable: true, value: "MacIntel" });
    try {
      fireEvent.keyDown(window, { key: "∫", code: "KeyB", metaKey: true, altKey: true });
      expect(threadToggle).toHaveAttribute("aria-pressed", "false");
      fireEvent.keyDown(window, { key: "∫", code: "KeyB", metaKey: true, altKey: true });
      expect(threadToggle).toHaveAttribute("aria-pressed", "true");
    } finally {
      if (origPlatform) Object.defineProperty(Navigator.prototype, "platform", origPlatform);
    }

    // Settings over Code resets TitleBar code={false} while keeping useUi.ideIntegrated true
    // so hidden ThreadView's PanelHost/useEscapeClose stay suppressed behind Settings.
    visit("#/settings");
    await waitFor(() => {
      expect(container.querySelector(".titlebar")).not.toHaveAttribute("data-code");
      expect(useUi.getState().ideIntegrated).toBe(true);
    });

    // Return to Chat: RouteView never unmounted and ideIntegrated resets cleanly.
    visit("#/threads/t-chat");
    await act(async () => {
      await useIdeMode.getState().setMode("ade");
    });
    expect(mocks.routeMountCount).toBe(1);
    expect(useUi.getState().ideIntegrated).toBe(false);
    expect(screen.getByLabelText("Docked thread composer")).toHaveValue("keep this live draft");
  });

  it("shows active-file/selection chip, Fix with Orbyn sends selection into docked composer without leaving Code, and drag offer shows drop hint", () => {
    useIdeMode.setState({
      localMode: "ide",
      chrome: {
        projectId: "p-atlas",
        projectName: "Atlas",
        projectPath: "/repo/atlas",
        branch: "main",
        isMainWorktree: true,
        repos: [],
        checkouts: [],
        explorerOpen: true,
        terminalOpen: false,
        browserReadOnly: false,
        activeFile: {
          path: "src/app/Shell.tsx",
          line: 14,
          endLine: 22,
          excerpt: "export function Shell() {}",
        },
        switchFolder: vi.fn(),
        selectRepo: vi.fn(),
        selectCheckout: vi.fn(),
        refreshCheckout: vi.fn(),
        toggleExplorer: vi.fn(),
        toggleTerminal: vi.fn(),
        openExplorer: vi.fn(),
        openEditor: vi.fn(),
        openTerminal: vi.fn(),
        openQuickOpen: vi.fn(),
        readSelection: () => ({
          path: "src/app/Shell.tsx",
          selection: { line: 14, end: 22, text: "export function Shell() {}" },
        }),
      },
    });

    const onClose = vi.fn();
    const { rerender } = render(<DockedThreadBar threadId="t-chat" onClose={onClose} />);

    expect(screen.getByText("Shell.tsx:14–22")).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "Fix with Orbyn" }));

    const chips = useComposerChips.getState().chips["t-chat"];
    expect(chips).toHaveLength(1);
    expect(chips?.[0]).toMatchObject({
      kind: "file",
      path: "src/app/Shell.tsx",
      line: 14,
      endLine: 22,
      excerpt: "export function Shell() {}",
    });
    expect(useIdeMode.getState().localMode).toBe("ide");

    // When readSelection returns null (e.g. diff opened mid-render), clicking Fix does not attach stale activeFile.
    act(() => {
      const currentChrome = useIdeMode.getState().chrome!;
      useIdeMode.setState({ chrome: { ...currentChrome, readSelection: () => null } });
    });
    fireEvent.click(screen.getByRole("button", { name: "Fix with Orbyn" }));
    expect(useComposerChips.getState().chips["t-chat"]).toHaveLength(1);

    // Disables Fix with Orbyn for archived, missing, or mismatched-project threads.
    const archivedThread = {
      ...activeThread,
      id: "t-archived",
      lifecycle: { archived_at: "2026-12-01T00:00:00Z" },
    } as unknown as Thread;
    const otherProjectThread = {
      ...activeThread,
      id: "t-other",
      project_id: "p-other",
    } as unknown as Thread;
    act(() => {
      useWorkspace.setState({
        threads: {
          [activeThread.id]: activeThread,
          [archivedThread.id]: archivedThread,
          [otherProjectThread.id]: otherProjectThread,
        },
      });
    });
    rerender(<DockedThreadBar threadId="t-archived" onClose={onClose} />);
    expect(screen.getByRole("button", { name: "Fix with Orbyn" })).toBeDisabled();
    rerender(<DockedThreadBar threadId="t-other" onClose={onClose} />);
    expect(screen.getByRole("button", { name: "Fix with Orbyn" })).toBeDisabled();
    rerender(<DockedThreadBar threadId="t-missing" onClose={onClose} />);
    expect(screen.getByRole("button", { name: "Fix with Orbyn" })).toBeDisabled();

    let release!: () => void;
    act(() => {
      release = offerToChat("tok-1", () => true, vi.fn(), "Drop to attach to Chat");
    });
    expect(screen.getByRole("status")).toHaveTextContent("Drop to attach to Chat");
    act(() => release());
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("pairs split-editor selections strictly with the active split column and clears activeFile while diff view is open", () => {
    const rects = Object.getOwnPropertyDescriptor(Range.prototype, "getClientRects");
    if (!rects) Object.defineProperty(Range.prototype, "getClientRects", { configurable: true, value: () => [] });
    const session = sessionFor({ projectId: projectA.id, worktreeId: mainWorktree.id, revision: "rev-split" });
    session.store.setState({
      active: "src/primary.ts",
      second: "src/secondary.ts",
      diff: null,
      docs: [
        { file: { path: "src/primary.ts", content: "p1\np2\np3", revision: "r1", size: 8, max_bytes: 1024, read_only: false, binary: false, truncated: false }, text: "p1\np2\np3", pinned: true },
        { file: { path: "src/secondary.ts", content: "sec1\nsec2\nsec3", revision: "r2", size: 14, max_bytes: 1024, read_only: false, binary: false, truncated: false }, text: "sec1\nsec2\nsec3", pinned: true },
      ],
    });

    const { container } = render(
      <div className="code-workspace">
        <div className="code-split" data-split="true">
          <div className="code-column"><div className="code-editor" data-testid="col-0" /></div>
          <div className="code-column" data-pane-active="true"><div className="code-editor" data-testid="col-1" /></div>
        </div>
        <SessionChromeSync
          projectId={projectA.id}
          projectName={projectA.name}
          projectPath={projectA.path}
          row={mainWorktree}
          git
          repos={[]}
          checkouts={[]}
          session={session}
          browserReadOnly={false}
          switchFolder={vi.fn()}
          selectRepo={vi.fn()}
          selectCheckout={vi.fn()}
          refreshCheckout={vi.fn()}
        />
      </div>,
    );

    const view1 = new EditorView({
      parent: container.querySelector('[data-testid="col-1"]')!,
      state: EditorState.create({ doc: "sec1\nsec2\nsec3", selection: { anchor: 5, head: 14 } }),
    });
    try {
      const result = useIdeMode.getState().chrome?.readSelection();
      expect(result).toEqual({
        path: "src/secondary.ts",
        selection: { line: 2, end: 3, text: "sec2\nsec3" },
      });

      // Opening diff view clears activeFile and readSelection so stale background tab is never advertised.
      act(() => {
        session.store.setState({
          diff: { path: "src/other.ts", status: "modified", additions: 1, deletions: 0, patch: "+x" },
        });
      });
      expect(useIdeMode.getState().chrome?.activeFile).toBeNull();
      expect(useIdeMode.getState().chrome?.readSelection()).toBeNull();
    } finally {
      view1.destroy();
      if (!rects) Reflect.deleteProperty(Range.prototype, "getClientRects");
    }
  });
});
