import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ExplorerWorktree } from "../../../generated/ExplorerWorktree";
import { CodeTopBar } from "../chrome/CodeTopBar";
import { DockedThreadBar } from "../chrome/DockedThreadBar";
import { useIdeMode } from "../ideModeStore";
import { sessionFor } from "../session/codeSession";
import { BreadcrumbBar } from "../workbench/BreadcrumbBar";
import { TabStrip } from "../workbench/TabStrip";
import { Workbench } from "../Workbench";

const mockState = vi.hoisted(() => ({
  layout: "wide" as "phone" | "small" | "medium" | "wide" | "xwide",
  read: vi.fn(),
  tree: vi.fn(),
  diff: vi.fn(),
  search: vi.fn(),
  openOutside: vi.fn(),
}));

vi.mock("../../../lib/useLayout", () => ({ useLayoutWidth: () => mockState.layout }));
vi.mock("../../../api/personKey", () => ({ canSendPersonKey: () => true }));
vi.mock("../session/codeApi", () => ({
  codeApi: () => ({
    read: mockState.read,
    tree: mockState.tree,
    diff: mockState.diff,
    search: mockState.search,
    openOutside: mockState.openOutside,
    write: vi.fn(),
    create: vi.fn(),
    remove: vi.fn(),
    rename: vi.fn(),
    status: vi.fn().mockResolvedValue({ git: false }),
    branches: vi.fn().mockResolvedValue({ current: "main", branches: [] }),
  }),
}));
vi.mock("../CodeEditor", () => ({
  CodeEditor: ({ doc }: { doc: { file: { path: string } } }) => <div data-testid="mock-editor">{doc.file.path}</div>,
}));
vi.mock("../terminal/CodeTerminal", () => ({ CodeTerminal: () => <div data-testid="mock-terminal" /> }));

const worktree: ExplorerWorktree = {
  id: "wt-main", name: "main", path: "/repo", branch: "main", head: "abc123",
  detached: false, is_main: true, is_subfolder: false, checkout_revision: "rev-1",
  read_only: false, read_only_reason: null, blocking_thread_id: undefined,
  blocking_thread_title: undefined, threads: [], dirty: { changed: 0, untracked: 0, conflicted: 0 },
};

function makeDoc(path: string) {
  const content = "export const ok = true;\n";
  return {
    file: { path, revision: "rev-1", content, size: content.length, max_bytes: 1_000_000, binary: false, truncated: false, read_only: false },
    text: content, saved: content, pinned: true, saving: false,
  };
}

let seq = 0;
function stubMatchMedia(matchesQuery: (q: string) => boolean) {
  vi.stubGlobal("matchMedia", (query: string) => ({
    matches: matchesQuery(query), media: query, onchange: null,
    addEventListener: vi.fn(), removeEventListener: vi.fn(),
    addListener: vi.fn(), removeListener: vi.fn(), dispatchEvent: vi.fn(),
  }));
}

