import { StrictMode } from "react";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { EditorView } from "@codemirror/view";
import { tags } from "@lezer/highlight";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { FileContent } from "../../../api/types";
import { CodeEditor, editorHighlightStyle } from "../CodeEditor";
import { dirty, sessionFor, type CodeSession } from "../session/codeSession";

const api = vi.hoisted(() => ({
  tree: vi.fn(),
  read: vi.fn(),
  save: vi.fn(),
  search: vi.fn(),
  diff: vi.fn(),
  stage: vi.fn(),
  fileAction: vi.fn(),
}));
vi.mock("../api", () => ({ checkoutApi: () => api }));

const rects = Object.getOwnPropertyDescriptor(Range.prototype, "getClientRects");
let seq = 0;

function makeFile(path: string, content: string, revision = "r1"): FileContent {
  return {
    path,
    content,
    revision,
    read_only: false,
    size: content.length,
    max_bytes: 1024 * 1024,
    binary: false,
    truncated: false,
  };
}

async function openDoc(path: string, content: string): Promise<CodeSession> {
  api.read.mockResolvedValueOnce(makeFile(path, content));
  const session = sessionFor({ projectId: `proj-${++seq}`, worktreeId: "wt-main", revision: "rev1" });
  await session.open(path, true);
  return session;
}

beforeEach(() => {
  if (!rects) Object.defineProperty(Range.prototype, "getClientRects", { configurable: true, value: () => [] });
  vi.resetAllMocks();
  document.documentElement.dataset.theme = "light";
  delete document.documentElement.dataset.preset;
});

afterEach(() => {
  cleanup();
  if (!rects) Reflect.deleteProperty(Range.prototype, "getClientRects");
  delete document.documentElement.dataset.theme;
  delete document.documentElement.dataset.preset;
});

