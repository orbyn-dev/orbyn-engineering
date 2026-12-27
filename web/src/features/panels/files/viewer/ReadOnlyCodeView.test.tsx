import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import * as content from "../../../content";
import { COLOUR_CHARS, ReadOnlyCodeView } from "./ReadOnlyCodeView";

afterEach(() => {
  vi.restoreAllMocks();
});

describe("ReadOnlyCodeView", () => {
  it("renders empty files and CRLF text cleanly with zero U+200B, zero textarea, and keyboard tabIndex", () => {
    const { container, rerender } = render(<ReadOnlyCodeView path="empty.txt" text="" />);
    const region = screen.getByRole("region", { name: "Read empty.txt" });
    expect(region).toHaveAttribute("tabindex", "0");
    expect(container.querySelector("textarea")).toBeNull();
    expect(region.textContent).not.toContain("\u200b");

    rerender(<ReadOnlyCodeView path="crlf.txt" text={"first\r\n\r\nthird"} />);
    const updated = screen.getByRole("region", { name: "Read crlf.txt" });
    expect(updated.textContent).not.toContain("\u200b");
    const lineTexts = [...container.querySelectorAll(".fv-txt")].map((el) => el.textContent);
    expect(lineTexts).toEqual(["first\n", "\n", "third"]);
  });

  it("omits dangling trailing chevrons and lone folder icons when onEditInCode is provided", () => {
    const onEditInCode = vi.fn();
    const { container, rerender } = render(
      <ReadOnlyCodeView path="src/auth/login.ts" text={"a\nb"} onEditInCode={onEditInCode} />,
    );
    const crumb = container.querySelector(".ed-crumb")!;
    // Two folder parts ("src", "auth") have exactly ONE chevron between them (no trailing chevron).
    expect(crumb.querySelectorAll(".lucide-chevron-right")).toHaveLength(1);
    expect(crumb.querySelectorAll(".lucide-folder")).toHaveLength(1);

    // Root file with onEditInCode omits the lone folder icon altogether.
    rerender(<ReadOnlyCodeView path="README.md" text="# hi" onEditInCode={onEditInCode} />);
    expect(container.querySelectorAll(".ed-crumb .lucide-folder")).toHaveLength(0);
    expect(container.querySelectorAll(".ed-crumb .lucide-chevron-right")).toHaveLength(0);
  });

  it("hands off clicked line number to Edit in Code and clamps/resets activeLine on text shrink or path change", async () => {
    const user = userEvent.setup();
    const onEditInCode = vi.fn();
    const tenLines = Array.from({ length: 10 }, (_, i) => `line ${i + 1}`).join("\n");
    const { rerender } = render(<ReadOnlyCodeView path="a.ts" text={tenLines} onEditInCode={onEditInCode} />);

    await user.click(screen.getByText("line 8"));
    expect(screen.getByText("Ln 8")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Edit in Code" }));
    expect(onEditInCode).toHaveBeenCalledWith(8, 1);

    // Shrinking the same file clamps activeLine to the new line count.
    rerender(<ReadOnlyCodeView path="a.ts" text={"one\ntwo\nthree"} onEditInCode={onEditInCode} />);
    expect(screen.getByText("Ln 3")).toBeInTheDocument();

    // Switching to another file resets activeLine to 1.
    rerender(<ReadOnlyCodeView path="b.ts" text={tenLines} onEditInCode={onEditInCode} />);
    expect(screen.getByText("Ln 1")).toBeInTheDocument();
  });

  it("skips syntax highlighting for single-line minified files exceeding COLOUR_CHARS", () => {
    const spy = vi.spyOn(content, "highlight");
    const hugeSingleLine = "a".repeat(COLOUR_CHARS + 10);
    render(<ReadOnlyCodeView path="bundle.min.js" text={hugeSingleLine} />);
    expect(spy).not.toHaveBeenCalled();
  });

  it("windows rendered DOM rows for huge multi-thousand-line files", () => {
    const spy = vi.spyOn(content, "highlight");
    const big = Array.from({ length: 2_500 }, (_, i) => `row ${i + 1}`).join("\n");
    const { container } = render(<ReadOnlyCodeView path="huge.log" text={big} />);
    expect(spy).not.toHaveBeenCalled();
    const renderedRows = container.querySelectorAll(".fv-line").length;
    expect(renderedRows).toBeGreaterThan(0);
    expect(renderedRows).toBeLessThan(200);
    expect(screen.getByText(/2500 lines/)).toBeInTheDocument();
  });

  it("moves activeLine with ArrowDown, ArrowUp, Home, and End on .fv-code, notifies onLineSelect, and scrolls into view", async () => {
    const user = userEvent.setup();
    const onLineSelect = vi.fn();
    const scrollIntoView = vi.fn();
    Object.defineProperty(HTMLElement.prototype, "scrollIntoView", { value: scrollIntoView, configurable: true, writable: true });
    render(<ReadOnlyCodeView path="nav.ts" text={"a\nb\nc\nd"} onLineSelect={onLineSelect} />);

    const region = screen.getByRole("region", { name: "Read nav.ts" });
    region.focus();
    await user.keyboard("{ArrowDown}");
    expect(screen.getByText("Ln 2")).toBeInTheDocument();
    expect(onLineSelect).toHaveBeenLastCalledWith(2);

    await user.keyboard("{End}");
    expect(screen.getByText("Ln 4")).toBeInTheDocument();
    expect(onLineSelect).toHaveBeenLastCalledWith(4);

    await user.keyboard("{ArrowUp}");
    expect(screen.getByText("Ln 3")).toBeInTheDocument();
    expect(onLineSelect).toHaveBeenLastCalledWith(3);

    await user.keyboard("{Home}");
    expect(screen.getByText("Ln 1")).toBeInTheDocument();
    expect(onLineSelect).toHaveBeenLastCalledWith(1);
    expect(scrollIntoView).toHaveBeenCalled();
  });
});