describe("IDE responsive chrome and deduplication (#4843)", () => {
  beforeEach(() => {
    mockState.layout = "wide";
    mockState.read.mockReset();
    mockState.tree.mockReset().mockResolvedValue({ entries: [] });
    mockState.diff.mockReset().mockResolvedValue([]);
    mockState.search.mockReset().mockResolvedValue({ matches: [] });
    useIdeMode.setState({ topBarHosted: true, chrome: null, localDock: "docked", narrowThreadActive: false });
    stubMatchMedia(() => false);
  });
  afterEach(() => { cleanup(); vi.unstubAllGlobals(); });

  it("UX-036: auto-collapses secondary pane below 1200px (incl. narrow -> compact resize) and declares @container", () => {
    mockState.layout = "phone";
    stubMatchMedia((q) => q.includes("1199px"));
    const session = sessionFor({ projectId: `ux036-${++seq}`, worktreeId: "wt-main", revision: "rev" });
    session.store.setState({ tool: "Explorer", docs: [makeDoc("src/app.ts")], active: "src/app.ts" });
    const { container, rerender } = render(<Workbench session={session} row={worktree} git refreshed={0} refreshCheckout={vi.fn()} />);
    expect(session.store.getState().tool).toBe("Explorer");

    mockState.layout = "medium";
    rerender(<Workbench session={session} row={worktree} git refreshed={0} refreshCheckout={vi.fn()} />);
    expect(container.querySelector(".code-tools")).toBeNull();
    expect(session.store.getState().tool).toBeNull();
    const css = readFileSync(resolve(process.cwd(), "src/features/ide/ideWorkspace.css"), "utf8");
    expect(css).toContain("container-name: code-area;");
    expect(css).toContain("@container code-area (max-width: 560px)");
  });

  it("UX-037: hides empty TabStrip and omits duplicate Quick open button when topBarHosted", () => {
    const session = sessionFor({ projectId: `ux037-${++seq}`, worktreeId: "wt-main", revision: "rev" });
    const base = { session, docs: [] as ReturnType<typeof makeDoc>[], current: undefined, active: null, second: null, diffActive: false, narrow: false, blocked: false, locked: false, currentConflicted: false, canSplit: false, cwd: "/repo", onSelect: vi.fn(), onClose: vi.fn(), onOpenPicker: vi.fn(), onSave: vi.fn(), onToggleSplit: vi.fn(), onOpenInSplit: vi.fn() };
    const { container, rerender } = render(<TabStrip {...base} showQuickOpen={false} />);
    expect(container.querySelector(".code-tabs")).toBeNull();
    const doc = makeDoc("Cargo.toml");
    rerender(<TabStrip {...base} docs={[doc]} current={doc} active="Cargo.toml" showQuickOpen={false} />);
    expect(screen.queryByRole("button", { name: "Quick open" })).toBeNull();
  });

  it("UX-038: hides .code-rail, empty .code-status, and dead DockedThreadBar; supports keyboard nav on NarrowToolSwitch", () => {
    mockState.layout = "phone";
    const session = sessionFor({ projectId: `ux038-${++seq}`, worktreeId: "wt-main", revision: "rev" });
    session.store.setState({ tool: null, docs: [], active: null, terminal: false });
    const { container, rerender } = render(<Workbench session={session} row={worktree} git refreshed={0} refreshCheckout={vi.fn()} />);
    expect(container.querySelector(".code-rail")).toBeNull();
    expect(container.querySelector(".code-status")).toBeNull();
    session.store.setState({ tool: "Explorer" });
    rerender(<Workbench session={session} row={worktree} git refreshed={0} refreshCheckout={vi.fn()} />);
    const filesTab = screen.getByRole("tab", { name: "Files" });
    expect(filesTab).toHaveAttribute("tabindex", "0");
    expect(screen.getByRole("tab", { name: "Search" })).toHaveAttribute("tabindex", "-1");
    filesTab.focus();
    fireEvent.keyDown(filesTab, { key: "ArrowRight" });
    expect(session.store.getState().tool).toBe("Search");
    expect(screen.getByRole("tab", { name: "Search" })).toHaveFocus();
    fireEvent.keyDown(screen.getByRole("tab", { name: "Search" }), { key: "End" });
    expect(session.store.getState().tool).toBe("Source Control");
    const { container: dock } = render(<DockedThreadBar threadId={null} narrow onClose={vi.fn()} />);
    expect(dock.querySelector(".ide-dock-bar")).toBeNull();
  });

  it("UX-095: hides root-level BreadcrumbBar and duplicate Terminal button in hosted status bar", () => {
    const session = sessionFor({ projectId: `ux095-${++seq}`, worktreeId: "wt-main", revision: "rev" });
    expect(render(<BreadcrumbBar session={session} path="Cargo.toml" onOpenFile={vi.fn()} />).container.querySelector(".code-crumb")).toBeNull();
    expect(render(<BreadcrumbBar session={session} path="src/main.rs" onOpenFile={vi.fn()} />).container.querySelector(".code-crumb")).not.toBeNull();
    session.store.setState({ tool: "Explorer", docs: [makeDoc("Cargo.toml")], active: "Cargo.toml" });
    useIdeMode.setState({ topBarHosted: true });
    render(<Workbench session={session} row={worktree} git refreshed={0} refreshCheckout={vi.fn()} />);
    expect(screen.queryByRole("button", { name: "Terminal" })).toBeNull();
  });

  it("SA-IDE-07: includes checkout badge in aria-label and restores pill focus on switcher selection without stealing external focus", async () => {
    const external = document.createElement("button");
    external.textContent = "External";
    document.body.append(external);
    const refreshCheckout = vi.fn();
    const selectRepo = vi.fn();
    const selectCheckout = vi.fn();
    const switchFolder = vi.fn(() => external.focus());
    useIdeMode.setState({
      chrome: {
        projectId: "p-atlas", projectName: "Atlas", projectPath: "/repo/atlas", branch: "feat/nav",
        repoId: "r-web", repoName: "orbyn-web", worktreeId: "wt-feat", worktreeName: "feat-nav",
        isMainWorktree: false, explorerOpen: true, terminalOpen: false, browserReadOnly: false, activeFile: null,
        repos: [{ id: "p-atlas", name: "Atlas" }, { id: "r-web", name: "orbyn-web" }],
        checkouts: [
          { id: "wt-main", name: "atlas", branch: "main", path: "/repo/atlas", isMain: true },
          { id: "wt-feat", name: "feat-nav", branch: "feat/nav", path: "/repo/atlas-wt/feat-nav", isMain: false },
        ],
        switchFolder, selectRepo, selectCheckout, refreshCheckout,
        toggleExplorer: vi.fn(), toggleTerminal: vi.fn(), openExplorer: vi.fn(),
        openEditor: vi.fn(), openTerminal: vi.fn(), openQuickOpen: vi.fn(), readSelection: () => null,
      },
    });
    try {
      render(<CodeTopBar layout="wide" />);
      const pill = screen.getByRole("button", { name: "Atlas · feat/nav · orbyn-web" });
      expect(pill).toHaveTextContent("orbyn-web");

      fireEvent.click(pill);
      const refreshBtn = screen.getByRole("button", { name: "Refresh checkout" });
      refreshBtn.focus();
      fireEvent.click(refreshBtn);
      expect(refreshCheckout).toHaveBeenCalledTimes(1);
      await waitFor(() => expect(pill).toHaveFocus());

      fireEvent.click(pill);
      const repoBtn = screen.getByRole("button", { name: "orbyn-web" });
      repoBtn.focus();
      fireEvent.click(repoBtn);
      expect(selectRepo).toHaveBeenCalledWith("r-web");
      await waitFor(() => expect(pill).toHaveFocus());

      fireEvent.click(pill);
      const popover = screen.getByRole("dialog", { name: "Switch folder or checkout" });
      const checkoutBtn = Array.from(popover.querySelectorAll<HTMLButtonElement>("button")).find(
        (btn) => btn.textContent?.includes("main"),
      )!;
      checkoutBtn.focus();
      fireEvent.click(checkoutBtn);
      expect(selectCheckout).toHaveBeenCalledWith("wt-main");
      await waitFor(() => expect(pill).toHaveFocus());

      fireEvent.click(pill);
      const switchBtn = screen.getByRole("button", { name: /Switch folder/ });
      switchBtn.focus();
      fireEvent.click(switchBtn);
      expect(switchFolder).toHaveBeenCalledTimes(1);
      await waitFor(() => expect(external).toHaveFocus());
    } finally {
      external.remove();
    }
  });
});
