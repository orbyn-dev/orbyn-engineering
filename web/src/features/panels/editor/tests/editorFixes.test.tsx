import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { createRef } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createReposMock } from "../../../../../mock/repos";
import {
  hasExternalDirtyBuffers,
  resetCodeBufferBridge,
  takeStagedBuffer,
} from "../../../../product/state/navigation/codeBufferBridge";
import * as codeNavigation from "../../../../product/state/navigation/codeNavigation";
import { useWorkspace } from "../../../../product/state/workspace";
import { setReposApi } from "../../../repos";
import { Viewer } from "../../files/FileViewer";
import { CodeEditor, type CodeEditorHandle } from "../CodeEditor";
import { EditorTitleExtras } from "../EditorTitleExtras";
import { fileKey, saveSession, useEditorSessions } from "../editorSessions";

const TEXT = "const a = 1;\nconst b = 2;\nconst c = 3;\n";

function serve(content = TEXT, path = "src/demo.ts") {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: string) => {
      const url = String(input);
      if (url.includes("/api/editors")) return new Response("[]");
      return new Response(
        JSON.stringify({
          path,
          revision: "r1",
          content,
          size: content.length,
          binary: false,
          truncated: false,
          read_only: false,
        }),
      );
    }),
  );
}

beforeEach(() => {
  resetCodeBufferBridge();
  useEditorSessions.setState({ sessions: {}, locked: {} });
  useWorkspace.setState({ threads: { t: { id: "t", project_id: "p1", cwd: "/repo" } as never } });
});

afterEach(() => {
  resetCodeBufferBridge();
  setReposApi(null);
  vi.restoreAllMocks();
});

