import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { EditorView } from "@codemirror/view";
import { undo } from "@codemirror/commands";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { FileContent } from "../../../api/types";
import { useUi } from "../../../product/state/ui";
import { CodeEditor } from "../CodeEditor";
import { checkLargeFileGuard, detectFileStats } from "../editor/editorMenu";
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
function makeFile(path: string, content: string): FileContent {
  return {
    path, content, revision: "r1", read_only: false,
    size: content.length, max_bytes: 10 * 1024 * 1024, binary: false, truncated: false,
  };
}

beforeEach(() => {
  vi.resetAllMocks();
  useUi.setState({
    wordWrap: false,
    typography: { uiFont: "", uiSize: 16, chatSize: 16, codeFont: "", codeSize: 13, terminalSize: 12 },
  });
});

afterEach(() => {
  vi.restoreAllMocks();
  cleanup();
  pruneProjectSessions(new Set());
});

describe("Editor craft: context menu, reactive preferences, large-file guard, and file stats", () => {
  it("detects indentation (Spaces 2, Spaces 4, Tabs) and EOL (LF, CRLF, CR) accurately", () => {
    expect(detectFileStats("fn main() {\n  let x = 1;\n}\n")).toEqual({ indentLabel: "Spaces 2", tabSize: 2, eolLabel: "LF" });
    expect(detectFileStats("def f():\r\n    return 1\r\n")).toEqual({ indentLabel: "Spaces 4", tabSize: 4, eolLabel: "CRLF" });
    expect(detectFileStats("func f() {\r\treturn\r}")).toEqual({ indentLabel: "Tabs", tabSize: 4, eolLabel: "CR" });
  });

  it("triggers large-file and minified-line guards and lets the user toggle highlighting", async () => {
    expect(checkLargeFileGuard("short line\n").guarded).toBe(false);
    expect(checkLargeFileGuard("x".repeat(12_000)).reason).toBe("minified");
    expect(checkLargeFileGuard("a\n", 600 * 1024).reason).toBe("large");

    const minified = `const a=${"1+".repeat(6000)}0;`;
    api.read.mockResolvedValueOnce(makeFile("bundle.min.js", minified));
    const session = sessionFor({ projectId: `ed-${++seq}`, worktreeId: "main", revision: "rev" });
    await session.open("bundle.min.js", true);

    render(<CodeEditor session={session} doc={session.find("bundle.min.js")!} locked={false} onFocus={() => {}} />);
    expect(screen.getByRole("status")).toHaveTextContent("Large/minified file — syntax highlighting paused for speed");
    const toggle = screen.getByRole("button", { name: "Enable highlighting" });
    fireEvent.click(toggle);
    expect(screen.getByRole("button", { name: "Pause highlighting" })).toBeVisible();
  });

  it("applies useUi typography and wordWrap reactively via CM6 compartments without destroying undo history", async () => {
    api.read.mockResolvedValueOnce(makeFile("app.ts", "const value = 1;\n"));
    const session = sessionFor({ projectId: `ed-${++seq}`, worktreeId: "main", revision: "rev" });
    await session.open("app.ts", true);

    const { container } = render(
      <CodeEditor session={session} doc={session.find("app.ts")!} locked={false} onFocus={() => {}} />,
    );
    const view = EditorView.findFromDOM(container.querySelector<HTMLElement>(".cm-editor")!)!;
    act(() => view.dispatch({ changes: { from: 0, insert: "// top\n" } }));
    expect(session.find("app.ts")?.text).toBe("// top\nconst value = 1;\n");

    act(() => {
      useUi.setState({
        wordWrap: true,
        typography: { uiFont: "", uiSize: 16, chatSize: 16, codeFont: "Fira Code", codeSize: 15, terminalSize: 12 },
      });
    });

    await waitFor(() => {
      expect(container.querySelector(".cm-lineWrapping")).not.toBeNull();
    });
    // EditorView instance and undo stack survive preference reconfiguration intact.
    expect(EditorView.findFromDOM(container.querySelector<HTMLElement>(".cm-editor")!)).toBe(view);
    act(() => { expect(undo(view)).toBe(true); });
    expect(session.find("app.ts")?.text).toBe("const value = 1;\n");
  });

  it("opens native Orbyn ContextMenu on right-click with clipboard, navigation, Reveal, and Send Selection actions", async () => {
    vi.spyOn(navigator, "platform", "get").mockReturnValue("Win32");
    api.read.mockResolvedValueOnce(makeFile("src/main.rs", "fn main() {\n  println!(\"hi\");\n}\n"));
    const session = sessionFor({ projectId: `ed-${++seq}`, worktreeId: "main", revision: "rev" });
    await session.open("src/main.rs", true);

    const revealSpy = vi.fn();
    const sendSelectionSpy = vi.fn();
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });

    const { container } = render(
      <CodeEditor
        session={session}
        doc={session.find("src/main.rs")!}
        locked={false}
        cwd="/project"
        gitMarks={new Map([[1, "added"]])}
        onRevealInFinder={revealSpy}
        onSendSelection={sendSelectionSpy}
        onFocus={() => {}}
      />,
    );

    expect(container.querySelector('[data-git-change="added"]')).not.toBeNull();

    const editorHost = container.querySelector<HTMLElement>(".code-editor")!;
    const view = EditorView.findFromDOM(container.querySelector<HTMLElement>(".cm-editor")!)!;

    // Without selection: Cut, Copy, and Send Selection to Chat are disabled.
    fireEvent.contextMenu(editorHost, { clientX: 50, clientY: 50 });
    expect(screen.getByRole("menuitem", { name: /^Cut/ })).toBeDisabled();
    expect(screen.getByRole("menuitem", { name: /^Copy$/ })).toBeDisabled();
    expect(screen.getByRole("menuitem", { name: "Send Selection to Chat" })).toBeDisabled();
    fireEvent.click(screen.getByRole("menuitem", { name: "Reveal in Explorer" }));
    expect(revealSpy).toHaveBeenCalledWith("src/main.rs");

    // With selection: Copy and Send Selection to Chat are enabled and invoke handlers cleanly.
    act(() => view.dispatch({ selection: { anchor: 0, head: 9 } }));
    fireEvent.contextMenu(editorHost, { clientX: 60, clientY: 60 });
    expect(screen.getByRole("menuitem", { name: /^Copy$/ })).toBeEnabled();
    fireEvent.click(screen.getByRole("menuitem", { name: "Send Selection to Chat" }));
    expect(sendSelectionSpy).toHaveBeenCalledWith({ line: 1, end: 1, text: "fn main()" });
  });

  it("guards async Cut on failed clipboard writes and guards async Paste when editor locks or unmounts", async () => {
    api.read.mockResolvedValueOnce(makeFile("src/safe.ts", "hello world\n"));
    const session = sessionFor({ projectId: `ed-${++seq}`, worktreeId: "main", revision: "rev" });
    await session.open("src/safe.ts", true);

    const writeText = vi.fn().mockRejectedValueOnce(new Error("Clipboard denied")).mockResolvedValueOnce(undefined);
    let resolveRead!: (value: string) => void;
    const readText = vi.fn(() => new Promise<string>((resolve) => { resolveRead = resolve; }));
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText, readText } });

    const { container, rerender } = render(
      <CodeEditor session={session} doc={session.find("src/safe.ts")!} locked={false} onFocus={() => {}} />,
    );
    const editorHost = container.querySelector<HTMLElement>(".code-editor")!;
    const view = EditorView.findFromDOM(container.querySelector<HTMLElement>(".cm-editor")!)!;

    // Failed clipboard write during Cut must NEVER delete selected text.
    act(() => view.dispatch({ selection: { anchor: 0, head: 5 } }));
    fireEvent.contextMenu(editorHost, { clientX: 20, clientY: 20 });
    await act(async () => { fireEvent.click(screen.getByRole("menuitem", { name: /^Cut/ })); });
    expect(session.find("src/safe.ts")?.text).toBe("hello world\n");

    // Successful clipboard write during Cut deletes selected text.
    fireEvent.contextMenu(editorHost, { clientX: 20, clientY: 20 });
    await act(async () => { fireEvent.click(screen.getByRole("menuitem", { name: /^Cut/ })); });
    await waitFor(() => expect(session.find("src/safe.ts")?.text).toBe(" world\n"));

    // Pending async Paste must NOT mutate the document after the editor switches to locked/read-only.
    fireEvent.contextMenu(editorHost, { clientX: 20, clientY: 20 });
    fireEvent.click(screen.getByRole("menuitem", { name: /^Paste/ }));
    rerender(<CodeEditor session={session} doc={session.find("src/safe.ts")!} locked onFocus={() => {}} />);
    await act(async () => { resolveRead("SHOULD_NOT_PASTE"); });
    expect(session.find("src/safe.ts")?.text).toBe(" world\n");
  });
});
