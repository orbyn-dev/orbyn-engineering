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
import { WorkbenchBanners, type WorkbenchBannersProps } from "../workbench/WorkbenchDialogs";
import { evaluateWorkbenchPaneBudget, MIN_EDITOR_WIDTH_WITH_TOOL } from "../workbench/NarrowToolSwitch";

const apiMocks = vi.hoisted(() => ({ tree: vi.fn(), read: vi.fn(), save: vi.fn(), search: vi.fn(), diff: vi.fn(), stage: vi.fn(), fileAction: vi.fn(), openOutside: vi.fn() }));
const testState = vi.hoisted(() => ({ browserReadOnly: true, gridCap: Infinity, resizeCallbacks: new Set<() => void>() }));

vi.mock("../api", () => ({ checkoutApi: () => apiMocks, codeRoots: vi.fn() }));
vi.mock("../../../api/personKey", () => ({ canSendPersonKey: () => !testState.browserReadOnly }));
vi.mock("../../../lib/useLayout", async (orig) => ({ ...(await orig<typeof import("../../../lib/useLayout")>()), useLayoutWidth: () => layoutForWidth(window.innerWidth) }));
vi.mock("../tools/useFileHandoff", () => ({ useFileHandoff: () => ({ target: undefined, running: false, attach: vi.fn(), outside: vi.fn() }) }));
vi.mock("../CodeEditor", () => ({ CodeEditor: ({ doc }: { doc: { file: { path: string } } }) => <div data-testid="mock-editor">{doc.file.path}</div> }));
vi.mock("../terminal/CodeTerminal", () => ({ CodeTerminal: () => <div data-testid="mock-terminal" /> }));

const THREE_HUNK_PATCH =
  "diff --git a/src/app.ts b/src/app.ts\n--- a/src/app.ts\n+++ a/src/app.ts\n@@ -1,2 +1,2 @@\n-const a = 1;\n+const a = 10;\n const mid1 = true;\n@@ -10,2 +10,2 @@\n-const b = 2;\n+const b = 20;\n const mid2 = true;\n@@ -20,2 +20,2 @@\n-const c = 3;\n+const c = 30;\n export { a, b, c };";

const workerRow: ExplorerWorktree = {
  id: "wt-main", path: "/workspace", branch: "main", name: "app", checkout_revision: "rev-1", is_main: true,
  detached: false, head: "abc1234", is_subfolder: false, read_only: true, read_only_reason: "other_session",
  blocking_thread_id: "t-worker", blocking_thread_title: "Long active worker thread handling repository refactoring",
  dirty: { changed: 1, untracked: 0, conflicted: 0 },
  threads: [{ id: "t-worker", title: "Long active worker thread handling repository refactoring", running: true }],
};
const sampleDiff: FileDiff = { path: "src/app.ts", status: "modified", additions: 3, deletions: 3, patch: THREE_HUNK_PATCH };
let seq = 0;

function scaledWidth() {
  const s = Number(document.documentElement.style.getPropertyValue("zoom").trim() || "1");
  return window.innerWidth / (Number.isFinite(s) && s > 0 ? s : 1);
}
function liveDockOuterWidth() {
  return window.innerWidth < 900 || useIdeMode.getState().localDock !== "docked" ? 0 : Math.min(380, Math.round(scaledWidth() * 0.5));
}
function setViewportAndScale(width: number, uiSize: 16 | 18 | 20) {
  document.documentElement.style.setProperty("zoom", uiSize === 16 ? "" : String(uiSize / 16));
  Object.defineProperty(window, "innerWidth", { configurable: true, writable: true, value: width });
  Object.defineProperty(window, "innerHeight", { configurable: true, writable: true, value: 760 });
  useUi.setState((s) => ({ ...s, typography: { ...s.typography, uiSize } }));
}
function triggerResize(width: number, uiSize: 16 | 18 | 20) {
  setViewportAndScale(width, uiSize);
  fireEvent(window, new Event("resize"));
  for (const cb of testState.resizeCallbacks) cb();
}
function mountWorkbench(prefix: string, init?: Partial<{ tool: "Source Control" | "Explorer" | null; diff: FileDiff | null; terminal: boolean }>) {
  const session = sessionFor({ projectId: `${prefix}-${++seq}`, worktreeId: "wt-main", revision: "rev-1" });
  session.store.setState({ tool: null, diff: null, ...init });
  return { session, ...render(<Workbench session={session} row={workerRow} git refreshed={0} refreshCheckout={vi.fn()} />) };
}

