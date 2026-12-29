import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Project } from "../../../api/types";
import { onShellEvent } from "../../../app/shell/events";
import { acceptsCommand } from "../../../app/shell/navigation/surface";
import { TitleBar } from "../../../app/TitleBar";
import type { ExplorerWorktree } from "../../../generated/ExplorerWorktree";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch, withTauriBridge } from "../../../test-support";
import { useExplorer } from "../../workspace";
import type { EditorCommand, EditorTarget } from "../CodeEditor";
import { IdeWorkspace } from "../IdeWorkspace";
import { useIdeMode } from "../ideModeStore";
import { evictSession, sessionFor } from "../session/codeSession";
import { Workbench } from "../Workbench";
import { handleNativeFileDrop, relativePathWithinRoot } from "../workbench/nativeFileDrop";

const mocks = vi.hoisted(() => ({
  personKey: true,
  editorRuns: [] as Array<{ path: string; command: EditorCommand }>,
  codeRoots: vi.fn(),
  tree: vi.fn(),
  read: vi.fn(),
  save: vi.fn(),
  openOutside: vi.fn(),
  diff: vi.fn(),
}));

vi.mock("../../../api/personKey", () => ({
  canSendPersonKey: () => mocks.personKey,
  personKeyHeader: async () => ({}),
}));

vi.mock("../../repos", () => ({
  useRepos: () => ({ view: null, reload: vi.fn() }),
  canPickFolder: () => false,
}));

vi.mock("../api", () => ({
  checkoutApi: () => ({
    tree: mocks.tree,
    read: mocks.read,
    save: mocks.save,
    search: vi.fn(async () => ({ hits: [], truncated: false })),
    diff: mocks.diff,
    stage: vi.fn(),
    fileAction: vi.fn(),
    openOutside: mocks.openOutside,
    terminals: vi.fn(async () => []),
  }),
  codeRoots: mocks.codeRoots,
  ideApi: { status: vi.fn(), setMode: vi.fn(), openFile: vi.fn() },
}));

vi.mock("../CodeEditor", async () => {
  const React = await import("react");
  return {
    CodeEditor: ({
      doc,
      onFocus,
      onUnmount,
    }: {
      doc: { file: { path: string }; text: string };
      onFocus(target: EditorTarget, path: string, point: { line: number; column: number }): void;
      onUnmount?(target: EditorTarget, path: string): void;
    }) => {
      const path = doc.file.path;
      const focusRef = React.useRef(onFocus);
      const unmountRef = React.useRef(onUnmount);
      React.useLayoutEffect(() => {
        focusRef.current = onFocus;
        unmountRef.current = onUnmount;
      });
      React.useLayoutEffect(() => {
        const target: EditorTarget = {
          run(command) {
            mocks.editorRuns.push({ path, command });
          },
          selection: () => null,
        };
        focusRef.current(target, path, { line: 1, column: 1 });
        return () => unmountRef.current?.(target, path);
      }, [path]);
      return <textarea aria-label={path} readOnly value={doc.text} />;
    },
  };
});

vi.mock("../terminal/CodeTerminal", () => ({
  CodeTerminal: ({ onClose }: { onClose(): void }) => (
    <div data-testid="mock-code-terminal">
      <button type="button" onClick={onClose}>Close shell</button>
    </div>
  ),
}));

const worktreeAtlas: ExplorerWorktree = {
  id: "wt-atlas",
  path: "/repo/atlas",
  branch: "main",
  name: "atlas",
  checkout_revision: "rev-atlas",
  is_main: true,
  detached: false,
  head: "abc1234",
  is_subfolder: false,
  read_only: false,
  read_only_reason: null,
  dirty: null,
  threads: [],
};

const worktreeBeta: ExplorerWorktree = {
  ...worktreeAtlas,
  id: "wt-beta",
  path: "/repo/beta",
  name: "beta",
  checkout_revision: "rev-beta",
};

const projectAtlas: Project = {
  id: "p-atlas",
  name: "Atlas",
  path: "/repo/atlas",
  trusted: true,
  is_git: true,
  created_at: "",
  managed: false,
  scratch: false,
};

const projectBeta: Project = {
  ...projectAtlas,
  id: "p-beta",
  name: "Beta",
  path: "/repo/beta",
};

