import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useEffect, useRef } from "react";
import type { FileContent } from "../../../api/types";
import type { ExplorerWorktree } from "../../../generated/ExplorerWorktree";
import type { EditorTarget } from "../CodeEditor";
import { Workbench } from "../Workbench";
import { pruneProjectSessions, sessionFor, type CodeSession } from "../session/codeSession";

const mocks = vi.hoisted(() => ({
  tree: vi.fn(),
  read: vi.fn(),
  save: vi.fn(),
  search: vi.fn(),
  diff: vi.fn(),
  stage: vi.fn(),
  fileAction: vi.fn(),
  attach: vi.fn(),
  outside: vi.fn(),
  editorRun: vi.fn(),
  editorSelection: vi.fn<() => { line: number; end: number; text: string } | null>(() => null),
  desktop: false,
  layout: "wide" as "wide" | "small",
}));

vi.mock("../../../api/shell", async (importOriginal) => {
  const real = await importOriginal<typeof import("../../../api/shell")>();
  return { ...real, inDesktopApp: () => mocks.desktop };
});
vi.mock("../api", () => ({
  checkoutApi: () => mocks,
  codeRoots: vi.fn(),
}));
vi.mock("../../../lib/useLayout", () => ({ useLayoutWidth: () => mocks.layout }));
vi.mock("../tools/useFileHandoff", () => ({
  useFileHandoff: () => ({ target: "t-1", running: false, attach: mocks.attach, outside: mocks.outside }),
}));
vi.mock("../CodeEditor", () => ({
  CodeEditor: ({
    session,
    doc,
    locked,
    onFocus,
    onUnmount,
  }: {
    session: CodeSession;
    doc: { file: FileContent; text: string };
    locked: boolean;
    onFocus(target: EditorTarget, path: string, point: { line: number; column: number }): void;
    onUnmount?(target: EditorTarget, path: string): void;
  }) => {
    const focusRef = useRef(onFocus);
    const unmountRef = useRef(onUnmount);
    focusRef.current = onFocus;
    unmountRef.current = onUnmount;
    const targetRef = useRef<EditorTarget | null>(null);
    useEffect(() => {
      const target: EditorTarget = {
        run: (cmd) => mocks.editorRun(doc.file.path, cmd),
        selection: () => mocks.editorSelection(),
      };
      targetRef.current = target;
      if (session.store.getState().active === doc.file.path) {
        focusRef.current(target, doc.file.path, { line: 4, column: 2 });
      }
      return () => {
        targetRef.current = null;
        unmountRef.current?.(target, doc.file.path);
      };
    }, [doc.file.path, session]);
    return (
      <textarea
        aria-label={doc.file.path}
        readOnly={locked}
        value={doc.text}
        onFocus={() => {
          if (targetRef.current) focusRef.current(targetRef.current, doc.file.path, { line: 4, column: 2 });
        }}
        onChange={(event) => session.update(doc.file.path, { text: event.target.value, pinned: true })}
      />
    );
  },
}));
vi.mock("../terminal/CodeTerminal", () => ({
  CodeTerminal: ({ onClose }: { onClose(): void }) => (
    <section className="code-pty" aria-label="Terminal">
      <div className="code-pty-head">
        <button type="button" role="tab" aria-selected="true">zsh</button>
        <button type="button" onClick={onClose}>Close terminal</button>
      </div>
      <div className="code-pty-body">
        <textarea aria-label="PTY screen" />
      </div>
    </section>
  ),
}));

const worktree: ExplorerWorktree = {
  id: "wt-main",
  path: "/app",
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
  threads: [],
};

const makeFile = (path: string, content = "line1\nline2", overrides: Partial<FileContent> = {}): FileContent => ({
  path,
  content,
  revision: "r1",
  read_only: false,
  size: content.length,
  max_bytes: 1024,
  binary: false,
  truncated: false,
  ...overrides,
});

const originalPlatform = Object.getOwnPropertyDescriptor(Navigator.prototype, "platform");
let seq = 0;

