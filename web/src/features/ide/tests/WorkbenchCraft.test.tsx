import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { FileContent } from "../../../api/types";
import type { ExplorerWorktree } from "../../../generated/ExplorerWorktree";
import { Workbench } from "../Workbench";
import { pruneProjectSessions, sessionFor, type CodeSession } from "../session/codeSession";
import { disambiguateTabLabels } from "../workbench/tabUtils";

const mocks = vi.hoisted(() => ({
  tree: vi.fn(),
  read: vi.fn(),
  save: vi.fn(),
  search: vi.fn(),
  diff: vi.fn(),
  stage: vi.fn(),
  fileAction: vi.fn(),
  openOutside: vi.fn(),
}));

vi.mock("../api", () => ({ checkoutApi: () => mocks, codeRoots: vi.fn() }));
vi.mock("../../../lib/useLayout", () => ({ useLayoutWidth: () => "wide" }));
vi.mock("../tools/useFileHandoff", () => ({
  useFileHandoff: () => ({ target: "t-1", running: false, attach: vi.fn(), outside: vi.fn() }),
}));
vi.mock("../CodeEditor", () => ({
  CodeEditor: ({ session, doc }: { session: CodeSession; doc: { file: FileContent; text: string } }) => (
    <textarea
      aria-label={doc.file.path}
      value={doc.text}
      onChange={(e) => session.update(doc.file.path, { text: e.target.value, pinned: true })}
    />
  ),
}));

const worktree: ExplorerWorktree = {
  id: "wt-main",
  path: "/workspace",
  branch: "main",
  name: "app",
  checkout_revision: "rev",
  is_main: true,
  detached: false,
  head: "abc",
  is_subfolder: false,
  read_only: false,
  read_only_reason: null,
  dirty: null,
  threads: [{ id: "t-1", title: "Current", running: false }],
};

const makeFile = (path: string, content = "line1\n  line2\n", overrides: Partial<FileContent> = {}): FileContent => ({
  path, content, revision: "r1", read_only: false,
  size: content.length, max_bytes: 1024 * 1024, binary: false, truncated: false,
  ...overrides,
});

let seq = 0;

beforeEach(() => {
  vi.resetAllMocks();
  window.localStorage.clear();
  mocks.tree.mockResolvedValue({ entries: [] });
  mocks.read.mockImplementation(async (path: string) => makeFile(path));
  mocks.save.mockImplementation(async ({ path, content }) => makeFile(path, content, { revision: "r2" }));
  mocks.search.mockResolvedValue({ hits: [] });
  mocks.diff.mockResolvedValue([]);
  mocks.openOutside.mockResolvedValue(undefined);
});

afterEach(() => {
  cleanup();
  window.localStorage.clear();
  pruneProjectSessions(new Set());
});

