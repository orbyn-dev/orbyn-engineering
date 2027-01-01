import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { EditorView } from "@codemirror/view";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { FileContent } from "../../../api/types";
import { useUi } from "../../../product/state/ui";
import { CodeEditor } from "../CodeEditor";
import { pruneProjectSessions, sessionFor } from "../session/codeSession";

const api = vi.hoisted(() => ({
  tree: vi.fn(),
  read: vi.fn(),
  save: vi.fn(),
  search: vi.fn(),
  diff: vi.fn(),
  stage: vi.fn(),
  fileAction: vi.fn(),
  openOutside: vi.fn(),
}));
vi.mock("../api", () => ({ checkoutApi: () => api }));

let seq = 0;
let originalClipboard: PropertyDescriptor | undefined;

function makeFile(path: string, content: string, revision = "r1"): FileContent {
  return {
    path,
    content,
    revision,
    read_only: false,
    size: content.length,
    max_bytes: 10 * 1024 * 1024,
    binary: false,
    truncated: false,
  };
}

function mockPendingClipboard(refusal: boolean, pasteText = "MARK") {
  let complete!: () => void;
  const pending = new Promise<string>((resolve, reject) => {
    complete = () => (refusal ? reject(new Error("Clipboard denied")) : resolve(pasteText));
  });
  const writeText = vi.fn(async (_value: string) => { await pending; });
  const readText = vi.fn(() => pending);
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText, readText } });
  return { pending, complete, writeText, readText };
}

beforeEach(() => {
  originalClipboard = Object.getOwnPropertyDescriptor(navigator, "clipboard");
  vi.resetAllMocks();
  useUi.setState({
    wordWrap: false,
    typography: { uiFont: "", uiSize: 16, chatSize: 16, codeFont: "", codeSize: 13, terminalSize: 12 },
  });
});

afterEach(() => {
  cleanup();
  pruneProjectSessions(new Set());
  if (originalClipboard) Object.defineProperty(navigator, "clipboard", originalClipboard);
  else Reflect.deleteProperty(navigator, "clipboard");
});

type RaceKind = "none" | "selection" | "replacement" | "focus" | "unmount" | "locked" | "refusal" | "ime" | "inert" | "hidden";