describe("panels/editor fixes (IDE-031, IDE-033, IDE-052)", () => {
  it("scopes EditorTitleExtras focus return to its own panel container when multiple editors exist", async () => {
    const firstKey = fileKey("t", "/repo", "first.ts");
    const secondKey = fileKey("t", "/repo", "second.ts");
    useEditorSessions.setState({
      sessions: {
        [firstKey]: {
          key: firstKey,
          threadId: "t",
          cwd: "/repo",
          path: "first.ts",
          line: null,
          tabs: ["tab1"],
          text: "edited first",
          saved: "first",
          eol: "LF",
          mixed: false,
          revision: "r1",
          saving: false,
          trouble: null,
        },
        [secondKey]: {
          key: secondKey,
          threadId: "t",
          cwd: "/repo",
          path: "second.ts",
          line: null,
          tabs: ["tab2"],
          text: "edited second",
          saved: "second",
          eol: "LF",
          mixed: false,
          revision: "r1",
          saving: false,
          trouble: null,
        },
      },
      locked: {},
    });

    const onSaveSecond = vi.fn();
    render(
      <div>
        <section className="panel-tab-pane">
          <EditorTitleExtras threadId="t" tabId="tab1" onSave={() => undefined} />
          <textarea className="ed-ta" aria-label="First editor" defaultValue="first" />
        </section>
        <section className="panel-tab-pane">
          <EditorTitleExtras threadId="t" tabId="tab2" onSave={onSaveSecond} />
          <textarea className="ed-ta" aria-label="Second editor" defaultValue="second" />
        </section>
      </div>,
    );

    const saveButtons = screen.getAllByRole("button", { name: "Save" });
    await userEvent.click(saveButtons[1]!);
    expect(onSaveSecond).toHaveBeenCalledTimes(1);
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Second editor" })).toHaveFocus());
    expect(screen.getByRole("textbox", { name: "First editor" })).not.toHaveFocus();
  });

  it("uses measured computed lineHeight instead of hardcoded 19px and scrolls horizontally on select()", () => {
    const ref = createRef<CodeEditorHandle>();
    const longLine = `${"x".repeat(120)}NEEDLE_TOKEN`;
    const value = `line1\nline2\n${longLine}\n`;
    const onChange = vi.fn();
    const { container } = render(
      <CodeEditor
        ref={ref}
        text={value}
        grammar="typescript"
        label="Edit long.ts"
        readOnly={false}
        onChange={onChange}
        onCursor={() => undefined}
        onComment={() => undefined}
      />,
    );

    const textarea = screen.getByRole("textbox", { name: "Edit long.ts" }) as HTMLTextAreaElement;
    textarea.style.lineHeight = "26px";
    textarea.style.paddingTop = "6px";
    textarea.style.fontSize = "14px";
    Object.defineProperty(textarea, "clientWidth", { configurable: true, value: 200 });
    Object.defineProperty(textarea, "clientHeight", { configurable: true, value: 120 });

    // Trigger ResizeObserver / window resize metric measurement
    act(() => {
      window.dispatchEvent(new Event("resize"));
    });

    // Hover at y = 6 + 2 * 26 + 5 = 63 => line 3 (would have been line 4 under hardcoded 19px)
    fireEvent.mouseMove(container.querySelector(".ed-gutw")!, { clientY: 63 });
    expect(screen.getByRole("button", { name: "Comment on line 3" })).toBeInTheDocument();

    // Selecting a far-right token scrolls horizontally so scrollLeft > 0
    const start = value.indexOf("NEEDLE_TOKEN");
    act(() => {
      ref.current?.select(start, start + "NEEDLE_TOKEN".length);
    });
    expect(textarea.scrollLeft).toBeGreaterThan(0);
  });

  it("supports Tab indent and Shift+Tab outdent, releasing Shift+Tab when no indentation exists", () => {
    let current = "alpha\nbeta";
    const onChange = vi.fn((next: string) => {
      current = next;
    });
    const { rerender } = render(
      <CodeEditor
        text={current}
        grammar="typescript"
        label="Edit indent.ts"
        readOnly={false}
        onChange={onChange}
        onCursor={() => undefined}
      />,
    );

    const textarea = screen.getByRole("textbox", { name: "Edit indent.ts" }) as HTMLTextAreaElement;
    textarea.focus();
    textarea.setSelectionRange(0, 0);

    // Tab inserts 2 spaces
    const tabEvent = new KeyboardEvent("keydown", { key: "Tab", bubbles: true, cancelable: true });
    fireEvent(textarea, tabEvent);
    expect(tabEvent.defaultPrevented).toBe(true);
    expect(current).toBe("  alpha\nbeta");

    rerender(
      <CodeEditor
        text={current}
        grammar="typescript"
        label="Edit indent.ts"
        readOnly={false}
        onChange={onChange}
        onCursor={() => undefined}
      />,
    );
    textarea.setSelectionRange(2, 2);

    // Shift+Tab removes leading indentation
    const outdentEvent = new KeyboardEvent("keydown", { key: "Tab", shiftKey: true, bubbles: true, cancelable: true });
    fireEvent(textarea, outdentEvent);
    expect(outdentEvent.defaultPrevented).toBe(true);
    expect(current).toBe("alpha\nbeta");

    rerender(
      <CodeEditor
        text={current}
        grammar="typescript"
        label="Edit indent.ts"
        readOnly={false}
        onChange={onChange}
        onCursor={() => undefined}
      />,
    );
    textarea.setSelectionRange(0, 0);

    // Shift+Tab with no leading whitespace does NOT call preventDefault so keyboard users can escape focus
    const escapeEvent = new KeyboardEvent("keydown", { key: "Tab", shiftKey: true, bubbles: true, cancelable: true });
    fireEvent(textarea, escapeEvent);
    expect(escapeEvent.defaultPrevented).toBe(false);
  });

  it("prevents browser Save Page As on Cmd/Ctrl+S even in read-only files", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: string) => {
        if (String(input).includes("/api/editors")) return new Response("[]");
        return new Response(
          JSON.stringify({
            path: "readonly.ts",
            revision: "r1",
            content: "export const LOCKED = true;\n",
            size: 28,
            binary: false,
            truncated: false,
            read_only: true,
          }),
        );
      }),
    );

    render(<Viewer threadId="t" tabId="tab" path="readonly.ts" line={null} />);
    const textarea = await screen.findByRole("textbox", { name: "Read readonly.ts" });
    const ctrlSave = new KeyboardEvent("keydown", { key: "s", ctrlKey: true, bubbles: true, cancelable: true });
    fireEvent(textarea, ctrlSave);
    expect(ctrlSave.defaultPrevented).toBe(true);

    vi.spyOn(navigator, "platform", "get").mockReturnValue("MacIntel");
    const cmdSave = new KeyboardEvent("keydown", { key: "s", metaKey: true, bubbles: true, cancelable: true });
    fireEvent(textarea, cmdSave);
    expect(cmdSave.defaultPrevented).toBe(true);
  });

  it("hands off unsaved FileEditor edits into Code mode and resolves real secondary repo checkout path", async () => {
    serve("export const x = 1;\n", "notes.ts");
    const openCode = vi.spyOn(codeNavigation, "openCodeLocation").mockResolvedValue(undefined);
    setReposApi({
      ...createReposMock(),
      taskFolder: vi.fn().mockResolvedValue({
        root: "/repo",
        branch: "task",
        max_per_thread: 8,
        repos: [{ repo_id: "planner", name: "real-planner-dir", branch: "task", trusted: true, added: 0, deleted: 0 }],
      }),
    });

    render(
      <>
        <EditorTitleExtras threadId="t" tabId="tab" onSave={() => void saveSession(fileKey("t", "/repo", "notes.ts", "planner"))} />
        <Viewer threadId="t" tabId="tab" path="notes.ts" repoId="planner" repoName="Display Name (sanitized)" line={null} />
      </>,
    );

    const box = await screen.findByRole("textbox", { name: "Edit notes.ts" });
    await userEvent.type(box, "// draft\n");
    expect(hasExternalDirtyBuffers()).toBe(true);

    await userEvent.click(screen.getByRole("button", { name: "Open in Code" }));

    await waitFor(() =>
      expect(openCode).toHaveBeenCalledWith(
        expect.objectContaining({
          project_id: "p1",
          path: "notes.ts",
          repoId: "planner",
          worktreePath: "/repo/real-planner-dir",
          switch_to_ide: true,
        }),
      ),
    );
    const staged = takeStagedBuffer(
      { projectId: "p1", repoId: "planner", worktreeId: "wt-1", worktreePath: "/repo/real-planner-dir" },
      "notes.ts",
    );
    expect(staged?.text).toContain("// draft");
  });

  it("registers dirty FileViewer Markdown drafts in codeBufferBridge and hands them off via Open in Code", async () => {
    serve("# Original\n", "README.md");
    const openCode = vi.spyOn(codeNavigation, "openCodeLocation").mockResolvedValue(undefined);

    render(<Viewer threadId="t" tabId="tab" path="README.md" line={null} />);
    await screen.findByRole("heading", { name: "Original" });
    await userEvent.click(screen.getByRole("radio", { name: "Edit" }));
    const box = screen.getByRole("textbox", { name: "Edit README.md" });
    await userEvent.type(box, "\nExtra line");

    expect(hasExternalDirtyBuffers()).toBe(true);

    await userEvent.click(screen.getByRole("button", { name: "Open in Code" }));
    await waitFor(() =>
      expect(openCode).toHaveBeenCalledWith(
        expect.objectContaining({
          project_id: "p1",
          path: "README.md",
          worktreePath: "/repo",
          switch_to_ide: true,
        }),
      ),
    );
    const staged = takeStagedBuffer({ projectId: "p1", worktreeId: "wt-1", worktreePath: "/repo" }, "README.md");
    expect(staged?.text).toContain("Extra line");
  });
});

it("windows the paint layer and gutter while preserving all 5,000 editable lines", () => {
  const text = Array.from({ length: 5000 }, (_, i) => "row-" + (i + 1)).join("\n");
  const { container } = render(
    <CodeEditor text={text} label="large" grammar={null} readOnly={false} onChange={vi.fn()} onCursor={vi.fn()} />,
  );
  const editor = screen.getByLabelText("large") as HTMLTextAreaElement;
  expect(editor.value).toBe(text);
  const paint = container.querySelector(".ed-hl")!;
  expect(paint.querySelectorAll("span").length).toBeLessThan(200);
  expect(paint.textContent).not.toContain("row-5000");
  fireEvent.scroll(editor, { target: { scrollTop: 4980 * 19 } });
  expect(paint.textContent).toContain("row-5000");
  expect(container.querySelector(".ed-gut")!.textContent).toContain("5000");
});