function setPlatform(value: string) {
  Object.defineProperty(navigator, "platform", { configurable: true, value });
}

async function mountWorkbench(paths: string[] = ["a.ts", "b.ts"]) {
  const session = sessionFor({ projectId: `keys-${++seq}`, worktreeId: "wt-main", revision: "rev" });
  for (const path of paths) await session.open(path, true);
  session.select(paths[0]!);
  const view = render(<Workbench session={session} row={worktree} git refreshed={0} refreshCheckout={vi.fn()} />);
  await screen.findByRole("textbox", { name: paths[0]! });
  await act(async () => {});
  return { session, ...view };
}

beforeEach(() => {
  vi.resetAllMocks();
  mocks.desktop = false;
  mocks.layout = "wide";
  mocks.tree.mockResolvedValue({ entries: [] });
  mocks.read.mockImplementation(async (path: string) => makeFile(path));
  mocks.save.mockImplementation(async ({ path, content }) => makeFile(path, content, { revision: "r2" }));
  mocks.search.mockResolvedValue({ hits: [] });
  mocks.diff.mockResolvedValue([]);
});

afterEach(() => {
  cleanup();
  pruneProjectSessions(new Set());
  if (originalPlatform) Object.defineProperty(Navigator.prototype, "platform", originalPlatform);
});