describe("Workbench tabs, breadcrumbs, splitters, status bar, and binary preview", () => {
  it("disambiguates duplicate tab basenames cleanly", () => {
    const labels = disambiguateTabLabels(["src/index.ts", "tests/index.ts", "a/sub/util.ts", "b/sub/util.ts", "README.md"]);
    expect(labels.get("src/index.ts")).toEqual({ name: "index.ts", dir: "src" });
    expect(labels.get("tests/index.ts")).toEqual({ name: "index.ts", dir: "tests" });
    expect(labels.get("a/sub/util.ts")).toEqual({ name: "util.ts", dir: "a/sub" });
    expect(labels.get("b/sub/util.ts")).toEqual({ name: "util.ts", dir: "b/sub" });
    expect(labels.get("README.md")).toEqual({ name: "README.md", dir: "" });
  });

  it("supports middle-click close, drag-to-reorder, and tab context menu (Close Others spares dirty tabs, Reveal, Open in Split)", async () => {
    const session = sessionFor({ projectId: `wb-${++seq}`, worktreeId: "wt-main", revision: "rev" });
    await session.open("src/index.ts", true);
    await session.open("tests/index.ts", true);
    await session.open("app.go", true);
    session.select("src/index.ts");

    const { container } = render(
      <Workbench session={session} row={worktree} git refreshed={0} refreshCheckout={vi.fn()} />,
    );
    await screen.findByRole("textbox", { name: "src/index.ts" });

    // Duplicate basenames display parent dir disambiguators
    expect(container.querySelectorAll(".code-tab-dir")).toHaveLength(2);

    // Drag app.go before src/index.ts
    const tabWraps = container.querySelectorAll<HTMLElement>(".code-tab");
    const values = new Map<string, string>();
    const dt = {
      get types() { return [...values.keys()]; },
      setData(k: string, v: string) { values.set(k, v); },
      getData(k: string) { return values.get(k) ?? ""; },
      effectAllowed: "move",
      dropEffect: "move",
    };
    fireEvent.dragStart(tabWraps[2]!, { dataTransfer: dt });
    fireEvent.dragOver(tabWraps[0]!, { dataTransfer: dt, clientX: 0 });
    fireEvent.drop(tabWraps[0]!, { dataTransfer: dt });
    expect(session.store.getState().docs.map((d) => d.file.path)).toEqual(["app.go", "src/index.ts", "tests/index.ts"]);

    // Tab context menu: Open in Split, Reveal in Finder, Close Others (spares dirty tabs)
    act(() => session.update("tests/index.ts", { text: "dirty edit" }));
    const appTab = container.querySelectorAll<HTMLElement>(".code-tab")[0]!;
    fireEvent.contextMenu(appTab, { clientX: 40, clientY: 20 });
    fireEvent.click(screen.getByRole("menuitem", { name: "Reveal in Finder" }));
    expect(mocks.openOutside).toHaveBeenCalledWith({ path: "app.go", reveal: true });

    fireEvent.contextMenu(appTab, { clientX: 40, clientY: 20 });
    fireEvent.click(screen.getByRole("menuitem", { name: "Open in Split" }));
    expect(session.store.getState().second).toBe("app.go");

    fireEvent.contextMenu(appTab, { clientX: 40, clientY: 20 });
    fireEvent.click(screen.getByRole("menuitem", { name: "Close Others" }));
    // Clean src/index.ts closed, dirty tests/index.ts spared!
    expect(session.store.getState().docs.map((d) => d.file.path)).toEqual(["app.go", "tests/index.ts"]);

    // Middle-click closes clean app.go
    fireEvent(
      container.querySelectorAll<HTMLElement>(".code-tab")[0]!,
      new MouseEvent("auxclick", { bubbles: true, cancelable: true, button: 1 }),
    );
    expect(session.find("app.go")).toBeUndefined();
  });

  it("opens sibling popover dropdown from clickable breadcrumbs and resizes sidebar & split panes with double-click reset", async () => {
    const session = sessionFor({ projectId: `wb-${++seq}`, worktreeId: "wt-main", revision: "rev" });
    mocks.tree.mockImplementation(async (folder: string) => ({
      entries: folder === "src"
        ? [
          { path: "src/a.ts", name: "a.ts", kind: "file", change: null },
          { path: "src/sibling.ts", name: "sibling.ts", kind: "file", change: null },
        ]
        : [{ path: "src", name: "src", kind: "directory", change: null }],
    }));
    mocks.read.mockImplementation(async (path: string) =>
      path === "src/a.ts" ? makeFile(path, "def f():\r\n    return 1\r\n") : makeFile(path, "export const s = 1;\n"),
    );
    await session.open("src/a.ts", true);
    await session.open("src/sibling.ts", true);
    session.store.setState({ active: "src/a.ts", second: "src/sibling.ts" });

    render(<Workbench session={session} row={worktree} git refreshed={0} refreshCheckout={vi.fn()} />);
    await screen.findByRole("textbox", { name: "src/a.ts" });

    // Status bar shows accurate detected Spaces 4, CRLF, UTF-8, TypeScript
    expect(screen.getByText("Spaces 4")).toBeVisible();
    expect(screen.getByText("CRLF")).toBeVisible();
    expect(screen.getByText("TypeScript")).toBeVisible();

    // Sidebar splitter clamps 180-420px and double-click resets to 252px
    const sideSplitter = screen.getByRole("separator", { name: "Resize side pane" });
    expect(sideSplitter).toHaveAttribute("aria-valuemin", "180");
    expect(sideSplitter).toHaveAttribute("aria-valuemax", "420");
    expect(sideSplitter).toHaveAttribute("aria-valuenow", "252");
    expect(sideSplitter).toHaveAttribute("aria-valuetext", "252 px");
    fireEvent.keyDown(sideSplitter, { key: "ArrowRight", shiftKey: true });
    expect(session.store.getState().width).toBe(300);
    expect(sideSplitter).toHaveAttribute("aria-valuenow", "300");
    expect(sideSplitter).toHaveAttribute("aria-valuetext", "300 px");
    fireEvent.keyDown(sideSplitter, { key: "ArrowLeft" });
    expect(sideSplitter).toHaveAttribute("aria-valuenow", "284");
    fireEvent.pointerDown(sideSplitter, { button: 0, pointerId: 1, clientX: 200 });
    fireEvent.pointerMove(sideSplitter, { pointerId: 1, clientX: 400 });
    expect(sideSplitter).toHaveAttribute("aria-valuenow", "420");
    expect(sideSplitter).toHaveAttribute("aria-valuetext", "420 px");
    fireEvent.pointerMove(sideSplitter, { pointerId: 1, clientX: 0 });
    expect(sideSplitter).toHaveAttribute("aria-valuenow", "180");
    expect(sideSplitter).toHaveAttribute("aria-valuetext", "180 px");
    fireEvent.pointerUp(sideSplitter, { pointerId: 1, clientX: 0 });
    fireEvent.doubleClick(sideSplitter);
    expect(session.store.getState().width).toBe(252);
    expect(sideSplitter).toHaveAttribute("aria-valuenow", "252");
    expect(sideSplitter).toHaveAttribute("aria-valuetext", "252 px");

    // Split editor splitter resizes and double-click resets to 50%
    const splitSplitter = screen.getByRole("separator", { name: "Resize split editor" });
    expect(splitSplitter).toHaveAttribute("aria-valuemin", "25");
    expect(splitSplitter).toHaveAttribute("aria-valuemax", "75");
    expect(splitSplitter).toHaveAttribute("aria-valuenow", "50");
    expect(splitSplitter).toHaveAttribute("aria-valuetext", "50%");
    const splitRoot = splitSplitter.closest(".code-split")!;
    Object.defineProperty(splitRoot, "clientWidth", { configurable: true, value: 800 });
    splitSplitter.focus();
    fireEvent.keyDown(splitSplitter, { key: "ArrowRight", shiftKey: true });
    expect(splitSplitter).toHaveFocus();
    expect(window.localStorage.getItem("orbyn.ide.splitRatio")).toBe("0.5600");
    expect(splitSplitter).toHaveAttribute("aria-valuenow", "56");
    expect(splitSplitter).toHaveAttribute("aria-valuetext", "56%");
    fireEvent.keyDown(splitSplitter, { key: "ArrowLeft" });
    expect(splitSplitter).toHaveAttribute("aria-valuenow", "54");
    fireEvent.pointerDown(splitSplitter, { button: 0, pointerId: 2, clientX: 400 });
    fireEvent.pointerMove(splitSplitter, { pointerId: 2, clientX: 700 });
    expect(splitSplitter).toHaveAttribute("aria-valuenow", "75");
    expect(splitSplitter).toHaveAttribute("aria-valuetext", "75%");
    fireEvent.pointerMove(splitSplitter, { pointerId: 2, clientX: 0 });
    expect(splitSplitter).toHaveAttribute("aria-valuenow", "25");
    expect(splitSplitter).toHaveAttribute("aria-valuetext", "25%");
    fireEvent.pointerUp(splitSplitter, { pointerId: 2, clientX: 0 });
    Object.defineProperty(splitRoot, "clientWidth", { configurable: true, value: 400 });
    fireEvent.keyDown(splitSplitter, { key: "ArrowRight" });
    expect(splitSplitter).toHaveAttribute("aria-valuenow", "29");
    expect(splitSplitter).toHaveAttribute("aria-valuetext", "29%");
    fireEvent.doubleClick(splitSplitter);
    expect(window.localStorage.getItem("orbyn.ide.splitRatio")).toBe("0.5000");
    expect(splitSplitter).toHaveAttribute("aria-valuenow", "50");
    expect(splitSplitter).toHaveAttribute("aria-valuetext", "50%");

    // Clickable breadcrumb segment moves focus into sibling popover for keyboard nav & restores focus on Escape
    const srcCrumbs = screen.getAllByRole("button", { name: "src" });
    const srcCrumb = srcCrumbs[1]!;
    srcCrumb.focus();
    fireEvent.click(srcCrumb);
    const activeItem = await screen.findByRole("menuitem", { name: "a.ts" });
    const siblingItem = screen.getByRole("menuitem", { name: "sibling.ts" });
    await waitFor(() => expect(activeItem).toHaveFocus());
    fireEvent.keyDown(activeItem, { key: "ArrowDown" });
    expect(siblingItem).toHaveFocus();
    fireEvent.keyDown(siblingItem, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
    expect(srcCrumb).toHaveFocus();

    // Reopen and pick sibling file
    fireEvent.click(srcCrumb);
    fireEvent.click(await screen.findByRole("menuitem", { name: "sibling.ts" }));
    await waitFor(() => expect(session.store.getState().active).toBe("src/sibling.ts"));
  });

  it("clamps restored localStorage sidebarWidth and splitRatio on Workbench mount", async () => {
    window.localStorage.setItem("orbyn.ide.sidebarWidth", "500");
    window.localStorage.setItem("orbyn.ide.splitRatio", "0.10");
    const session = sessionFor({ projectId: `wb-${++seq}`, worktreeId: "wt-main", revision: "rev" });
    await session.open("src/a.ts", true);
    await session.open("src/b.ts", true);
    session.store.setState({ active: "src/a.ts", second: "src/b.ts" });
    render(<Workbench session={session} row={worktree} git refreshed={0} refreshCheckout={vi.fn()} />);
    await screen.findByRole("textbox", { name: "src/a.ts" });
    expect(screen.getByRole("separator", { name: "Resize side pane" })).toHaveAttribute("aria-valuenow", "420");
    expect(screen.getByRole("separator", { name: "Resize side pane" })).toHaveAttribute("aria-valuetext", "420 px");
    expect(screen.getByRole("separator", { name: "Resize split editor" })).toHaveAttribute("aria-valuenow", "25");
    expect(screen.getByRole("separator", { name: "Resize split editor" })).toHaveAttribute("aria-valuetext", "25%");
  });

  it("renders native image and PDF previews for binary assets instead of a dead Binary file wall", async () => {
    const session = sessionFor({ projectId: `wb-${++seq}`, worktreeId: "wt-main", revision: "rev" });
    mocks.read.mockImplementation(async (path: string) => {
      if (path === "logo.png") return makeFile(path, "", { binary: true, size: 2048 });
      if (path === "spec.pdf") return makeFile(path, "", { binary: true, size: 8192 });
      return makeFile(path, "", { binary: true, size: 64 });
    });

    await session.open("logo.png", true);
    const { container } = render(<Workbench session={session} row={worktree} git refreshed={0} refreshCheckout={vi.fn()} />);

    const img = await screen.findByRole("img", { name: "logo.png" });
    expect(img).toHaveAttribute("src", expect.stringContaining("/api/threads/t-1/files/raw"));

    await act(async () => { await session.open("spec.pdf", true); });
    await waitFor(() => {
      const frame = container.querySelector<HTMLIFrameElement>('iframe[title="spec.pdf"]');
      expect(frame).not.toBeNull();
      expect(frame).toHaveAttribute("src", expect.stringContaining("/api/threads/t-1/files/raw"));
    });

    await act(async () => { await session.open("demo.mp4", true); });
    await waitFor(() => {
      const video = container.querySelector<HTMLVideoElement>('video[aria-label="demo.mp4"]');
      expect(video).not.toBeNull();
      expect(video).toHaveAttribute("src", expect.stringContaining("/api/threads/t-1/files/raw"));
    });

    await act(async () => { await session.open("clip.mp3", true); });
    await waitFor(() => {
      const audio = container.querySelector<HTMLAudioElement>('audio[aria-label="clip.mp3"]');
      expect(audio).not.toBeNull();
      expect(audio).toHaveAttribute("src", expect.stringContaining("/api/threads/t-1/files/raw"));
    });

    await act(async () => { await session.open("blob.bin", true); });
    expect(await screen.findByText(/Binary file/)).toBeVisible();
  });

  it("hides BreadcrumbBar on root-level non-previewable files and shows the toggle for previewable files", async () => {
    const session = sessionFor({ projectId: `wb-${++seq}`, worktreeId: "wt-main", revision: "rev" });
    mocks.read.mockImplementation(async (path: string) => {
      if (path === "invoices.csv") return makeFile(path, "a,b\n1,2\n");
      return makeFile(path, "export const x = 1;\n");
    });

    await session.open("Cargo.toml", true);
    const { container } = render(<Workbench session={session} row={worktree} git refreshed={0} refreshCheckout={vi.fn()} />);
    expect(container.querySelector(".code-crumb")).toBeNull();

    await act(async () => { await session.open("invoices.csv", true); });
    expect(await screen.findByRole("radio", { name: "Preview" })).toBeVisible();
    expect(screen.getByRole("radio", { name: "Code" })).toBeVisible();
    expect(container.querySelector(".code-crumb")).not.toBeNull();
  });
});