describe("CodeEditor", () => {
  it("switches CodeMirror darkTheme reactively across Light, Dark, and Dim themes", async () => {
    document.documentElement.dataset.theme = "dark";
    const session = await openDoc("app.ts", "const x = 1;\n");
    const doc = session.find("app.ts")!;
    const { container } = render(
      <CodeEditor session={session} doc={doc} locked={false} onFocus={() => undefined} />,
    );

    const cmRoot = container.querySelector<HTMLElement>(".cm-editor");
    expect(cmRoot).not.toBeNull();
    const view = EditorView.findFromDOM(cmRoot!);
    expect(view).not.toBeNull();
    expect(view!.state.facet(EditorView.darkTheme)).toBe(true);

    // Switch to Dim preset (stays dark)
    await act(async () => {
      document.documentElement.dataset.preset = "dim";
    });
    await waitFor(() => {
      expect(view!.state.facet(EditorView.darkTheme)).toBe(true);
    });

    // Switch to Light theme
    await act(async () => {
      document.documentElement.dataset.theme = "light";
      delete document.documentElement.dataset.preset;
    });
    await waitFor(() => {
      expect(view!.state.facet(EditorView.darkTheme)).toBe(false);
    });

    // Switch back to Dark theme
    await act(async () => {
      document.documentElement.dataset.theme = "dark";
    });
    await waitFor(() => {
      expect(view!.state.facet(EditorView.darkTheme)).toBe(true);
    });
  });

  it("reconciles theme when restoring a cached editor snapshot after a theme switch", async () => {
    document.documentElement.dataset.theme = "light";
    const session = await openDoc("cached.ts", "export const ok = true;\r\n");
    const doc = session.find("cached.ts")!;
    const first = render(
      <CodeEditor session={session} doc={doc} locked={false} onFocus={() => undefined} />,
    );
    expect(EditorView.findFromDOM(first.container.querySelector<HTMLElement>(".cm-editor")!)!.state.facet(EditorView.darkTheme)).toBe(false);
    first.unmount();

    document.documentElement.dataset.theme = "dark";
    const second = render(
      <CodeEditor session={session} doc={doc} locked={false} onFocus={() => undefined} />,
    );
    const restoredView = EditorView.findFromDOM(second.container.querySelector<HTMLElement>(".cm-editor")!)!;
    expect(restoredView.state.facet(EditorView.darkTheme)).toBe(true);
    // Cached CRLF editing still works accurately on restored snapshot
    await act(async () => {
      restoredView.dispatch({ changes: { from: 0, to: 0, insert: "// hdr\n" } });
    });
    expect(session.find("cached.ts")?.text).toBe("// hdr\r\nexport const ok = true;\r\n");
  });

  it("explicitly styles every Lezer highlight tag with Orbyn CSS variables instead of light fallback colors", () => {
    const requiredTags = [
      tags.comment,
      tags.string,
      tags.regexp,
      tags.escape,
      tags.number,
      tags.bool,
      tags.atom,
      tags.literal,
      tags.keyword,
      tags.typeName,
      tags.tagName,
      tags.function(tags.variableName),
      tags.variableName,
      tags.special(tags.variableName),
      tags.self,
      tags.propertyName,
      tags.attributeName,
      tags.operator,
      tags.punctuation,
      tags.meta,
      tags.inserted,
      tags.deleted,
      tags.invalid,
      tags.link,
    ];
    for (const tag of requiredTags) {
      expect(editorHighlightStyle.style([tag]), `tag ${String(tag)} should have a style class`).toBeTruthy();
    }
    const rules = editorHighlightStyle.module?.getRules() ?? "";
    expect(rules).toContain("var(--code-comment)");
    expect(rules).toContain("var(--code-string)");
    expect(rules).toContain("var(--code-number)");
    expect(rules).toContain("var(--code-keyword)");
    expect(rules).toContain("var(--code-type)");
    expect(rules).toContain("var(--code-function)");
    expect(rules).toContain("var(--code-variable)");
    // Must not fall back to CM6's hardcoded light-theme hex colors.
    expect(rules).not.toMatch(/#[0-9a-f]{3,6}\b/i);
  });

  it("preserves mixed CRLF + LF + CR endings accurately during editor transactions", async () => {
    const initial = "first\nsecond\r\nthird\nfourth\r\nfifth\rend";
    const session = await openDoc("mixed.txt", initial);
    const doc = session.find("mixed.txt")!;
    const { container } = render(
      <CodeEditor session={session} doc={doc} locked={false} onFocus={() => undefined} />,
    );

    const view = EditorView.findFromDOM(container.querySelector<HTMLElement>(".cm-editor")!)!;
    expect(view.state.doc.lines).toBe(6);

    // Edit line 4 ("fourth") — sits after LF, CRLF, LF
    const line4 = view.state.doc.line(4);
    await act(async () => {
      view.dispatch({ changes: { from: line4.from, to: line4.to, insert: "FOURTH" } });
    });
    expect(session.find("mixed.txt")?.text).toBe("first\nsecond\r\nthird\nFOURTH\r\nfifth\rend");

    // Edit line 6 ("end") — sits after LF, CRLF, LF, CRLF, CR
    const line6 = view.state.doc.line(6);
    await act(async () => {
      view.dispatch({ changes: { from: line6.from, to: line6.to, insert: "END" } });
    });
    expect(session.find("mixed.txt")?.text).toBe("first\nsecond\r\nthird\nFOURTH\r\nfifth\rEND");
  });

  it("syncs external LF <-> CRLF reloads without dirtying the tab and adopts the reloaded EOL", async () => {
    const initial = "alpha\nbeta\n";
    const session = await openDoc("eol.txt", initial);
    const { container, rerender } = render(
      <CodeEditor session={session} doc={session.find("eol.txt")!} locked={false} onFocus={() => undefined} />,
    );

    const view = EditorView.findFromDOM(container.querySelector<HTMLElement>(".cm-editor")!)!;
    expect(dirty(session.find("eol.txt")!)).toBe(false);

    // Simulate external reload changing LF -> CRLF (e.g. conflict "Reload from disk")
    const reloadedCrlf = makeFile("eol.txt", "alpha\r\nbeta\r\n", "r2");
    session.update("eol.txt", { file: reloadedCrlf, text: reloadedCrlf.content });
    rerender(
      <CodeEditor session={session} doc={session.find("eol.txt")!} locked={false} onFocus={() => undefined} />,
    );

    expect(session.find("eol.txt")?.text).toBe("alpha\r\nbeta\r\n");
    expect(dirty(session.find("eol.txt")!)).toBe(false);

    // Inserting a newline now uses CRLF
    await act(async () => {
      view.dispatch({ changes: { from: 5, to: 5, insert: "\nmid" } });
    });
    expect(session.find("eol.txt")?.text).toBe("alpha\r\nmid\r\nbeta\r\n");

    // Simulate external reload back to LF with new content
    const reloadedLf = makeFile("eol.txt", "one\ntwo\n", "r3");
    session.update("eol.txt", { file: reloadedLf, text: reloadedLf.content });
    rerender(
      <CodeEditor session={session} doc={session.find("eol.txt")!} locked={false} onFocus={() => undefined} />,
    );

    expect(session.find("eol.txt")?.text).toBe("one\ntwo\n");
    expect(dirty(session.find("eol.txt")!)).toBe(false);
    expect(view.state.doc.toString()).toBe("one\ntwo\n");

    // Inserting a newline now uses LF
    await act(async () => {
      view.dispatch({ changes: { from: 3, to: 3, insert: "\nnext" } });
    });
    expect(session.find("eol.txt")?.text).toBe("one\nnext\ntwo\n");
  });

  it("preserves doc.jump cursor position and one-shot focus claim under React StrictMode double-mount", async () => {
    const content = "line one\nline two\nconst target = 42;\n";
    api.read.mockResolvedValueOnce(makeFile("jump.ts", content));
    const session = sessionFor({ projectId: `proj-strict-${++seq}`, worktreeId: "wt-main", revision: "rev1" });
    let claimed = false;
    const claimFocus = vi.fn(() => {
      if (claimed) return false;
      claimed = true;
      return true;
    });
    const targetJump = { line: 3, column: 7, claimFocus };
    await session.open("jump.ts", false, targetJump);
    const doc = session.find("jump.ts")!;

    const { container } = render(
      <StrictMode>
        <CodeEditor session={session} doc={doc} locked={false} onFocus={() => undefined} />
      </StrictMode>,
    );

    const view = EditorView.findFromDOM(container.querySelector<HTMLElement>(".cm-editor")!)!;
    await waitFor(() => expect(view.contentDOM).toHaveFocus());
    expect(claimFocus).toHaveBeenCalledTimes(1);
    expect(view.contentDOM).toHaveAttribute("data-focus-kept", "true");
    const pos = view.state.selection.main.head;
    const line = view.state.doc.lineAt(pos);
    expect({ line: line.number, column: pos - line.from + 1 }).toEqual({ line: 3, column: 7 });
    expect(session.find("jump.ts")?.jump).toBeUndefined();
  });

  it.each([false, true])(
    "returns Escape focus from editor ContextMenu to .cm-content (not .cm-scroller) and preserves ArrowRight in locked=%s mode",
    async (locked) => {
      const session = await openDoc("menu.ts", "alpha beta gamma\n");
      const doc = session.find("menu.ts")!;
      const { container } = render(
        <CodeEditor session={session} doc={doc} locked={locked} onFocus={() => undefined} />,
      );

      const view = EditorView.findFromDOM(container.querySelector<HTMLElement>(".cm-editor")!)!;
      expect(view.contentDOM).toHaveAttribute("tabindex", "0");

      // 1. Right-click context menu with an active selection.
      act(() => {
        view.focus();
        view.dispatch({ selection: { anchor: 6, head: 10 } });
      });
      fireEvent.contextMenu(view.contentDOM, { clientX: 40, clientY: 40 });
      const menuAfterRightClick = screen.getByRole("menu", { name: "Editor" });
      expect(menuAfterRightClick).toContainElement(document.activeElement as HTMLElement);

      fireEvent.keyDown(document.activeElement!, { key: "Escape" });
      expect(screen.queryByRole("menu", { name: "Editor" })).toBeNull();
      expect(view.contentDOM).toHaveFocus();
      expect(view.scrollDOM).not.toHaveFocus();
      expect(view.state.selection.main).toMatchObject({ from: 6, to: 10 });

      // ArrowRight collapses selection on .cm-content instead of scrolling .cm-scroller.
      fireEvent.keyDown(document.activeElement!, { key: "ArrowRight", code: "ArrowRight" });
      expect(view.state.selection.main).toMatchObject({ anchor: 10, head: 10, empty: true });

      // 2. Keyboard contextmenu event (clientX/clientY === 0) and Shift+F10.
      fireEvent.contextMenu(view.contentDOM, { clientX: 0, clientY: 0 });
      expect(screen.getByRole("menu", { name: "Editor" })).toContainElement(document.activeElement as HTMLElement);
      fireEvent.keyDown(document.activeElement!, { key: "Escape" });
      expect(view.contentDOM).toHaveFocus();
      expect(view.scrollDOM).not.toHaveFocus();

      fireEvent.keyDown(view.contentDOM, { key: "F10", shiftKey: true });
      expect(screen.getByRole("menu", { name: "Editor" })).toContainElement(document.activeElement as HTMLElement);
      fireEvent.keyDown(document.activeElement!, { key: "Escape" });
      expect(view.contentDOM).toHaveFocus();
      expect(view.scrollDOM).not.toHaveFocus();

      fireEvent.keyDown(document.activeElement!, { key: "ArrowRight", code: "ArrowRight" });
      expect(view.state.selection.main).toMatchObject({ anchor: 11, head: 11, empty: true });
    },
  );

  it("dismisses editor ContextMenu on external button click without stealing focus back to .cm-content", async () => {
    const session = await openDoc("outside.ts", "const a = 1;\n");
    const doc = session.find("outside.ts")!;
    const { container } = render(
      <div>
        <CodeEditor session={session} doc={doc} locked={false} onFocus={() => undefined} />
        <button type="button">External action</button>
      </div>,
    );

    const view = EditorView.findFromDOM(container.querySelector<HTMLElement>(".cm-editor")!)!;
    const external = screen.getByRole("button", { name: "External action" });

    act(() => view.focus());
    fireEvent.contextMenu(view.contentDOM, { clientX: 40, clientY: 40 });
    expect(screen.getByRole("menu", { name: "Editor" })).toBeInTheDocument();

    fireEvent.pointerDown(external);
    external.focus();
    fireEvent.click(external);
    await waitFor(() => {
      expect(screen.queryByRole("menu", { name: "Editor" })).toBeNull();
    });
    await act(async () => {
      await new Promise<void>((resolve) => requestAnimationFrame(() => resolve()));
    });

    expect(external).toHaveFocus();
    expect(view.contentDOM).not.toHaveFocus();
  });

  it("returns Escape focus to the originating split pane's .cm-content and lets Find take focus", async () => {
    const sessionA = await openDoc("pane-a.ts", "pane A content\n");
    const sessionB = await openDoc("pane-b.ts", "pane B content\n");
    const { container } = render(
      <div>
        <div data-testid="pane-a">
          <CodeEditor session={sessionA} doc={sessionA.find("pane-a.ts")!} locked={false} onFocus={() => undefined} />
        </div>
        <div data-testid="pane-b">
          <CodeEditor session={sessionB} doc={sessionB.find("pane-b.ts")!} locked={false} onFocus={() => undefined} />
        </div>
      </div>,
    );

    const viewA = EditorView.findFromDOM(container.querySelector<HTMLElement>('[data-testid="pane-a"] .cm-editor')!)!;
    const viewB = EditorView.findFromDOM(container.querySelector<HTMLElement>('[data-testid="pane-b"] .cm-editor')!)!;

    act(() => viewA.focus());
    fireEvent.contextMenu(viewA.contentDOM, { clientX: 30, clientY: 30 });
    fireEvent.keyDown(document.activeElement!, { key: "Escape" });
    expect(viewA.contentDOM).toHaveFocus();
    expect(viewB.contentDOM).not.toHaveFocus();

    act(() => viewB.focus());
    fireEvent.contextMenu(viewB.contentDOM, { clientX: 80, clientY: 80 });
    fireEvent.keyDown(document.activeElement!, { key: "Escape" });
    expect(viewB.contentDOM).toHaveFocus();
    expect(viewA.contentDOM).not.toHaveFocus();

    // Selecting Find moves focus to the search input without getting overwritten.
    fireEvent.contextMenu(viewB.contentDOM, { clientX: 80, clientY: 80 });
    fireEvent.click(screen.getByRole("menuitem", { name: /^Find/ }));
    expect(screen.queryByRole("menu", { name: "Editor" })).toBeNull();
    const searchInput = viewB.dom.querySelector<HTMLInputElement>('.cm-panel.cm-search input[name="search"]');
    expect(searchInput).not.toBeNull();
    await waitFor(() => expect(searchInput).toHaveFocus());

    // Selecting Go to Line moves focus to the goto-line input without getting overwritten.
    act(() => viewA.focus());
    fireEvent.contextMenu(viewA.contentDOM, { clientX: 30, clientY: 30 });
    fireEvent.click(screen.getByRole("menuitem", { name: /^Go to Line/ }));
    expect(screen.queryByRole("menu", { name: "Editor" })).toBeNull();
    const gotoLineInput = viewA.dom.querySelector<HTMLInputElement>(".cm-panel.cm-goto-line input");
    expect(gotoLineInput).not.toBeNull();
    await waitFor(() => expect(gotoLineInput).toHaveFocus());
  });

  it("ignores Shift+F10 and ContextMenu during IME composition and inside .cm-panels", async () => {
    const session = await openDoc("guards.ts", "const ime = true;\n");
    const doc = session.find("guards.ts")!;
    const { container } = render(
      <CodeEditor session={session} doc={doc} locked={false} onFocus={() => undefined} />,
    );

    const view = EditorView.findFromDOM(container.querySelector<HTMLElement>(".cm-editor")!)!;
    act(() => view.focus());

    // During IME composition lifecycle
    fireEvent.compositionStart(view.contentDOM);
    fireEvent.keyDown(view.contentDOM, { key: "F10", shiftKey: true });
    expect(screen.queryByRole("menu", { name: "Editor" })).toBeNull();
    fireEvent.keyDown(view.contentDOM, { key: "ContextMenu" });
    expect(screen.queryByRole("menu", { name: "Editor" })).toBeNull();
    fireEvent.compositionEnd(view.contentDOM);

    // isComposing and keyCode 229 guards
    fireEvent.keyDown(view.contentDOM, { key: "F10", shiftKey: true, isComposing: true });
    expect(screen.queryByRole("menu", { name: "Editor" })).toBeNull();
    fireEvent.keyDown(view.contentDOM, { key: "ContextMenu", keyCode: 229 });
    expect(screen.queryByRole("menu", { name: "Editor" })).toBeNull();
    fireEvent.keyUp(view.contentDOM, { key: "Enter", keyCode: 13 });
    fireEvent.compositionEnd(view.contentDOM);

    // Open search panel and verify events inside .cm-panels do not open editor menu
    fireEvent.keyDown(view.contentDOM, { key: "ContextMenu" });
    expect(screen.getByRole("menu", { name: "Editor" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("menuitem", { name: /^Find/ }));
    const searchInput = view.dom.querySelector<HTMLInputElement>('.cm-panel.cm-search input[name="search"]')!;
    expect(searchInput).not.toBeNull();

    fireEvent.keyDown(searchInput, { key: "F10", shiftKey: true });
    expect(screen.queryByRole("menu", { name: "Editor" })).toBeNull();
    fireEvent.keyDown(searchInput, { key: "ContextMenu" });
    expect(screen.queryByRole("menu", { name: "Editor" })).toBeNull();
    fireEvent.contextMenu(searchInput, { clientX: 20, clientY: 20 });
    expect(screen.queryByRole("menu", { name: "Editor" })).toBeNull();
  });

  it("opens via ContextMenu key, restores .cm-content on Escape, and anchors scrolled fallback to host rect", async () => {
    const session = await openDoc("scrolled.ts", "line 1\nline 2\n");
    const doc = session.find("scrolled.ts")!;
    const { container } = render(
      <CodeEditor session={session} doc={doc} locked={false} onFocus={() => undefined} />,
    );

    const editorHost = container.querySelector<HTMLElement>(".code-editor")!;
    const view = EditorView.findFromDOM(container.querySelector<HTMLElement>(".cm-editor")!)!;
    act(() => view.focus());

    const makeRect = (left: number, top: number, width: number, height: number): DOMRect =>
      ({ left, top, right: left + width, bottom: top + height, width, height, x: left, y: top, toJSON: () => ({}) } as DOMRect);

    vi.spyOn(editorHost, "getBoundingClientRect").mockReturnValue(makeRect(120, 80, 500, 400));
    vi.spyOn(view.contentDOM, "getBoundingClientRect").mockReturnValue(makeRect(120, -900, 500, 1100));
    const coordsSpy = vi.spyOn(view, "coordsAtPos").mockReturnValue(null);

    try {
      // Null caret falls back to host rect (120+8, 80+8) rather than negative .cm-content top (-900).
      fireEvent.keyDown(view.contentDOM, { key: "ContextMenu" });
      const menuFromHost = screen.getByRole("menu", { name: "Editor" });
      expect(menuFromHost).toContainElement(document.activeElement as HTMLElement);
      expect(menuFromHost.style.left).toBe("128px");
      expect(menuFromHost.style.top).toBe("88px");

      fireEvent.keyDown(document.activeElement!, { key: "Escape" });
      expect(screen.queryByRole("menu", { name: "Editor" })).toBeNull();
      expect(view.contentDOM).toHaveFocus();
      expect(view.scrollDOM).not.toHaveFocus();

      // Off-pane caret coords are clamped inside host rect.
      coordsSpy.mockReturnValue({ left: 200, right: 200, top: -50, bottom: -30 });
      fireEvent.keyDown(view.contentDOM, { key: "ContextMenu" });
      const clampedMenu = screen.getByRole("menu", { name: "Editor" });
      expect(clampedMenu.style.left).toBe("200px");
      expect(clampedMenu.style.top).toBe("88px");
    } finally {
      vi.restoreAllMocks();
    }
  });
});