describe("CodeEditor async clipboard ownership", () => {
  for (const op of ["Cut", "Paste"] as const) {
    for (const change of [
      "none", "selection", "replacement", "focus", "unmount", "locked", "refusal", "ime", "inert", "hidden",
    ] as const satisfies readonly RaceKind[]) {
      it(`${op} delayed during ${change}`, async () => {
        const path = "src/sample.ts";
        const initial = "hello world\n";
        api.read.mockResolvedValueOnce(makeFile(path, initial));
        const session = sessionFor({ projectId: `clip-${++seq}`, worktreeId: "main", revision: "rev" });
        await session.open(path, true);

        const { pending, complete, writeText, readText } = mockPendingClipboard(change === "refusal");
        const renderEditor = (locked: boolean) => (
          <>
            <button type="button">Elsewhere</button>
            <div data-testid="editor-wrap">
              <CodeEditor session={session} doc={session.find(path)!} locked={locked} onFocus={() => {}} />
            </div>
          </>
        );
        const { container, rerender, unmount } = render(renderEditor(false));
        const host = container.querySelector<HTMLElement>(".code-editor")!;
        const view = EditorView.findFromDOM(container.querySelector<HTMLElement>(".cm-editor")!)!;

        act(() => {
          view.focus();
          view.dispatch({ selection: { anchor: 0, head: 5 } });
        });
        fireEvent.contextMenu(host, { clientX: 20, clientY: 20 });
        fireEvent.click(await screen.findByRole("menuitem", { name: new RegExp(`^${op}`) }));

        if (op === "Cut") expect(writeText).toHaveBeenCalledWith("hello");
        else expect(readText).toHaveBeenCalledTimes(1);

        if (change === "selection") act(() => view.dispatch({ selection: { anchor: 6, head: 11 } }));
        if (change === "replacement") {
          act(() => view.dispatch({ changes: { from: 0, to: 5, insert: "fresh" }, selection: { anchor: 0, head: 5 } }));
        }
        if (change === "locked") rerender(renderEditor(true));
        if (change === "unmount") unmount();
        if (change === "ime") fireEvent.compositionStart(view.contentDOM);
        if (change === "inert") screen.getByTestId("editor-wrap").setAttribute("inert", "");
        if (change === "hidden") screen.getByTestId("editor-wrap").setAttribute("hidden", "");
        if (change === "focus") {
          const other = screen.getByRole("button", { name: "Elsewhere" });
          other.focus();
          expect(other).toHaveFocus();
        }

        await act(async () => {
          complete();
          await pending.catch(() => undefined);
        });

        const current = session.find(path)?.text;
        if (change === "none") {
          expect(current).toBe(op === "Cut" ? " world\n" : "MARK world\n");
          expect(view.contentDOM).toHaveFocus();
        }
        if (change === "selection") expect(current).toBe(initial);
        if (change === "replacement") expect(current).toBe("fresh world\n");
        if (change === "focus") {
          expect(current).toBe(initial);
          expect(screen.getByRole("button", { name: "Elsewhere" })).toHaveFocus();
        }
        if (["locked", "unmount", "refusal", "ime", "inert", "hidden"].includes(change)) {
          expect(current).toBe(initial);
        }
        expect(api.save).not.toHaveBeenCalled();
      });
    }

    it(`${op} aborts without mutating when switching tabs or split-pane focus while pending`, async () => {
      api.read
        .mockResolvedValueOnce(makeFile("a.ts", "hello world\n"))
        .mockResolvedValueOnce(makeFile("b.ts", "pane B text\n"));
      const session = sessionFor({ projectId: `clip-split-${++seq}`, worktreeId: "main", revision: "rev" });
      await session.open("a.ts", true);
      await session.open("b.ts", true);

      const { pending, complete, writeText, readText } = mockPendingClipboard(false);
      const { container, rerender } = render(
        <div>
          <div data-testid="pane-a">
            <CodeEditor session={session} doc={session.find("a.ts")!} locked={false} onFocus={() => {}} />
          </div>
          <div data-testid="pane-b">
            <CodeEditor session={session} doc={session.find("b.ts")!} locked={false} onFocus={() => {}} />
          </div>
        </div>,
      );

      const hostA = container.querySelector<HTMLElement>('[data-testid="pane-a"] .code-editor')!;
      const viewA = EditorView.findFromDOM(container.querySelector<HTMLElement>('[data-testid="pane-a"] .cm-editor')!)!;
      const viewB = EditorView.findFromDOM(container.querySelector<HTMLElement>('[data-testid="pane-b"] .cm-editor')!)!;

      act(() => {
        viewA.focus();
        viewA.dispatch({ selection: { anchor: 0, head: 5 } });
      });
      fireEvent.contextMenu(hostA, { clientX: 20, clientY: 20 });
      fireEvent.click(await screen.findByRole("menuitem", { name: new RegExp(`^${op}`) }));
      if (op === "Cut") expect(writeText).toHaveBeenCalledWith("hello");
      else expect(readText).toHaveBeenCalledTimes(1);

      act(() => {
        viewB.focus();
        viewB.dispatch({ selection: { anchor: 0, head: 4 } });
      });
      await act(async () => {
        complete();
        await pending;
      });

      expect(session.find("a.ts")?.text).toBe("hello world\n");
      expect(session.find("b.ts")?.text).toBe("pane B text\n");
      expect(viewB.contentDOM).toHaveFocus();

      // Switching the active document in the same editor also cancels pending completion.
      const nextClip = mockPendingClipboard(false);
      act(() => {
        viewA.focus();
        viewA.dispatch({ selection: { anchor: 0, head: 5 } });
      });
      fireEvent.contextMenu(hostA, { clientX: 20, clientY: 20 });
      fireEvent.click(await screen.findByRole("menuitem", { name: new RegExp(`^${op}`) }));
      if (op === "Cut") expect(nextClip.writeText).toHaveBeenCalledWith("hello");
      else expect(nextClip.readText).toHaveBeenCalledTimes(1);

      rerender(
        <div>
          <div data-testid="pane-a">
            <CodeEditor session={session} doc={session.find("b.ts")!} locked={false} onFocus={() => {}} />
          </div>
        </div>,
      );
      await act(async () => {
        nextClip.complete();
        await nextClip.pending;
      });
      expect(session.find("a.ts")?.text).toBe("hello world\n");
      expect(session.find("b.ts")?.text).toBe("pane B text\n");
    });
  }

  it("supersedes an earlier in-flight Cut when a newer Paste starts before Cut resolves", async () => {
    api.read.mockResolvedValueOnce(makeFile("overlap.ts", "hello world\n"));
    const session = sessionFor({ projectId: `clip-overlap-${++seq}`, worktreeId: "main", revision: "rev" });
    await session.open("overlap.ts", true);

    const firstCut = mockPendingClipboard(false);
    const { container } = render(
      <CodeEditor session={session} doc={session.find("overlap.ts")!} locked={false} onFocus={() => {}} />,
    );
    const host = container.querySelector<HTMLElement>(".code-editor")!;
    const view = EditorView.findFromDOM(container.querySelector<HTMLElement>(".cm-editor")!)!;

    act(() => {
      view.focus();
      view.dispatch({ selection: { anchor: 0, head: 5 } });
    });
    fireEvent.contextMenu(host, { clientX: 20, clientY: 20 });
    fireEvent.click(await screen.findByRole("menuitem", { name: /^Cut/ }));
    expect(firstCut.writeText).toHaveBeenCalledWith("hello");

    const secondPaste = mockPendingClipboard(true);
    fireEvent.contextMenu(host, { clientX: 20, clientY: 20 });
    fireEvent.click(await screen.findByRole("menuitem", { name: /^Paste/ }));
    expect(secondPaste.readText).toHaveBeenCalledTimes(1);

    await act(async () => {
      secondPaste.complete();
      await secondPaste.pending.catch(() => undefined);
      firstCut.complete();
      await firstCut.pending;
    });
    expect(session.find("overlap.ts")?.text).toBe("hello world\n");
  });

  it.each([
    {
      label: "CRLF at EOF",
      initial: "first\r\n",
      anchor: "eof" as const,
      clip: "one\r\ntwo",
      expectedText: "first\r\none\r\ntwo",
      expectedHead: 13,
    },
    {
      label: "CRLF mid-document",
      initial: "alpha\r\nbeta\r\n",
      anchor: 5,
      clip: "one\r\ntwo",
      expectedText: "alphaone\r\ntwo\r\nbeta\r\n",
      expectedHead: 12,
    },
    {
      label: "pure CR mid-document",
      initial: "alpha\rbeta\r",
      anchor: 5,
      clip: "one\rtwo",
      expectedText: "alphaone\rtwo\rbeta\r",
      expectedHead: 12,
    },
  ])("pastes $label with normalized caret offset", async ({ initial, anchor, clip, expectedText, expectedHead }) => {
    api.read.mockResolvedValueOnce(makeFile("eol.ts", initial));
    const session = sessionFor({ projectId: `clip-eol-${++seq}`, worktreeId: "main", revision: "rev" });
    await session.open("eol.ts", true);

    const { pending, complete, readText } = mockPendingClipboard(false, clip);
    const { container } = render(
      <CodeEditor session={session} doc={session.find("eol.ts")!} locked={false} onFocus={() => {}} />,
    );
    const host = container.querySelector<HTMLElement>(".code-editor")!;
    const view = EditorView.findFromDOM(container.querySelector<HTMLElement>(".cm-editor")!)!;

    act(() => {
      view.focus();
      view.dispatch({ selection: { anchor: anchor === "eof" ? view.state.doc.length : anchor } });
    });
    fireEvent.contextMenu(host, { clientX: 20, clientY: 20 });
    fireEvent.click(await screen.findByRole("menuitem", { name: /^Paste/ }));
    expect(readText).toHaveBeenCalledTimes(1);
    await act(async () => {
      complete();
      await pending;
    });

    expect(session.find("eol.ts")?.text).toBe(expectedText);
    expect(view.state.selection.main.head).toBe(expectedHead);
  });
});
