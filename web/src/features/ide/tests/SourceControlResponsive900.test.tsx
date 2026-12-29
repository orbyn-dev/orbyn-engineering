import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ExplorerWorktree } from "../../../generated/ExplorerWorktree";
import type { FileDiff } from "../../../generated/FileDiff";
import { layoutForWidth } from "../../../lib/useLayout";
import { useUi } from "../../../product/state/ui";
import { useIdeMode } from "../ideModeStore";
import { sessionFor } from "../session/codeSession";
import { Workbench } from "../Workbench";
import { WorkbenchBanners } from "../workbench/WorkbenchDialogs";
import {
  evaluateWorkbenchPaneBudget,
  MIN_EDITOR_WIDTH_WITH_TOOL,
} from "../workbench/NarrowToolSwitch";

const apiMocks = vi.hoisted(() => ({
  tree: vi.fn(),
  read: vi.fn(),
  save: vi.fn(),
  search: vi.fn(),
  diff: vi.fn(),
  stage: vi.fn(),
  fileAction: vi.fn(),
  openOutside: vi.fn(),
}));

const testState = vi.hoisted(() => ({
  browserReadOnly: true,
  gridWidth: 0,
  resizeCallbacks: new Set<() => void>(),
}));

vi.mock("../api", () => ({ checkoutApi: () => apiMocks, codeRoots: vi.fn() }));
vi.mock("../../../api/personKey", () => ({ canSendPersonKey: () => !testState.browserReadOnly }));
vi.mock("../../../lib/useLayout", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../../../lib/useLayout")>();
  return {
    ...actual,
    useLayoutWidth: () => layoutForWidth(window.innerWidth),
  };
});
vi.mock("../tools/useFileHandoff", () => ({
  useFileHandoff: () => ({ target: undefined, running: false, attach: vi.fn(), outside: vi.fn() }),
}));
vi.mock("../CodeEditor", () => ({
  CodeEditor: ({ doc }: { doc: { file: { path: string } } }) => (
    <div data-testid="mock-editor">{doc.file.path}</div>
  ),
}));
vi.mock("../terminal/CodeTerminal", () => ({
  CodeTerminal: () => <div data-testid="mock-terminal" />,
}));

const THREE_HUNK_PATCH = [
  "diff --git a/src/app.ts b/src/app.ts",
  "--- a/src/app.ts",
  "+++ b/src/app.ts",
  "@@ -1,2 +1,2 @@",
  "-const a = 1;",
  "+const a = 10;",
  " const mid1 = true;",
  "@@ -10,2 +10,2 @@",
  "-const b = 2;",
  "+const b = 20;",
  " const mid2 = true;",
  "@@ -20,2 +20,2 @@",
  "-const c = 3;",
  "+const c = 30;",
  " export { a, b, c };",
].join("\n");

const activeWorkerWorktree: ExplorerWorktree = {
  id: "wt-main",
  path: "/workspace",
  branch: "main",
  name: "app",
  checkout_revision: "rev-1",
  is_main: true,
  detached: false,
  head: "abc1234",
  is_subfolder: false,
  read_only: true,
  read_only_reason: "other_session",
  blocking_thread_id: "t-worker",
  blocking_thread_title: "Long active worker thread handling repository refactoring",
  dirty: { changed: 1, untracked: 0, conflicted: 0 },
  threads: [{ id: "t-worker", title: "Long active worker thread handling repository refactoring", running: true }],
};

const sampleDiff: FileDiff = {
  path: "src/app.ts",
  status: "modified",
  additions: 3,
  deletions: 3,
  patch: THREE_HUNK_PATCH,
};

let seq = 0;

function setViewportAndScale(width: number, uiSize: 16 | 18 | 20) {
  const zoom = uiSize === 16 ? "" : String(uiSize / 16);
  document.documentElement.style.setProperty("zoom", zoom);
  Object.defineProperty(window, "innerWidth", { configurable: true, writable: true, value: width });
  Object.defineProperty(window, "innerHeight", { configurable: true, writable: true, value: 760 });
  const scale = uiSize / 16;
  const dockOpen = useIdeMode.getState().localDock === "docked";
  testState.gridWidth = Math.max(0, width / scale - (width >= 900 && dockOpen ? 380 : 0));
  useUi.setState((state) => ({
    ...state,
    typography: { ...state.typography, uiSize },
  }));
}