const makeFile = (path: string, content = "hello\n", revision = "r1") => ({
  path,
  content,
  revision,
  read_only: false,
  size: content.length,
  max_bytes: 1024 * 1024,
  binary: false,
  truncated: false,
});

describe("IDE native menus (IDE-029) & Finder drop (IDE-044)", () => {
  beforeEach(() => {
    installMockFetch();
    vi.clearAllMocks();
    mocks.personKey = true;
    mocks.editorRuns = [];
    mocks.diff.mockResolvedValue([]);
    mocks.tree.mockResolvedValue({ path: "", entries: [], truncated: false });
    mocks.read.mockImplementation(async (path: string) => makeFile(path));
    mocks.save.mockImplementation(async ({ path, content }: { path: string; content: string }) =>
      makeFile(path, content, "r2"),
    );
    mocks.openOutside.mockResolvedValue(undefined);
    mocks.codeRoots.mockResolvedValue({ project_id: "p-atlas", git: true, worktrees: [worktreeAtlas] });
    useUi.setState({ toasts: [], palette: null });
    useExplorer.getState().reset();
    useWorkspace.setState({
      projects: { data: [projectAtlas, projectBeta], loading: false, error: null },
    });
    useIdeMode.setState({
      status: null,
      localMode: "ide",
      localDock: "docked",
      location: null,
      inheritedContext: null,
      narrowThreadActive: false,
    });
  });

  afterEach(() => {
    cleanup();
    withTauriBridge();
    evictSession({ projectId: "p-atlas", worktreeId: "wt-atlas", revision: "rev-atlas" });
    useIdeMode.setState({ status: null, localMode: "ade", localDock: "docked", location: null });
  });

  it("allows all 13 ide.* menu commands only in Code mode and blocks Command Palette in Code", () => {
    const ideCommands = [
      "ide.openFolder",
      "ide.save",
      "ide.saveAll",
      "ide.closeTab",
      "ide.reveal",
      "ide.find",
      "ide.replace",
      "ide.toggleExplorer",
      "ide.toggleTerminal",
      "ide.toggleChat",
      "ide.splitEditor",
      "ide.goToFile",
      "ide.goToLine",
    ];

    useIdeMode.setState({ localMode: "ide", status: null });
    for (const cmd of ideCommands) expect(acceptsCommand(cmd), cmd).toBe(true);
    expect(acceptsCommand("commandPalette.toggle")).toBe(false);

    useIdeMode.setState({ localMode: "ade", status: null });
    for (const cmd of ideCommands) expect(acceptsCommand(cmd), cmd).toBe(false);
    expect(acceptsCommand("commandPalette.toggle")).toBe(true);
  });

  it("syncs set_code_menu_state via TitleBar when entering and leaving Code mode", () => {
    const invoke = vi.fn();
    withTauriBridge(invoke);

    const view = render(<TitleBar layout="wide" navShown code={false} />);
    expect(invoke).toHaveBeenCalledWith("set_code_menu_state", { active: false });

    view.rerender(<TitleBar layout="wide" navShown={false} code />);
    expect(invoke).toHaveBeenCalledWith("set_code_menu_state", { active: true });

    view.unmount();
    const menuCalls = invoke.mock.calls.filter(([cmd]) => cmd === "set_code_menu_state");
    expect(menuCalls.at(-1)).toEqual(["set_code_menu_state", { active: false }]);
  });

  it("keeps a dirty draft while the person key is unavailable and restores desktop menu actions on recovery", async () => {
    const session = sessionFor({ projectId: "p-atlas", worktreeId: "wt-atlas", revision: "rev-atlas" });
    await session.open("draft.ts", true);
    session.update("draft.ts", { text: "unsaved draft" });
    const workspace = () => (
      <Workbench session={session} row={worktreeAtlas} git refreshed={0} refreshCheckout={vi.fn()} />
    );
    const run = (command: "ide.save" | "ide.saveAll" | "ide.reveal" | "ide.toggleTerminal" | "ide.find") =>
      act(() => onShellEvent({ type: "command", command }));

    mocks.personKey = false;
    const { rerender } = render(workspace());
    await screen.findByLabelText("draft.ts");
    run("ide.find");
    expect(mocks.editorRuns).toEqual([{ path: "draft.ts", command: "find" }]);
    run("ide.save");
    run("ide.saveAll");
    run("ide.reveal");
    run("ide.toggleTerminal");
    expect(mocks.save).not.toHaveBeenCalled();
    expect(mocks.openOutside).not.toHaveBeenCalled();
    expect(session.store.getState().terminal).toBe(false);
    expect(session.find("draft.ts")?.text).toBe("unsaved draft");

    mocks.personKey = true;
    rerender(workspace());
    run("ide.reveal");
    run("ide.toggleTerminal");
    run("ide.save");
    expect(mocks.openOutside).toHaveBeenCalledExactlyOnceWith({ path: "draft.ts", reveal: true });
    expect(session.store.getState().terminal).toBe(true);
    await waitFor(() => expect(mocks.save).toHaveBeenCalledExactlyOnceWith({
      path: "draft.ts", content: "unsaved draft", base_revision: "r1",
    }));
  });

  it("executes every File, Edit, View, and Go ide.* menu command on live Workbench and IdeWorkspace", async () => {
    const root = { projectId: "p-atlas", worktreeId: "wt-atlas", revision: "rev-atlas" };
    const session = sessionFor(root);
    await session.open("a.ts", true);
    await session.open("b.ts", true);
    session.update("a.ts", { text: "edited a\n" });
    session.update("b.ts", { text: "edited b\n" });

    render(
      <Workbench
        session={session}
        row={worktreeAtlas}
        git
        refreshed={0}
        refreshCheckout={vi.fn()}
      />,
    );
    await screen.findByLabelText("b.ts");

    // Edit > Find, Replace; Go > Go to Line
    act(() => onShellEvent({ type: "command", command: "ide.find" }));
    act(() => onShellEvent({ type: "command", command: "ide.replace" }));
    act(() => onShellEvent({ type: "command", command: "ide.goToLine" }));
    expect(mocks.editorRuns).toEqual([
      { path: "b.ts", command: "find" },
      { path: "b.ts", command: "replace" },
      { path: "b.ts", command: "line" },
    ]);

    // File > Reveal
    act(() => onShellEvent({ type: "command", command: "ide.reveal" }));
    await waitFor(() => expect(mocks.openOutside).toHaveBeenCalledWith({ path: "b.ts", reveal: true }));

    // View > Split Editor
    expect(session.store.getState().second).toBeNull();
    act(() => onShellEvent({ type: "command", command: "ide.splitEditor" }));
    expect(session.store.getState().second).toBe("a.ts");

    // View > Toggle Explorer & Toggle Terminal & Toggle Chat
    expect(session.store.getState().tool).toBe("Explorer");
    act(() => onShellEvent({ type: "command", command: "ide.toggleExplorer" }));
    expect(session.store.getState().tool).toBeNull();
    act(() => onShellEvent({ type: "command", command: "ide.toggleExplorer" }));
    expect(session.store.getState().tool).toBe("Explorer");

    expect(session.store.getState().terminal).toBe(false);
    act(() => onShellEvent({ type: "command", command: "ide.toggleTerminal" }));
    expect(session.store.getState().terminal).toBe(true);

    expect(useIdeMode.getState().localDock).toBe("docked");
    act(() => onShellEvent({ type: "command", command: "ide.toggleChat" }));
    expect(useIdeMode.getState().localDock).toBe("hidden");

    // File > Save saves the focused split pane (a.ts); File > Save All saves remaining dirty b.ts
    act(() => onShellEvent({ type: "command", command: "ide.save" }));
    await waitFor(() =>
      expect(mocks.save).toHaveBeenCalledWith({ path: "a.ts", content: "edited a\n", base_revision: "r1" }),
    );
    act(() => onShellEvent({ type: "command", command: "ide.saveAll" }));
    await waitFor(() =>
      expect(mocks.save).toHaveBeenCalledWith({ path: "b.ts", content: "edited b\n", base_revision: "r1" }),
    );

    // File > Close Tab closes clean focused tab a.ts
    act(() => onShellEvent({ type: "command", command: "ide.closeTab" }));
    expect(session.find("a.ts")).toBeUndefined();

    // Go > Go to File opens the file picker dialog
    act(() => onShellEvent({ type: "command", command: "ide.goToFile" }));
    expect(await screen.findByRole("dialog")).toBeVisible();
  });

  it("opens RootPicker on File > Open Folder menu command in IdeWorkspace", async () => {
    useIdeMode.setState({ inheritedContext: { projectId: "p-atlas" } });
    render(<IdeWorkspace hosted />);
    await waitFor(() => expect(mocks.codeRoots).toHaveBeenCalledWith("p-atlas", undefined, expect.any(AbortSignal)));

    act(() => onShellEvent({ type: "command", command: "ide.openFolder" }));
    expect(await screen.findByRole("dialog")).toBeVisible();
  });

  it("computes relative paths safely across POSIX and Windows roots and rejects traversal", () => {
    expect(relativePathWithinRoot("/repo/atlas", "/repo/atlas/src/index.ts")).toBe("src/index.ts");
    expect(relativePathWithinRoot("/repo/atlas/", "/repo/atlas")).toBe("");
    expect(relativePathWithinRoot("/repo/atlas", "/repo/atlas-other/index.ts")).toBeNull();
    expect(relativePathWithinRoot("/repo/atlas", "/repo/atlas/../beta/a.ts")).toBeNull();
    expect(relativePathWithinRoot("/Repo/Atlas", "/repo/atlas/src/index.ts")).toBeNull();
    expect(relativePathWithinRoot("C:\\Repo\\Atlas", "c:\\repo\\atlas\\src\\Main.rs")).toBe("src/Main.rs");
    expect(relativePathWithinRoot("C:\\Repo\\Atlas", "\\\\?\\C:\\Repo\\Atlas\\src\\Main.rs")).toBe("src/Main.rs");
    expect(relativePathWithinRoot("\\\\server\\share\\atlas", "\\\\?\\UNC\\server\\share\\atlas\\a.ts")).toBe("a.ts");
  });

  it("handles orbyn:native-file-drop for active checkout files/folders, other known projects, and external paths", async () => {
    const root = { projectId: "p-atlas", worktreeId: "wt-atlas", revision: "rev-atlas" };
    const session = sessionFor(root);
    useExplorer.setState({
      worktrees: {
        "p-beta": {
          data: { project_id: "p-beta", git: true, worktrees: [worktreeBeta] },
          loading: false,
          error: null,
        },
      },
    });
    const active = {
      projectId: "p-atlas",
      row: worktreeAtlas,
      rows: [worktreeAtlas],
      session,
    };

    // 1. Dropped file inside active checkout opens pinned in session.
    await handleNativeFileDrop(["/repo/atlas/src/app.ts"], active, [projectAtlas, projectBeta]);
    expect(session.find("src/app.ts")?.pinned).toBe(true);
    expect(session.store.getState().active).toBe("src/app.ts");

    // 2. Dropped folder inside active checkout expands in Explorer without leaving a read error.
    mocks.read.mockRejectedValueOnce(new Error("That path is not a file."));
    mocks.tree.mockResolvedValueOnce({ path: "src/ui", entries: [], truncated: false });
    await handleNativeFileDrop(["/repo/atlas/src/ui"], active, [projectAtlas, projectBeta]);
    expect(session.store.getState().error).toBe("");
    expect(session.store.getState().expanded).toContain("src/ui");
    expect(session.store.getState().tool).toBe("Explorer");

    // 3. Dropped file inside another known worktree probes tree (rejects for file) and opens via openCodeLocation.
    mocks.tree.mockRejectedValueOnce(new Error("Not a directory"));
    await handleNativeFileDrop(["/repo/beta/lib/core.rs"], active, [projectAtlas, projectBeta]);
    expect(useIdeMode.getState().location).toMatchObject({
      project_id: "p-beta",
      worktreeId: "wt-beta",
      worktreePath: "/repo/beta",
      path: "lib/core.rs",
    });
    expect(useIdeMode.getState().location?.directory).toBeUndefined();

    // 3b. Dropped folder (no trailing slash) inside another known worktree probes tree and passes directory: true.
    mocks.tree.mockResolvedValueOnce({ path: "lib/ui", entries: [], truncated: false });
    await handleNativeFileDrop(["/repo/beta/lib/ui"], active, [projectAtlas, projectBeta]);
    expect(useIdeMode.getState().location).toMatchObject({
      project_id: "p-beta",
      worktreeId: "wt-beta",
      worktreePath: "/repo/beta",
      path: "lib/ui",
      directory: true,
    });

    // 4. Unrecognized external path shows non-destructive Open Folder guidance toast.
    await handleNativeFileDrop(["/Users/someone/Downloads/notes.md"], active, [projectAtlas, projectBeta]);
    expect(useUi.getState().toasts.at(-1)?.text).toContain("Open Folder");

    // 5. Plain browser context without person key ignores native drop events.
    mocks.personKey = false;
    useUi.setState({ toasts: [] });
    await handleNativeFileDrop(["/Users/someone/Downloads/other.md"], active, [projectAtlas, projectBeta]);
    expect(useUi.getState().toasts).toHaveLength(0);
  });

  it("leaves native drops alone while the narrow Thread tab hides Code", async () => {
    const session = sessionFor({ projectId: "p-atlas", worktreeId: "wt-atlas", revision: "rev-atlas" });
    const active = { projectId: "p-atlas", row: worktreeAtlas, rows: [worktreeAtlas], session };
    const pane = (hidden: boolean) => (
      <div className="ide-workspace-pane" hidden={hidden}>
        <section className="code-workspace" />
      </div>
    );
    const { rerender } = render(pane(true));
    await handleNativeFileDrop(["/repo/atlas/src/app.ts", "/outside/unknown.txt"], active, [projectAtlas]);
    expect(session.find("src/app.ts")).toBeUndefined();
    expect(useUi.getState().toasts).toHaveLength(0);

    rerender(pane(false));
    await handleNativeFileDrop(["/repo/atlas/src/app.ts"], active, [projectAtlas]);
    expect(session.find("src/app.ts")?.pinned).toBe(true);
  });

  it("allows workbench menu commands from the narrow Thread tab but blocks them behind Settings overlay", async () => {
    const root = { projectId: "p-atlas", worktreeId: "wt-atlas", revision: "rev-atlas" };
    const session = sessionFor(root);
    session.store.setState({ tool: null });
    useIdeMode.setState({ narrowThreadActive: true, localDock: "docked" });

    const { rerender } = render(
      <div className="main-view">
        <div className="ide-workspace-pane" hidden>
          <section className="code-workspace">
            <Workbench session={session} row={worktreeAtlas} git refreshed={0} refreshCheckout={vi.fn()} />
          </section>
        </div>
      </div>,
    );

    // Narrow Thread tab hides .ide-workspace-pane, NOT .main-view: commands switch back cleanly.
    act(() => onShellEvent({ type: "command", command: "ide.toggleExplorer" }));
    expect(useIdeMode.getState().narrowThreadActive).toBe(false);
    expect(session.store.getState().tool).toBe("Explorer");

    // Settings overlay hides .main-view: workbench commands and ide.toggleChat must not fire behind Settings.
    rerender(
      <div className="main-view" hidden>
        <div className="ide-workspace-pane">
          <section className="code-workspace">
            <Workbench session={session} row={worktreeAtlas} git refreshed={0} refreshCheckout={vi.fn()} />
          </section>
        </div>
      </div>,
    );
    act(() => onShellEvent({ type: "command", command: "ide.toggleExplorer" }));
    expect(session.store.getState().tool).toBe("Explorer");
    act(() => onShellEvent({ type: "command", command: "ide.toggleChat" }));
    expect(useIdeMode.getState().localDock).toBe("docked");
  });

  it("receives window orbyn:native-file-drop events inside mounted IdeWorkspace", async () => {
    useIdeMode.setState({ inheritedContext: { projectId: "p-atlas" } });
    render(<IdeWorkspace hosted />);
    await waitFor(() => expect(mocks.codeRoots).toHaveBeenCalledWith("p-atlas", undefined, expect.any(AbortSignal)));

    await act(async () => {
      window.dispatchEvent(
        new CustomEvent("orbyn:native-file-drop", {
          detail: { paths: ["/repo/atlas/README.md"] },
        }),
      );
    });
    expect(await screen.findByLabelText("README.md")).toBeVisible();

    await act(async () => {
      window.dispatchEvent(
        new CustomEvent("orbyn:native-file-drop", {
          detail: { paths: ["/outside/unknown.txt"] },
        }),
      );
    });
    await waitFor(() => expect(useUi.getState().toasts.at(-1)?.text).toContain("Open Folder"));
  });
});