describe("Workbench platform-aware shortcuts and capture hygiene", () => {
  it("attaches the window keydown listener once instead of tearing it down on every render", async () => {
    const addSpy = vi.spyOn(window, "addEventListener");
    const { session } = await mountWorkbench(["a.ts"]);
    const initialAdds = addSpy.mock.calls.filter(([type, , capture]) => type === "keydown" && capture === true).length;
    expect(initialAdds).toBe(1);

    act(() => session.update("a.ts", { text: "edit 1" }));
    act(() => session.update("a.ts", { text: "edit 2" }));
    act(() => session.update("a.ts", { text: "edit 3" }));

    const finalAdds = addSpy.mock.calls.filter(([type, , capture]) => type === "keydown" && capture === true).length;
    expect(finalAdds).toBe(1);
    addSpy.mockRestore();
  });

  it("respects macOS primary modifiers, gates Alt+W to browser mode, never hijacks Cocoa Ctrl keys or Cmd+G, and wires native IDE shortcuts", async () => {
    setPlatform("MacIntel");
    const paths = Array.from({ length: 10 }, (_, i) => `f${i + 1}.ts`);
    const { session } = await mountWorkbench(paths);

    // Cocoa/Emacs Ctrl+B/F/P/S/W/J/L must NOT be hijacked on macOS.
    for (const key of ["b", "f", "p", "s", "w", "j", "l"]) {
      const event = new KeyboardEvent("keydown", { key, ctrlKey: true, bubbles: true, cancelable: true });
      window.dispatchEvent(event);
      expect(event.defaultPrevented, `Ctrl+${key} must pass through on macOS`).toBe(false);
    }

    // Cmd+G and Cmd+Shift+G (Find Next / Previous) must NOT be hijacked to Go to Line.
    for (const shiftKey of [false, true]) {
      const event = new KeyboardEvent("keydown", { key: "g", metaKey: true, shiftKey, bubbles: true, cancelable: true });
      window.dispatchEvent(event);
      expect(event.defaultPrevented).toBe(false);
    }
    expect(mocks.editorRun).not.toHaveBeenCalled();

    // Ctrl+G opens Go to Line on macOS; Cmd+F opens Find in file.
    fireEvent.keyDown(window, { key: "g", ctrlKey: true });
    expect(mocks.editorRun).toHaveBeenLastCalledWith("f1.ts", "line");
    fireEvent.keyDown(window, { key: "f", metaKey: true });
    expect(mocks.editorRun).toHaveBeenLastCalledWith("f1.ts", "find");

    // Cmd+Shift+F opens Search tool without triggering Find in file.
    mocks.editorRun.mockClear();
    fireEvent.keyDown(window, { key: "f", metaKey: true, shiftKey: true });
    expect(session.store.getState().tool).toBe("Search");
    expect(mocks.editorRun).not.toHaveBeenCalled();

    // Cmd+Shift+E opens Explorer sidebar.
    fireEvent.keyDown(window, { key: "e", metaKey: true, shiftKey: true });
    expect(session.store.getState().tool).toBe("Explorer");

    // Cmd+J toggles bottom terminal (even from inside .code-pty on macOS).
    fireEvent.keyDown(window, { key: "j", metaKey: true });
    expect(session.store.getState().terminal).toBe(true);
    const termBtn = await screen.findByRole("button", { name: "Close terminal" });
    termBtn.focus();
    fireEvent.keyDown(termBtn, { key: "j", metaKey: true });
    expect(session.store.getState().terminal).toBe(false);

    // Cmd+\ toggles split editor pane.
    fireEvent.keyDown(window, { key: "\\", code: "Backslash", metaKey: true });
    expect(session.store.getState().second).toBe("f2.ts");
    fireEvent.keyDown(window, { key: "\\", code: "Backslash", metaKey: true });
    expect(session.store.getState().second).toBeNull();

    // Cmd+1..9 switches tabs; Cmd+9 jumps to last tab when >9 tabs exist.
    fireEvent.keyDown(window, { key: "3", code: "Digit3", metaKey: true });
    expect(session.store.getState().active).toBe("f3.ts");
    fireEvent.keyDown(window, { key: "9", code: "Digit9", metaKey: true });
    expect(session.store.getState().active).toBe("f10.ts");

    // Cmd+L sends active file / selection to Chat handoff.
    mocks.editorSelection.mockReturnValueOnce({ line: 1, end: 2, text: "line1" });
    fireEvent.keyDown(window, { key: "l", metaKey: true });
    expect(mocks.attach).toHaveBeenCalledWith("f10.ts", { line: 1, end: 2, text: "line1" });

    // Cmd+Opt+S saves all dirty tabs (even when macOS reports key "ß" with code "KeyS").
    act(() => {
      session.update("f1.ts", { text: "dirty 1" });
      session.update("f10.ts", { text: "dirty 10" });
    });
    fireEvent.keyDown(window, { key: "ß", code: "KeyS", metaKey: true, altKey: true });
    await waitFor(() => expect(mocks.save).toHaveBeenCalledTimes(2));

    // In desktop mode, Option+W (∑) must NOT close the tab so macOS Option typing works.
    mocks.desktop = true;
    const desktopAltW = new KeyboardEvent("keydown", { key: "∑", code: "KeyW", altKey: true, bubbles: true, cancelable: true });
    window.dispatchEvent(desktopAltW);
    expect(desktopAltW.defaultPrevented).toBe(false);
    expect(session.find("f10.ts")).toBeDefined();

    // In browser mode (!inDesktopApp()), Alt+W closes active tab and Cmd+Shift+T reopens it.
    mocks.desktop = false;
    fireEvent.keyDown(window, { key: "∑", code: "KeyW", altKey: true });
    expect(session.find("f10.ts")).toBeUndefined();
    fireEvent.keyDown(window, { key: "t", metaKey: true, shiftKey: true });
    await waitFor(() => expect(session.find("f10.ts")).toBeDefined());
  });

  it("maps Windows/Linux Ctrl shortcuts accurately, keeps Ctrl+J inside .code-pty, and lets narrow PTY Escape pass through", async () => {
    setPlatform("Win32");
    const { session } = await mountWorkbench(["a.ts", "b.ts"]);

    // Meta+S must not be hijacked on Windows.
    act(() => session.update("a.ts", { text: "win edit" }));
    const metaSave = new KeyboardEvent("keydown", { key: "s", metaKey: true, bubbles: true, cancelable: true });
    window.dispatchEvent(metaSave);
    expect(metaSave.defaultPrevented).toBe(false);
    expect(mocks.save).not.toHaveBeenCalled();

    // Polish AltGr+S types ś even though Windows also reports Ctrl+Alt.
    const typing = new KeyboardEvent("keydown", { key: "ś", code: "KeyS", ctrlKey: true, altKey: true, cancelable: true });
    vi.spyOn(typing, "getModifierState").mockImplementation(name => name === "AltGraph");
    fireEvent(window, typing);
    expect(typing.defaultPrevented).toBe(false);
    expect(mocks.save).not.toHaveBeenCalled();

    // Ctrl+Alt+S saves all dirty tabs on Windows.
    fireEvent.keyDown(window, { key: "s", code: "KeyS", ctrlKey: true, altKey: true });
    await waitFor(() => expect(mocks.save).toHaveBeenCalledTimes(1));

    // Ctrl+J opens terminal outside .code-pty, but lets Ctrl+J pass through inside .code-pty.
    fireEvent.keyDown(window, { key: "j", ctrlKey: true });
    expect(session.store.getState().terminal).toBe(true);
    const termBtn = await screen.findByRole("button", { name: "Close terminal" });
    termBtn.focus();
    const ctrlJInTerm = new KeyboardEvent("keydown", { key: "j", ctrlKey: true, bubbles: true, cancelable: true });
    termBtn.dispatchEvent(ctrlJInTerm);
    expect(ctrlJInTerm.defaultPrevented).toBe(false);
    expect(session.store.getState().terminal).toBe(true);

    // Ctrl+` still closes terminal from inside .code-pty.
    fireEvent.keyDown(termBtn, { key: "`", code: "Backquote", ctrlKey: true });
    expect(session.store.getState().terminal).toBe(false);

    // Ctrl+2 selects second tab, Ctrl+\ splits, focus secondary then close split to verify IDE-007 cleanup.
    fireEvent.keyDown(window, { key: "2", code: "Digit2", ctrlKey: true });
    expect(session.store.getState().active).toBe("b.ts");
    fireEvent.keyDown(window, { key: "\\", code: "Backslash", ctrlKey: true });
    expect(session.store.getState().second).toBe("a.ts");
    const secondaryEditor = await screen.findByRole("textbox", { name: "a.ts" });
    fireEvent.focus(secondaryEditor);
    fireEvent.keyDown(window, { key: "g", ctrlKey: true });
    expect(mocks.editorRun).toHaveBeenLastCalledWith("a.ts", "line");

    // Closing the split pane unmounts a.ts and routes Ctrl+G cleanly to surviving primary b.ts.
    fireEvent.keyDown(window, { key: "\\", code: "Backslash", ctrlKey: true });
    expect(session.store.getState().second).toBeNull();
    fireEvent.keyDown(window, { key: "g", ctrlKey: true });
    expect(mocks.editorRun).toHaveBeenLastCalledWith("b.ts", "line");

    // Shortcuts do not hijack an open modal dialog.
    const modal = document.createElement("div");
    modal.setAttribute("aria-modal", "true");
    document.body.append(modal);
    fireEvent.keyDown(window, { key: "j", ctrlKey: true });
    expect(session.store.getState().terminal).toBe(false);
    modal.remove();
  });

  it("lets Escape reach interactive PTY apps inside .code-pty-body on narrow viewports while closing from header tab", async () => {
    mocks.layout = "small";
    const { session } = await mountWorkbench(["a.ts"]);
    act(() => session.store.setState({ tool: null, terminal: true }));

    const ptyInput = await screen.findByRole("textbox", { name: "PTY screen" });
    ptyInput.focus();
    fireEvent.keyDown(ptyInput, { key: "Escape" });
    expect(session.store.getState().terminal).toBe(true);

    const tab = screen.getByRole("tab", { name: "zsh" });
    tab.focus();
    fireEvent.keyDown(tab, { key: "Escape" });
    expect(session.store.getState().terminal).toBe(false);
  });

  it("clears editor.current on unmount / switch to binary file so shortcuts never touch a destroyed view", async () => {
    setPlatform("Win32");
    mocks.read.mockImplementation(async (path: string) =>
      path === "img.bin" ? makeFile(path, "", { binary: true, size: 64 }) : makeFile(path),
    );
    const { session } = await mountWorkbench(["a.ts", "img.bin"]);
    expect(screen.getByRole("button", { name: /Ln 4, Col 2/ })).toBeVisible();

    act(() => session.select("img.bin"));
    await screen.findByText(/Binary file/);
    expect(screen.queryByRole("button", { name: /Ln \d+, Col \d+/ })).toBeNull();

    mocks.editorRun.mockClear();
    fireEvent.keyDown(window, { key: "f", ctrlKey: true });
    fireEvent.keyDown(window, { key: "g", ctrlKey: true });
    expect(mocks.editorRun).not.toHaveBeenCalled();
  });

  it("handles deleted-on-disk 404 conflicts, does not push discarded deleted paths to closedTabs, resolves close-unsaved conflict Save, and guards SearchTool replace", async () => {
    setPlatform("Win32");
    const { session } = await mountWorkbench(["a.ts"]);

    // 1. Deleted-on-disk 404 shows structured banner with Save as new file / Discard & close.
    act(() => session.update("a.ts", { text: "edited content" }));
    mocks.save.mockRejectedValueOnce({ status: 404, code: "not_found", message: "Not found" });
    fireEvent.click(screen.getByRole("button", { name: "Save file" }));
    expect(await screen.findByText("a.ts was deleted on disk.")).toBeVisible();
    expect(screen.getByRole("button", { name: "Save as new file" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Discard & close" })).toBeVisible();

    // SearchTool refuses to overwrite an unresolved conflict tab.
    mocks.search.mockResolvedValueOnce({ hits: [{ path: "a.ts", line: 1, text: "edited content" }], truncated: false });
    act(() => session.store.setState({ tool: "Search", query: "edited" }));
    fireEvent.change(await screen.findByLabelText("Replace with"), { target: { value: "updated" } });
    fireEvent.click(await screen.findByRole("button", { name: "Preview" }));
    fireEvent.click(screen.getByRole("button", { name: "Apply to editor" }));
    expect(await screen.findByText(/Resolve the file conflict/)).toBeVisible();
    expect(session.find("a.ts")?.text).toBe("edited content");
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));

    // Discarding a deleted_on_disk file from the close-unsaved dialog does not record it in closedTabs.
    fireEvent.click(screen.getByRole("button", { name: /Close a.ts, unsaved/ }));
    fireEvent.click(screen.getByRole("button", { name: "Discard" }));
    expect(session.find("a.ts")).toBeUndefined();
    expect(session.store.getState().closedTabs).not.toContain("a.ts");

    // Reopen, trigger deleted_on_disk again, and verify "Save as new file" sends base_revision: null.
    await act(async () => { await session.open("a.ts", true); });
    act(() => session.update("a.ts", { text: "recreated content", conflictKind: "deleted_on_disk" }));
    mocks.save.mockResolvedValueOnce(makeFile("a.ts", "recreated content", { revision: "new-rev" }));
    fireEvent.click(screen.getByRole("button", { name: "Save as new file" }));
    await waitFor(() => expect(mocks.save).toHaveBeenLastCalledWith({ path: "a.ts", content: "recreated content", base_revision: null }));
    expect(screen.queryByText("a.ts was deleted on disk.")).toBeNull();

    // 2. Close-unsaved dialog on a changed-on-disk conflicted file opens Compare instead of no-oping.
    act(() => {
      session.update("a.ts", {
        text: "local v2",
        conflict: makeFile("a.ts", "disk v2", { revision: "disk-rev" }),
        conflictKind: "changed_on_disk",
      });
    });
    fireEvent.click(screen.getByRole("button", { name: /Close a.ts, unsaved/ }));
    expect(screen.getByRole("dialog", { name: "Save a.ts before closing?" })).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(await screen.findByRole("dialog", { name: "Compare a.ts" })).toBeVisible();
  });
});
