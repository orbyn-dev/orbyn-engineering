import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { FileContent } from "../../../../api/types";
import type { ExplorerWorktree } from "../../../../generated/ExplorerWorktree";
import { Workbench } from "../../Workbench";
import { pruneProjectSessions, sessionFor, type CodeSession } from "../../session/codeSession";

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

vi.mock("../../api", () => ({ checkoutApi: () => mocks, codeRoots: vi.fn() }));
vi.mock("../../../../lib/useLayout", () => ({ useLayoutWidth: () => "wide" }));
vi.mock("../../tools/useFileHandoff", () => ({
  useFileHandoff: () => ({ target: "t-1", running: false, attach: vi.fn(), outside: vi.fn() }),
}));
vi.mock("../../CodeEditor", () => ({
  CodeEditor: ({ session, doc }: { session: CodeSession; doc: { file: FileContent; text: string } }) => (
    <textarea
      aria-label={doc.file.path}
      value={doc.text}
      onChange={(e) => session.update(doc.file.path, { text: e.target.value, pinned: true })}
    />
  ),
}));
vi.mock("../../terminal/CodeTerminal", () => ({
  CodeTerminal: () => (
    <section className="code-pty" aria-label="Terminal">
      <div className="code-pty-head" role="tablist">
        <button type="button" role="tab" aria-selected="true" tabIndex={0}>zsh</button>
      </div>
    </section>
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
  path,
  content,
  revision: "r1",
  read_only: false,
  size: content.length,
  max_bytes: 1024 * 1024,
  binary: false,
  truncated: false,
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

async function prepare(paths: readonly string[] = ["src/index.ts"]) {
  const session = sessionFor({ projectId: `tab-close-${++seq}`, worktreeId: "wt-main", revision: "rev" });
  for (const path of paths) {
    await session.open(path, true);
  }
  if (paths[0]) session.select(paths[0]);
  const { container } = render(
    <Workbench session={session} row={worktree} git refreshed={0} refreshCheckout={vi.fn()} />,
  );
  const tabs = [...container.querySelectorAll<HTMLElement>(".code-tab")];
  return { session, tab: tabs[0]!, tabs };
}

describe("Code tab close live dirty/saving checks and focus recovery", () => {
  it.each(["before", "during", "saving", "unchanged"] as const)(
    "uses live document state on menu Close (%s)",
    async (phase) => {
      const { session, tab } = await prepare();
      const edit = () => act(() => session.update("src/index.ts", { text: "pending draft", pinned: true }));
      if (phase === "before") edit();

      fireEvent.contextMenu(tab, { clientX: 40, clientY: 20 });
      if (phase === "during") edit();
      if (phase === "saving") act(() => session.update("src/index.ts", { saving: true }));

      const closeItem = screen.queryByRole("menuitem", { name: "Close" });
      if (phase === "saving") expect(closeItem).toBeDisabled();
      if (closeItem) fireEvent.click(closeItem);

      if (phase === "unchanged") {
        expect(closeItem).not.toBeNull();
        await screen.findByRole("button", { name: "Quick open" });
        expect(session.find("src/index.ts")).toBeUndefined();
      } else {
        expect(session.find("src/index.ts")).toBeDefined();
        if (phase !== "saving") {
          expect(session.find("src/index.ts")?.text).toBe("pending draft");
          expect(await screen.findByRole("button", { name: "Discard" })).toBeVisible();
          fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
          expect(session.find("src/index.ts")?.text).toBe("pending draft");
        }
      }
      expect(mocks.save).not.toHaveBeenCalled();
    },
  );

  it("protects a tab edited or saving after menu opens when executing Close Saved, Close Others, or Close to the Right", async () => {
    const { session, tabs } = await prepare(["a.ts", "b.ts", "c.ts"]);

    // Open menu on a.ts while all three are clean; b.ts becomes dirty and c.ts starts saving while menu is open.
    fireEvent.contextMenu(tabs[0]!, { clientX: 40, clientY: 20 });
    act(() => {
      session.update("b.ts", { text: "unsaved b", pinned: true });
      session.update("c.ts", { saving: true });
    });
    fireEvent.click(await screen.findByRole("menuitem", { name: "Close Saved" }));
    expect(session.store.getState().docs.map((d) => d.file.path)).toEqual(["b.ts", "c.ts"]);
    expect(session.find("b.ts")?.text).toBe("unsaved b");

    // Reopen a.ts (appended at end: [b.ts, c.ts, a.ts]) and make c.ts clean again; open menu on b.ts and dirty c.ts while open.
    await act(async () => { await session.open("a.ts", true); });
    act(() => { session.update("c.ts", { saving: false }); });
    const updatedTabs = [...document.querySelectorAll<HTMLElement>(".code-tab")];
    fireEvent.contextMenu(updatedTabs[0]!, { clientX: 40, clientY: 20 });
    act(() => {
      session.update("c.ts", { text: "unsaved c", pinned: true });
    });
    fireEvent.click(await screen.findByRole("menuitem", { name: "Close Others" }));
    // a.ts was clean so it closes; c.ts became dirty while menu was open so it is spared alongside b.ts.
    expect(session.store.getState().docs.map((d) => d.file.path)).toEqual(["b.ts", "c.ts"]);
    expect(session.find("c.ts")?.text).toBe("unsaved c");

    // Reopen a.ts ([b.ts, c.ts, a.ts]), clean c.ts, open menu on b.ts, dirty c.ts while open, then Close to the Right.
    await act(async () => { await session.open("a.ts", true); });
    act(() => { session.update("c.ts", { text: "line1\n  line2\n" }); });
    const rightTabs = [...document.querySelectorAll<HTMLElement>(".code-tab")];
    fireEvent.contextMenu(rightTabs[0]!, { clientX: 40, clientY: 20 });
    act(() => {
      session.update("c.ts", { text: "edited after menu open", pinned: true });
    });
    fireEvent.click(await screen.findByRole("menuitem", { name: "Close to the Right" }));
    expect(session.store.getState().docs.map((d) => d.file.path)).toEqual(["b.ts", "c.ts"]);
    expect(session.find("c.ts")?.text).toBe("edited after menu open");
  });

  it("reads live dirty state even when store updates in the same turn before React re-renders", async () => {
    const { session, tab } = await prepare();
    fireEvent.contextMenu(tab, { clientX: 40, clientY: 20 });
    const closeItem = await screen.findByRole("menuitem", { name: "Close" });
    // Mutate store and click Close in the same turn before React re-renders menuSections.
    act(() => {
      session.update("src/index.ts", { text: "late sync edit", pinned: true });
      fireEvent.click(closeItem);
    });
    expect(session.find("src/index.ts")?.text).toBe("late sync edit");
    expect(await screen.findByRole("button", { name: "Discard" })).toBeVisible();
  });

  it.each(["Delete", "Close", "Close Saved"] as const)(
    "moves focus to Quick open after closing the final tab via %s",
    async (via) => {
      const { tab } = await prepare();
      const target = screen.getByRole("tab");
      target.focus();
      expect(target).toHaveFocus();

      if (via === "Delete") {
        fireEvent.keyDown(target, { key: "Delete" });
      } else {
        fireEvent.contextMenu(tab, { clientX: 40, clientY: 20 });
        fireEvent.click(await screen.findByRole("menuitem", { name: via }));
      }

      const quick = await screen.findByRole("button", { name: "Quick open" });
      await waitFor(() => expect(quick).toHaveFocus());
    },
  );

  it("moves focus to the remaining active tab when closing one of multiple tabs via menu Close", async () => {
    const { tabs } = await prepare(["a.ts", "b.ts"]);
    fireEvent.contextMenu(tabs[0]!, { clientX: 40, clientY: 20 });
    fireEvent.click(await screen.findByRole("menuitem", { name: "Close" }));
    const remainingTab = await screen.findByRole("tab", { name: "b.ts" });
    await waitFor(() => expect(remainingTab).toHaveFocus());
  });

  it("distinguishes dirty tabs with matching basenames in the discard prompt", async () => {
    const { session, tabs } = await prepare(["src/index.ts", "tests/index.ts"]);
    act(() => {
      session.update("src/index.ts", { text: "pending src", pinned: true });
      session.update("tests/index.ts", { text: "pending tests", pinned: true });
    });

    fireEvent.contextMenu(tabs[0]!, { clientX: 40, clientY: 20 });
    fireEvent.click(await screen.findByRole("menuitem", { name: "Close" }));
    const srcDialog = await screen.findByRole("dialog", { name: "Save src/index.ts before closing?" });
    expect(srcDialog).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));

    fireEvent.contextMenu(tabs[1]!, { clientX: 40, clientY: 20 });
    fireEvent.click(await screen.findByRole("menuitem", { name: "Close" }));
    const testsDialog = await screen.findByRole("dialog", { name: "Save tests/index.ts before closing?" });
    expect(testsDialog).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));

    expect(session.find("src/index.ts")?.text).toBe("pending src");
    expect(session.find("tests/index.ts")?.text).toBe("pending tests");
    expect(mocks.save).not.toHaveBeenCalled();
  });

  it("closes context menu cleanly and recovers focus if the target tab disappears while open", async () => {
    const { session, tabs } = await prepare(["a.ts", "b.ts"]);
    fireEvent.contextMenu(tabs[0]!, { clientX: 40, clientY: 20 });
    expect(await screen.findByRole("menu", { name: "Tab actions" })).toBeVisible();

    act(() => { session.close("a.ts"); });
    await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
    const remainingTab = await screen.findByRole("tab", { name: "b.ts" });
    await waitFor(() => expect(remainingTab).toHaveFocus());
  });

  it("focuses Quick open rather than a bottom terminal tab when closing the final file tab", async () => {
    const { session } = await prepare(["a.ts"]);
    act(() => session.store.setState({ terminal: true }));
    const terminalTab = await screen.findByRole("tab", { name: "zsh" });

    const fileTab = screen.getByRole("tab", { name: "a.ts" });
    fileTab.focus();
    fireEvent.keyDown(fileTab, { key: "Delete" });

    const quick = await screen.findByRole("button", { name: "Quick open" });
    await waitFor(() => expect(quick).toHaveFocus());
    expect(terminalTab).not.toHaveFocus();
  });

  it("recovers focus to Quick open after discarding the final dirty tab from the confirm dialog", async () => {
    const { session, tab } = await prepare(["a.ts"]);
    act(() => session.update("a.ts", { text: "unsaved edit", pinned: true }));
    fireEvent.contextMenu(tab, { clientX: 40, clientY: 20 });
    fireEvent.click(await screen.findByRole("menuitem", { name: "Close" }));
    fireEvent.click(await screen.findByRole("button", { name: "Discard" }));

    expect(session.find("a.ts")).toBeUndefined();
    const quick = await screen.findByRole("button", { name: "Quick open" });
    await waitFor(() => expect(quick).toHaveFocus());
  });
});