function triggerViewportResize(width: number, uiSize: 16 | 18 | 20) {
  setViewportAndScale(width, uiSize);
  fireEvent(window, new Event("resize"));
  for (const cb of testState.resizeCallbacks) cb();
}

describe("UX-607: Source Control beside Chat at 899/900/1023px and UI sizes 16/18/20", () => {
  let dockHost: HTMLDivElement | null = null;

  beforeEach(() => {
    vi.clearAllMocks();
    sessionStorage.clear();
    localStorage.clear();
    testState.browserReadOnly = true;
    testState.gridWidth = 0;
    testState.resizeCallbacks.clear();

    vi.stubGlobal("matchMedia", (query: string) => ({
      matches: /\(max-width:\s*1199px\)/.test(query) ? window.innerWidth <= 1199 : false,
      media: query,
      onchange: null,
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
      addListener: vi.fn(),
      removeListener: vi.fn(),
      dispatchEvent: vi.fn(),
    }));
    vi.stubGlobal("ResizeObserver", class {
      private cb: () => void;
      constructor(cb: () => void) { this.cb = cb; }
      observe() { testState.resizeCallbacks.add(this.cb); }
      disconnect() { testState.resizeCallbacks.delete(this.cb); }
    });
    vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockImplementation(function (this: HTMLElement) {
      if (this.classList.contains("code-grid")) return testState.gridWidth;
      if (this.classList.contains("ide-thread-pane")) return 380;
      if (this.classList.contains("ide-diff-pane")) return Math.max(0, testState.gridWidth - 45);
      return 0;
    });

    apiMocks.tree.mockResolvedValue({ entries: [] });
    apiMocks.read.mockResolvedValue(null);
    apiMocks.diff.mockResolvedValue([sampleDiff]);

    useIdeMode.setState({ topBarHosted: true, localDock: "docked", localMode: "ide" });
    dockHost = document.createElement("div");
    dockHost.className = "ide-thread-pane";
    document.body.append(dockHost);
  });

  afterEach(() => {
    cleanup();
    dockHost?.remove();
    dockHost = null;
    document.documentElement.style.removeProperty("zoom");
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it("evaluates scaled pane budgets accurately across 899, 900, and 1023 px at UI sizes 16, 18, and 20", () => {
    const cases: Array<{ width: number; uiSize: 16 | 18 | 20; expectedTooNarrow: boolean }> = [
      { width: 900, uiSize: 16, expectedTooNarrow: false },
      { width: 900, uiSize: 18, expectedTooNarrow: true },
      { width: 900, uiSize: 20, expectedTooNarrow: true },
      { width: 1023, uiSize: 16, expectedTooNarrow: false },
      { width: 1023, uiSize: 18, expectedTooNarrow: false },
      { width: 1023, uiSize: 20, expectedTooNarrow: true },
    ];
    for (const c of cases) {
      const scaled = c.width / (c.uiSize / 16);
      const res = evaluateWorkbenchPaneBudget({
        narrow: false,
        threadDockOpen: true,
        dockedInShell: true,
        gridWidth: 0,
        sidebarWidth: 252,
        dockWidth: 380,
        scaledViewportWidth: scaled,
      });
      expect(res.tooNarrowForSideBySideTool).toBe(c.expectedTooNarrow);
      if (c.expectedTooNarrow) {
        expect(res.editorWidthWithTool).toBeLessThan(MIN_EDITOR_WIDTH_WITH_TOOL);
      } else {
        expect(res.editorWidthWithTool).toBeGreaterThanOrEqual(MIN_EDITOR_WIDTH_WITH_TOOL);
      }
    }

    const standaloneOverlay = evaluateWorkbenchPaneBudget({
      narrow: false,
      threadDockOpen: false,
      dockedInShell: false,
      gridWidth: 420,
      sidebarWidth: 252,
      dockWidth: 380,
      scaledViewportWidth: 420,
    });
    expect(standaloneOverlay.toolOverlay).toBe(true);
    expect(standaloneOverlay.tooNarrowForSideBySideTool).toBe(true);
  });

  it("auto-collapses Chat at 900px UI sizes 18 and 20 when Source Control opens beside Chat, keeps all 3 hunks visible, and recovers Chat when Source Control closes", async () => {
    for (const uiSize of [18, 20] as const) {
      setViewportAndScale(900, uiSize);
      useIdeMode.setState({ localDock: "docked" });
      sessionStorage.setItem("orbyn:code-recovery:v2:dock", JSON.stringify("docked"));
      if (dockHost) dockHost.hidden = false;

      const session = sessionFor({ projectId: `ux607-${uiSize}-${++seq}`, worktreeId: "wt-main", revision: "rev-1" });
      session.store.setState({ tool: null, diff: null });

      const view = render(<Workbench session={session} row={activeWorkerWorktree} git refreshed={0} refreshCheckout={vi.fn()} />);

      fireEvent.click(screen.getByRole("button", { name: "Source Control" }));
      await waitFor(() => expect(useIdeMode.getState().localDock).toBe("hidden"));
      expect(session.store.getState().tool).toBe("Source Control");
      // Transient collapse must not overwrite the saved dock preference.
      expect(JSON.parse(sessionStorage.getItem("orbyn:code-recovery:v2:dock")!)).toBe("docked");

      if (dockHost) dockHost.hidden = true;
      act(() => triggerViewportResize(900, uiSize));

      const diffRows = await screen.findAllByRole("button", { name: /app\.ts/i });
      fireEvent.click(diffRows[0]!);
      expect(await screen.findByText(/const a = 10;/)).toBeVisible();
      expect(screen.getByText(/const c = 30;/)).toBeVisible();

      // Closing Source Control restores Chat cleanly.
      fireEvent.click(screen.getByRole("button", { name: "Source Control" }));
      await waitFor(() => expect(useIdeMode.getState().localDock).toBe("docked"));
      expect(session.store.getState().tool).toBeNull();
      view.unmount();
    }
  });

  it("keeps both Source Control and Chat open at 900px UI size 16 and collapses Source Control if user re-opens Chat at UI size 20", async () => {
    setViewportAndScale(900, 16);
    useIdeMode.setState({ localDock: "docked" });
    const session16 = sessionFor({ projectId: `ux607-16-${++seq}`, worktreeId: "wt-main", revision: "rev-1" });
    session16.store.setState({ tool: null, diff: sampleDiff });
    const view16 = render(<Workbench session={session16} row={activeWorkerWorktree} git refreshed={0} refreshCheckout={vi.fn()} />);
    fireEvent.click(screen.getByRole("button", { name: "Source Control" }));
    await waitFor(() => expect(session16.store.getState().tool).toBe("Source Control"));
    expect(useIdeMode.getState().localDock).toBe("docked");
    expect(screen.getByText(/const a = 10;/)).toBeVisible();
    view16.unmount();

    // At UI 20, opening Source Control hides Chat; clicking Toggle Chat collapses Source Control instead.
    setViewportAndScale(900, 20);
    useIdeMode.setState({ localDock: "docked" });
    const session20 = sessionFor({ projectId: `ux607-reopen-${++seq}`, worktreeId: "wt-main", revision: "rev-1" });
    session20.store.setState({ tool: null, diff: sampleDiff });
    const view20 = render(<Workbench session={session20} row={activeWorkerWorktree} git refreshed={0} refreshCheckout={vi.fn()} />);
    fireEvent.click(screen.getByRole("button", { name: "Source Control" }));
    await waitFor(() => expect(useIdeMode.getState().localDock).toBe("hidden"));

    act(() => { useIdeMode.getState().setThreadDock("docked"); });
    act(() => triggerViewportResize(900, 20));
    await waitFor(() => expect(session20.store.getState().tool).toBeNull());
    expect(useIdeMode.getState().localDock).toBe("docked");
    expect(screen.getByText(/const a = 10;/)).toBeVisible();
    view20.unmount();
  });

  it("handles 899px narrow overlay and same-session resizing 899 -> 900 -> 1023 -> 899 across UI sizes 18 and 20", async () => {
    // 899px: narrow overlay collapses Source Control on diff selection.
    setViewportAndScale(899, 20);
    useIdeMode.setState({ localDock: "docked" });
    const session = sessionFor({ projectId: `ux607-resize-${++seq}`, worktreeId: "wt-main", revision: "rev-1" });
    session.store.setState({ tool: "Source Control", diff: null });
    const { container, rerender } = render(
      <Workbench session={session} row={activeWorkerWorktree} git refreshed={0} refreshCheckout={vi.fn()} />,
    );
    expect(container.querySelector(".code-grid")).toHaveAttribute("data-narrow", "true");
    const fileButtons = await screen.findAllByRole("button", { name: /app\.ts/i });
    fireEvent.click(fileButtons[0]!);
    await waitFor(() => expect(session.store.getState().tool).toBeNull());
    expect(screen.getByText(/const a = 10;/)).toBeVisible();

    // 899 -> 900px at UI 18: diff stays visible; opening Source Control hides Chat.
    act(() => triggerViewportResize(900, 18));
    rerender(<Workbench session={session} row={activeWorkerWorktree} git refreshed={0} refreshCheckout={vi.fn()} />);
    expect(container.querySelector(".code-grid")).not.toHaveAttribute("data-narrow");
    expect(screen.getByText(/const a = 10;/)).toBeVisible();

    fireEvent.click(screen.getByRole("button", { name: "Source Control" }));
    await waitFor(() => expect(useIdeMode.getState().localDock).toBe("hidden"));
    expect(session.store.getState().tool).toBe("Source Control");

    // 900 -> 1023px at UI 18: enough scaled space (231px editor) to recover Chat beside Source Control + Diff!
    act(() => triggerViewportResize(1023, 18));
    await waitFor(() => expect(useIdeMode.getState().localDock).toBe("docked"));
    expect(session.store.getState().tool).toBe("Source Control");
    expect(screen.getByText(/const a = 10;/)).toBeVisible();

    // 1023 -> 899px: collapses tool and keeps diff visible.
    act(() => triggerViewportResize(899, 18));
    rerender(<Workbench session={session} row={activeWorkerWorktree} git refreshed={0} refreshCheckout={vi.fn()} />);
    await waitFor(() => expect(session.store.getState().tool).toBeNull());
    expect(screen.getByText(/const a = 10;/)).toBeVisible();
  });

  it("auto-collapses open tool pane on compact scaled desktop width (<1200px) even when raw innerWidth >= 1200px", async () => {
    setViewportAndScale(1300, 20); // 1300 / 1.25 = 1040 < 1200
    useIdeMode.setState({ localDock: "hidden" });
    const session = sessionFor({ projectId: `ux607-compact-${++seq}`, worktreeId: "wt-main", revision: "rev-1" });
    session.store.setState({ tool: "Explorer", diff: sampleDiff });
    render(<Workbench session={session} row={activeWorkerWorktree} git refreshed={0} refreshCheckout={vi.fn()} />);
    await waitFor(() => expect(session.store.getState().tool).toBeNull());
  });

  it("caps and wraps browser + active-worker warning banners without crushing the diff viewport", () => {
    const session = sessionFor({ projectId: `ux607-banner-${++seq}`, worktreeId: "wt-main", revision: "rev-1" });
    const empty = render(
      <WorkbenchBanners
        session={session}
        browserReadOnly={false}
        agentLocked={false}
        error=""
        recoveryLimited={false}
        loading=""
        current={undefined}
        diffActive={false}
        conflict={undefined}
        deletedOnDisk={false}
        locked={false}
        onCompare={vi.fn()}
      />,
    );
    expect(empty.container.querySelector(".code-banners")).toBeNull();

    const { container } = render(
      <WorkbenchBanners
        session={session}
        browserReadOnly
        agentLocked
        blockerThreadId="t-worker"
        blockerThreadTitle="Long active worker thread handling repository refactoring"
        error=""
        recoveryLimited={false}
        loading=""
        current={undefined}
        diffActive
        conflict={undefined}
        deletedOnDisk={false}
        locked
        onCompare={vi.fn()}
      />,
    );
    const wrapper = container.querySelector(".code-banners");
    expect(wrapper).not.toBeNull();
    expect(wrapper?.querySelectorAll(".code-banner")).toHaveLength(2);
    expect(screen.getByRole("button", { name: "View chat" })).toBeVisible();

    const ideCss = readFileSync(resolve(process.cwd(), "src/features/ide/ideWorkspace.css"), "utf8");
    expect(ideCss).toMatch(/\.code-banners\s*\{[^}]*max-height:\s*min\(160px,\s*32%\);[^}]*overflow-y:\s*auto;/s);
    expect(ideCss).toMatch(/\.code-banner\s*\{[^}]*flex-wrap:\s*wrap;[^}]*overflow-wrap:\s*break-word;[^}]*max-height:\s*140px;/s);
    expect(ideCss).not.toMatch(/\.code-banner\s*\{[^}]*overflow-wrap:\s*anywhere;/s);
  });
});