describe("UX-607: Source Control beside Chat at 899/900/1023px and UI sizes 16/18/20", () => {
  let dockHost: HTMLDivElement | null = null;
  beforeEach(() => {
    vi.clearAllMocks(); sessionStorage.clear(); localStorage.clear();
    testState.browserReadOnly = true; testState.gridCap = Infinity; testState.resizeCallbacks.clear();
    vi.stubGlobal("matchMedia", (q: string) => ({
      matches: /\(max-width:\s*1199px\)/.test(q) ? window.innerWidth <= 1199 : false, media: q, onchange: null,
      addEventListener: vi.fn(), removeEventListener: vi.fn(), addListener: vi.fn(), removeListener: vi.fn(), dispatchEvent: vi.fn(),
    }));
    vi.stubGlobal("ResizeObserver", class {
      constructor(private cb: () => void) {}
      observe() { testState.resizeCallbacks.add(this.cb); }
      disconnect() { testState.resizeCallbacks.delete(this.cb); }
    });
    vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockImplementation(function (this: HTMLElement) {
      if (this.classList.contains("code-grid")) return Math.min(testState.gridCap, Math.max(0, scaledWidth() - liveDockOuterWidth()));
      if (this.classList.contains("ide-thread-pane")) return Math.max(0, liveDockOuterWidth() - 1);
      return this.classList.contains("ide-diff-pane") ? Math.max(0, scaledWidth() - liveDockOuterWidth() - 45) : 0;
    });
    vi.spyOn(HTMLElement.prototype, "offsetWidth", "get").mockImplementation(function (this: HTMLElement) {
      return this.classList.contains("ide-thread-pane") ? liveDockOuterWidth() : 0;
    });
    apiMocks.tree.mockResolvedValue({ entries: [] }); apiMocks.read.mockResolvedValue(null); apiMocks.diff.mockResolvedValue([sampleDiff]);
    useIdeMode.setState({ topBarHosted: true, localDock: "docked", localMode: "ide" });
    dockHost = document.createElement("div"); dockHost.className = "ide-thread-pane"; document.body.append(dockHost);
  });
  afterEach(() => { cleanup(); dockHost?.remove(); dockHost = null; document.documentElement.style.removeProperty("zoom"); vi.restoreAllMocks(); vi.unstubAllGlobals(); });

  it("evaluates scaled pane budgets across 900/1023px at UI sizes 16/18/20 and overlay mode", () => {
    for (const [w, ui, expected] of [[900, 16, false], [900, 18, true], [900, 20, true], [1023, 16, false], [1023, 18, false], [1023, 20, true]] as const) {
      const res = evaluateWorkbenchPaneBudget({ narrow: false, threadDockOpen: true, dockedInShell: true, gridWidth: 0, sidebarWidth: 252, dockWidth: 381, scaledViewportWidth: w / (ui / 16) });
      expect(res.tooNarrowForSideBySideTool).toBe(expected);
      expect(res.editorWidthWithTool < MIN_EDITOR_WIDTH_WITH_TOOL).toBe(expected);
    }
    const overlay = evaluateWorkbenchPaneBudget({ narrow: false, threadDockOpen: false, dockedInShell: false, gridWidth: 420, sidebarWidth: 252, dockWidth: 381, scaledViewportWidth: 420 });
    expect(overlay.toolOverlay).toBe(true);
    expect(overlay.tooNarrowForSideBySideTool).toBe(true);
  });

  it("auto-collapses Chat at 900px UI 18/20 when Source Control opens, keeps 3 hunks visible, and recovers Chat on close", async () => {
    for (const uiSize of [18, 20] as const) {
      setViewportAndScale(900, uiSize); useIdeMode.setState({ localDock: "docked" });
      sessionStorage.setItem("orbyn:code-recovery:v2:dock", JSON.stringify("docked"));
      if (dockHost) dockHost.hidden = false;
      const { session, unmount } = mountWorkbench(`ux607-${uiSize}`);
      fireEvent.click(screen.getByRole("button", { name: "Source Control" }));
      await waitFor(() => expect(useIdeMode.getState().localDock).toBe("hidden"));
      expect(session.store.getState().tool).toBe("Source Control");
      expect(JSON.parse(sessionStorage.getItem("orbyn:code-recovery:v2:dock")!)).toBe("docked");
      if (dockHost) dockHost.hidden = true;
      fireEvent.click((await screen.findAllByRole("button", { name: /app\.ts/i }))[0]!);
      expect(await screen.findByText(/const a = 10;/)).toBeVisible();
      expect(screen.getByText(/const c = 30;/)).toBeVisible();
      fireEvent.click(screen.getByRole("button", { name: "Source Control" }));
      await waitFor(() => expect(useIdeMode.getState().localDock).toBe("docked"));
      expect(session.store.getState().tool).toBeNull();
      unmount();
    }
  });

  it("keeps both open at 900px UI 16, waits on 50vw widening, and collapses Source Control when Chat re-opens at UI 20", async () => {
    setViewportAndScale(900, 16); useIdeMode.setState({ localDock: "docked" });
    const w16 = mountWorkbench("ux607-16", { diff: sampleDiff });
    fireEvent.click(screen.getByRole("button", { name: "Source Control" }));
    await waitFor(() => expect(w16.session.store.getState().tool).toBe("Source Control"));
    expect(useIdeMode.getState().localDock).toBe("docked");
    w16.unmount();

    setViewportAndScale(900, 20); useIdeMode.setState({ localDock: "docked" });
    const w20 = mountWorkbench("ux607-20", { diff: sampleDiff });
    fireEvent.click(screen.getByRole("button", { name: "Source Control" }));
    await waitFor(() => expect(useIdeMode.getState().localDock).toBe("hidden"));
    if (dockHost) dockHost.hidden = true;
    act(() => triggerResize(1080, 20)); // 50vw cap was 360px/359px client, but unclamped 381px still does not fit at 864px local.
    expect(useIdeMode.getState().localDock).toBe("hidden");
    expect(w20.session.store.getState().tool).toBe("Source Control");

    act(() => triggerResize(900, 20));
    if (dockHost) dockHost.hidden = false;
    act(() => { useIdeMode.getState().setThreadDock("docked"); });
    await waitFor(() => expect(w20.session.store.getState().tool).toBeNull());
    expect(useIdeMode.getState().localDock).toBe("docked");
    expect(screen.getByText(/const a = 10;/)).toBeVisible();
    w20.unmount();
  });

  it("handles 899px narrow overlay and same-session resizing 899 -> 900 -> 1023 -> 899 across UI 18/20", async () => {
    setViewportAndScale(899, 20);
    const { session, container, rerender } = mountWorkbench("ux607-resize", { tool: "Source Control" });
    expect(container.querySelector(".code-grid")).toHaveAttribute("data-narrow", "true");
    fireEvent.click((await screen.findAllByRole("button", { name: /app\.ts/i }))[0]!);
    await waitFor(() => expect(session.store.getState().tool).toBeNull());
    act(() => triggerResize(900, 18));
    rerender(<Workbench session={session} row={workerRow} git refreshed={0} refreshCheckout={vi.fn()} />);
    expect(container.querySelector(".code-grid")).not.toHaveAttribute("data-narrow");
    fireEvent.click(screen.getByRole("button", { name: "Source Control" }));
    await waitFor(() => expect(useIdeMode.getState().localDock).toBe("hidden"));
    act(() => triggerResize(1023, 18));
    await waitFor(() => expect(useIdeMode.getState().localDock).toBe("docked"));
    expect(session.store.getState().tool).toBe("Source Control");
    act(() => triggerResize(899, 18));
    rerender(<Workbench session={session} row={workerRow} git refreshed={0} refreshCheckout={vi.fn()} />);
    await waitFor(() => expect(session.store.getState().tool).toBeNull());
    expect(screen.getByText(/const a = 10;/)).toBeVisible();
  });

  it("keeps docked terminal interactive and intact under toolOverlay and Escape, and auto-collapses scaled <1200px desktop", async () => {
    testState.browserReadOnly = false; testState.gridCap = 448;
    setViewportAndScale(900, 20); useIdeMode.setState({ localDock: "hidden" });
    if (dockHost) dockHost.hidden = true;
    const { session, container, unmount } = mountWorkbench("ux607-term", { terminal: true, diff: sampleDiff });
    await waitFor(() => expect(container.querySelector(".code-grid")).toHaveAttribute("data-tool-overlay", "true"));
    expect(container.querySelector(".code-area")).not.toHaveAttribute("inert");
    expect(screen.getByRole("separator", { name: "Resize terminal" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Source Control" }));
    expect(container.querySelector(".code-area")).toHaveAttribute("inert");
    fireEvent.keyDown(window, { key: "Escape" });
    await waitFor(() => expect(session.store.getState().tool).toBeNull());
    expect(session.store.getState().terminal).toBe(true);
    unmount();

    testState.gridCap = Infinity;
    setViewportAndScale(1300, 20);
    const compact = mountWorkbench("ux607-compact", { tool: "Explorer", diff: sampleDiff });
    await waitFor(() => expect(compact.session.store.getState().tool).toBeNull());
  });

  it("caps and wraps browser + active-worker warning banners without crushing the diff viewport", () => {
    const session = sessionFor({ projectId: `ux607-banner-${++seq}`, worktreeId: "wt-main", revision: "rev-1" });
    const baseProps: WorkbenchBannersProps = { session, browserReadOnly: false, agentLocked: false, error: "", recoveryLimited: false, loading: "", current: undefined, diffActive: true, conflict: undefined, deletedOnDisk: false, locked: true, onCompare: vi.fn() };
    expect(render(<WorkbenchBanners {...baseProps} />).container.querySelector(".code-banners")).toBeNull();
    const { container } = render(<WorkbenchBanners {...baseProps} browserReadOnly agentLocked blockerThreadId="t-worker" blockerThreadTitle="Long active worker thread handling repository refactoring" />);
    expect(container.querySelectorAll(".code-banners .code-banner")).toHaveLength(2);
    expect(screen.getByRole("button", { name: "View chat" })).toBeVisible();
    const ideCss = readFileSync(resolve(process.cwd(), "src/features/ide/ideWorkspace.css"), "utf8");
    expect(ideCss).toMatch(/\.code-banners\s*\{[^}]*max-height:\s*min\(160px,\s*32%\);[^}]*overflow-y:\s*auto;/s);
    expect(ideCss).toMatch(/\.code-banner\s*\{[^}]*flex-wrap:\s*wrap;[^}]*overflow-wrap:\s*break-word;[^}]*max-height:\s*140px;/s);
    expect(ideCss).not.toMatch(/\.code-banner\s*\{[^}]*overflow-wrap:\s*anywhere;/s);
  });
});
