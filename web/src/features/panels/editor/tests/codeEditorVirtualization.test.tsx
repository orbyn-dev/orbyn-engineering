import { act, fireEvent, render, screen } from "@testing-library/react";
import { createRef } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { CodeEditor, type CodeEditorHandle } from "../CodeEditor";

function makeLines(count: number, label = "line"): string {
  return Array.from({ length: count }, (_, i) => `const ${label}_${i + 1} = ${i + 1};`).join("\n");
}

afterEach(() => {
  vi.restoreAllMocks();
});

describe("CodeEditor line virtualization", () => {
  it("renders all lines for small files", () => {
    const text = makeLines(40);
    const { container } = render(
      <CodeEditor
        text={text}
        grammar={null}
        label="Edit small.ts"
        readOnly={false}
        onChange={vi.fn()}
        onCursor={vi.fn()}
      />,
    );

    const rows = container.querySelectorAll(".ed-hl > span > span");
    expect(rows).toHaveLength(40);
    const gutter = container.querySelector(".ed-gut > span")!.textContent ?? "";
    expect(gutter.split("\n")).toHaveLength(40);
    expect(gutter.startsWith("1\n2\n")).toBe(true);
    expect(gutter.endsWith("\n40")).toBe(true);
  });

  it("renders a bounded DOM window for large files even when clientHeight is 0 in jsdom", () => {
    const text = makeLines(2000);
    const { container } = render(
      <CodeEditor
        text={text}
        grammar={null}
        label="Edit huge.ts"
        readOnly={false}
        onChange={vi.fn()}
        onCursor={vi.fn()}
      />,
    );

    const textarea = screen.getByRole("textbox", { name: "Edit huge.ts" });
    expect(textarea).toHaveAttribute("data-lines", "2000");

    const rows = container.querySelectorAll(".ed-hl > span > span");
    expect(rows.length).toBeGreaterThan(20);
    expect(rows.length).toBeLessThan(200);

    const gutterLines = (container.querySelector(".ed-gut > span")!.textContent ?? "").split("\n");
    expect(gutterLines.length).toBe(rows.length);
    expect(gutterLines[0]).toBe("1");
  });

  it("preserves scroll-to-line via select(), scroll window updates, and editing parity on 2000-line files", () => {
    const text = makeLines(2000, "row");
    const targetToken = "const row_1500 = 1500;";
    const targetOffset = text.indexOf("row_1500");
    expect(targetOffset).toBeGreaterThan(0);

    const onChange = vi.fn();
    const onCursor = vi.fn();
    const ref = createRef<CodeEditorHandle>();

    const { container, rerender } = render(
      <CodeEditor
        ref={ref}
        text={text}
        grammar={null}
        label="Edit parity.ts"
        readOnly={false}
        matches={[{ start: targetOffset, end: targetOffset + "row_1500".length }]}
        current={0}
        onChange={onChange}
        onCursor={onCursor}
      />,
    );

    const textarea = screen.getByRole("textbox", { name: "Edit parity.ts" }) as HTMLTextAreaElement;
    Object.defineProperty(textarea, "clientHeight", { configurable: true, value: 380 });
    Object.defineProperty(textarea, "clientWidth", { configurable: true, value: 600 });
    act(() => {
      window.dispatchEvent(new Event("resize"));
    });

    // Jump to line 1500 via imperative handle.select()
    act(() => {
      ref.current?.select(targetOffset, targetOffset + "row_1500".length);
    });
    expect(textarea.scrollTop).toBeGreaterThan(0);

    const mountedTextAfterJump = container.querySelector(".ed-hl")!.textContent ?? "";
    expect(mountedTextAfterJump).toContain(targetToken);
    expect(mountedTextAfterJump).not.toContain("const row_1 = 1;");
    expect(container.querySelector('.ed-hl [data-mark="current"]')).toHaveTextContent("row_1500");
    expect(container.querySelectorAll(".ed-hl > span > span").length).toBeLessThan(200);
    expect(onCursor).toHaveBeenCalledWith(expect.objectContaining({ line: 1500 }), targetOffset);

    // Scroll to the end of the file
    act(() => {
      textarea.scrollTop = 1990 * 19;
      fireEvent.scroll(textarea);
    });
    const mountedAtBottom = container.querySelector(".ed-hl")!.textContent ?? "";
    expect(mountedAtBottom).toContain("const row_2000 = 2000;");
    expect(container.querySelectorAll(".ed-hl > span > span").length).toBeLessThan(200);

    // Editing updates text cleanly while keeping the DOM window bounded
    const updated = `${text}\nconst row_2001 = 2001;`;
    fireEvent.change(textarea, { target: { value: updated, selectionStart: updated.length } });
    expect(onChange).toHaveBeenCalledWith(updated);

    rerender(
      <CodeEditor
        ref={ref}
        text={updated}
        grammar={null}
        label="Edit parity.ts"
        readOnly={false}
        onChange={onChange}
        onCursor={onCursor}
      />,
    );
    expect(textarea).toHaveAttribute("data-lines", "2001");
    expect(container.querySelectorAll(".ed-hl > span > span").length).toBeLessThan(200);
  });
});
