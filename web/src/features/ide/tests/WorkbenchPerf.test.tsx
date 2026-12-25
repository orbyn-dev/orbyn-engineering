import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { FileContent } from "../../../api/types";
import type { ExplorerWorktree } from "../../../generated/ExplorerWorktree";
import type { FileDiff } from "../../../generated/FileDiff";
import { useUi } from "../../../product/state/ui";
import { ROW_HEIGHT_ESTIMATE } from "../../panels/diff/support/patchWindow";
import { Workbench } from "../Workbench";
import { pruneProjectSessions, sessionFor, type CodeSession } from "../session/codeSession";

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

const editorRenderSpy = vi.hoisted(() => vi.fn());

vi.mock("../api", () => ({ checkoutApi: () => apiMocks, codeRoots: vi.fn() }));
vi.mock("../../../lib/useLayout", () => ({ useLayoutWidth: () => "wide" }));
vi.mock("../tools/useFileHandoff", () => ({
  useFileHandoff: () => ({ target: undefined, running: false, attach: vi.fn(), outside: vi.fn() }),
}));
vi.mock("../CodeEditor", () => ({
  CodeEditor: ({ session, doc }: { session: CodeSession; doc: { file: FileContent; text: string } }) => {
    editorRenderSpy(doc.file.path);
    return (
      <textarea
        aria-label={doc.file.path}
        value={doc.text}
        onChange={(e) => session.update(doc.file.path, { text: e.target.value, pinned: true })}
      />
    );
  },
}));

const worktree: ExplorerWorktree = {
  id: "wt-main",
  path: "/workspace",
  branch: "main",
  name: "app",
  checkout_revision: "rev",
  is_main: true,
  detached: false,
  head: "abc1234",
  is_subfolder: false,
  read_only: false,
  read_only_reason: null,
  dirty: { changed: 1, untracked: 0, conflicted: 0 },
  threads: [{ id: "t-1", title: "Session", running: false }],
};

const makeFile = (path: string, content = "export const ok = true;\n"): FileContent => ({
  path,
  content,
  revision: "r1",
  read_only: false,
  size: content.length,
  max_bytes: 1024 * 1024,
  binary: false,
  truncated: false,
});

let seq = 0;

beforeEach(() => {
  vi.resetAllMocks();
  window.localStorage.clear();
  useUi.setState({ diffLayout: "stacked", diffWrapLines: true });
  apiMocks.tree.mockResolvedValue({ entries: [] });
  apiMocks.read.mockImplementation(async (path: string) => makeFile(path));
  apiMocks.save.mockImplementation(async ({ path, content }) => makeFile(path, content));
  apiMocks.search.mockResolvedValue({ hits: [] });
  apiMocks.diff.mockResolvedValue([]);
  apiMocks.openOutside.mockResolvedValue(undefined);
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  window.localStorage.clear();
  pruneProjectSessions(new Set());
});

describe("Workbench selector narrowing and diff windowing", () => {
  it("does not re-render Workbench when unrelated session.store fields change", async () => {
    const session = sessionFor({ projectId: `wb-perf-${++seq}`, worktreeId: "wt-main", revision: "rev" });
    await session.open("src/index.ts", true);

    render(<Workbench session={session} row={worktree} git={false} refreshed={0} refreshCheckout={vi.fn()} />);
    await screen.findByRole("textbox", { name: "src/index.ts" });
    await waitFor(() => {
      expect(apiMocks.tree).toHaveBeenCalled();
    });
    await act(async () => {
      await Promise.resolve();
    });

    const settledRenders = editorRenderSpy.mock.calls.length;

    act(() => {
      session.store.setState({ expanded: ["src", "src/nested"] });
    });
    expect(editorRenderSpy.mock.calls.length).toBe(settledRenders);

    act(() => {
      session.store.setState({ query: "needle" });
    });
    expect(editorRenderSpy.mock.calls.length).toBe(settledRenders);

    act(() => {
      session.store.setState({ terminalId: "term-9" });
    });
    expect(editorRenderSpy.mock.calls.length).toBe(settledRenders);

    // First closed tab flips hasClosedTabs false -> true (1 render), adding another keeps it true (0 renders).
    act(() => {
      session.store.setState({ closedTabs: ["a.ts"] });
    });
    const afterFirstClosed = editorRenderSpy.mock.calls.length;
    expect(afterFirstClosed).toBe(settledRenders + 1);

    act(() => {
      session.store.setState({ closedTabs: ["a.ts", "b.ts"] });
    });
    expect(editorRenderSpy.mock.calls.length).toBe(afterFirstClosed);

    // Subscribed fields like error still trigger a render and display properly.
    act(() => {
      session.store.setState({ error: "Save failed" });
    });
    expect(editorRenderSpy.mock.calls.length).toBe(afterFirstClosed + 1);
    expect(screen.getByText("Save failed")).toBeVisible();
  });

  it("renders a bounded DOM window for large diffs in Workbench and updates the window on scroll", async () => {
    vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(400);
    const origGetComputedStyle = window.getComputedStyle.bind(window);
    vi.spyOn(window, "getComputedStyle").mockImplementation((el, pseudo) => {
      const style = origGetComputedStyle(el, pseudo);
      if (el instanceof HTMLElement && el.classList.contains("ide-diff-scroll")) {
        return new Proxy(style, {
          get(target, prop, receiver) {
            if (prop === "overflowY") return "auto";
            const value = Reflect.get(target, prop, receiver);
            return typeof value === "function" ? value.bind(target) : value;
          },
        });
      }
      return style;
    });
    const session = sessionFor({ projectId: `wb-diff-${++seq}`, worktreeId: "wt-main", revision: "rev" });
    const lineCount = 2400;
    const body = Array.from({ length: lineCount }, (_, i) => `+const item_${i} = ${i};`).join("\n");
    const largePatch = `diff --git a/src/big.ts b/src/big.ts\n--- a/src/big.ts\n+++ b/src/big.ts\n@@ -0,0 +1,${lineCount} @@\n${body}\n`;
    const fileDiff: FileDiff = {
      path: "src/big.ts",
      status: "modified",
      additions: lineCount,
      deletions: 0,
      patch: largePatch,
    };
    apiMocks.diff.mockImplementation(async (scope: string) => (scope === "worktree" ? [fileDiff] : []));
    session.store.setState({ tool: "Source Control", diff: fileDiff });

    const { container } = render(
      <Workbench session={session} row={worktree} git refreshed={0} refreshCheckout={vi.fn()} />,
    );

    const scroller = container.querySelector<HTMLElement>(".ide-diff-scroll")!;
    expect(scroller).not.toBeNull();

    const patchEl = container.querySelector<HTMLElement>(".d2")!;
    await waitFor(() => {
      const mounted = patchEl.querySelectorAll(".l").length;
      expect(mounted).toBeGreaterThan(20);
      expect(mounted).toBeLessThan(160);
    });
    expect(patchEl.querySelector('[data-row="1"]')).not.toBeNull();
    expect(patchEl.querySelector('[data-row="1500"]')).toBeNull();

    scroller.scrollTop = 1500 * ROW_HEIGHT_ESTIMATE;
    fireEvent.scroll(scroller);

    await waitFor(() => {
      expect(patchEl.querySelector('[data-row="1500"]')).not.toBeNull();
    });
    expect(patchEl.querySelector('[data-row="1"]')).toBeNull();
    expect(patchEl.querySelectorAll(".l").length).toBeLessThan(160);
  });
});
