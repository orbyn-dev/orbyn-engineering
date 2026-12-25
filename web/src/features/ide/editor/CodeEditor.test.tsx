import { StrictMode } from "react";
import { act, cleanup, render, waitFor } from "@testing-library/react";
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
});
