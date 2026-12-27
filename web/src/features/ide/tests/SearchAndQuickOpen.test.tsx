import { StrictMode } from "react";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { FileContent } from "../../../api/types";
import type { ExplorerWorktree } from "../../../generated/ExplorerWorktree";
import { Workbench } from "../Workbench";
import { pruneProjectSessions, sessionFor } from "../session/codeSession";
import { SearchTool } from "../tools/CodeTools";
import { FilePicker } from "../tools/FilePicker";
import { fuzzyMatch, parseQuickOpenQuery } from "../tools/search/fuzzyMatch";
import {
  buildSearchRegex,
  extractSearchAnchors,
  MAX_REGEX_LINE_CHARS,
  processAndGroupHits,
  replaceInFullFileText,
} from "../tools/search/searchUtils";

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

vi.mock("../api", () => ({ checkoutApi: () => mocks, codeRoots: vi.fn() }));
vi.mock("../../../lib/useLayout", () => ({ useLayoutWidth: () => "wide" }));
vi.mock("../tools/useFileHandoff", () => ({
  useFileHandoff: () => ({ target: undefined, running: false, attach: vi.fn(), outside: vi.fn() }),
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
  threads: [],
};

const makeFile = (path: string, content: string, overrides: Partial<FileContent> = {}): FileContent => ({
  path, content, revision: "r1", read_only: false,
  size: content.length, max_bytes: 1024 * 1024, binary: false, truncated: false,
  ...overrides,
});

const rects = Object.getOwnPropertyDescriptor(Range.prototype, "getClientRects");
let seq = 0;

beforeEach(() => {
  if (!rects) Object.defineProperty(Range.prototype, "getClientRects", { configurable: true, value: () => [] });
  vi.resetAllMocks();
  mocks.tree.mockResolvedValue({ entries: [] });
  mocks.read.mockImplementation(async (path: string) => makeFile(path, "alpha\nbeta\ngamma\n"));
  mocks.save.mockImplementation(async ({ path, content }) => makeFile(path, content, { revision: "r2" }));
  mocks.search.mockResolvedValue({ hits: [], truncated: false });
  mocks.diff.mockResolvedValue([]);
  mocks.openOutside.mockResolvedValue(undefined);
});

afterEach(() => {
  cleanup();
  pruneProjectSessions(new Set());
  if (!rects) Reflect.deleteProperty(Range.prototype, "getClientRects");
});

describe("Search craft: focus/select, toggles, globs, grouping, exact jump, and full-file Replace / Replace All", () => {
  it("auto-focuses and selects the Search input on Cmd/Ctrl+Shift+F and jumps to exact line and column", async () => {
    const session = sessionFor({ projectId: `srch-${++seq}`, worktreeId: "wt-main", revision: "rev" });
    mocks.read.mockResolvedValue(makeFile("src/app.ts", "const first = 1;\nconst target = 42;\n"));
    mocks.search.mockResolvedValue({
      hits: [{ path: "src/app.ts", line: 2, text: "const target = 42;" }],
      truncated: false,
    });
    session.store.setState({ query: "target" });

    render(<Workbench session={session} row={worktree} git={false} refreshed={0} refreshCheckout={vi.fn()} />);
    await act(async () => {});

    // Trigger Ctrl+Shift+F (or Cmd+Shift+F) -> Search opens with query focused and selected
    fireEvent.keyDown(window, { key: "f", ctrlKey: true, shiftKey: true });
    const findInput = (await screen.findByLabelText("Find in files")) as HTMLInputElement;
    await waitFor(() => expect(findInput).toHaveFocus());
    expect(findInput.selectionStart).toBe(0);
    expect(findInput.selectionEnd).toBe("target".length);

    // Wait for grouped result and click the match row -> opens at exact line 2, col 7 ("target" starts at col 7) and focuses editor!
    const matchBtn = await screen.findByTitle("src/app.ts:2:7");
    fireEvent.click(matchBtn);
    const textbox = await screen.findByRole("textbox", { name: "src/app.ts" });
    await waitFor(() => expect(textbox).toHaveFocus());
    expect(screen.getByRole("button", { name: "Ln 2, Col 7" })).toBeVisible();
  });

  it("keeps editor focus and exact line/column jump when opening a SearchPanel match under React StrictMode", async () => {
    const session = sessionFor({ projectId: `srch-strict-${++seq}`, worktreeId: "wt-main", revision: "rev" });
    mocks.read.mockResolvedValue(makeFile("src/strict.ts", "const first = 1;\nconst target = 42;\n"));
    mocks.search.mockResolvedValue({
      hits: [{ path: "src/strict.ts", line: 2, text: "const target = 42;" }],
      truncated: false,
    });
    session.store.setState({ tool: "Search", query: "target" });

    render(
      <StrictMode>
        <Workbench session={session} row={worktree} git={false} refreshed={0} refreshCheckout={vi.fn()} />
      </StrictMode>,
    );

    const matchBtn = await screen.findByTitle("src/strict.ts:2:7");
    fireEvent.click(matchBtn);
    const textbox = await screen.findByRole("textbox", { name: "src/strict.ts" });
    await waitFor(() => expect(textbox).toHaveFocus());
    expect(screen.getByRole("button", { name: "Ln 2, Col 7" })).toBeVisible();
  });

  it("filters by case sensitivity, whole word, regex, and include/exclude globs with collapsible grouped counts", async () => {
    const session = sessionFor({ projectId: `srch-${++seq}`, worktreeId: "wt-main", revision: "rev" });
    mocks.search.mockResolvedValue({
      hits: [
        { path: "src/alpha.ts", line: 1, text: "const Foo = foo + foobar;" },
        { path: "src/alpha.ts", line: 4, text: "const foo = 1;" },
        { path: "dist/alpha.ts", line: 2, text: "const foo = 2;" },
      ],
      truncated: false,
    });

    const { container } = render(<SearchTool session={session} locked={false} reveal={vi.fn()} />);
    fireEvent.change(screen.getByLabelText("Find in files"), { target: { value: "foo" } });

    await screen.findByTitle("src/alpha.ts");
    expect(screen.getByTitle("dist/alpha.ts")).toBeVisible();
    expect(container.querySelectorAll("mark.code-search-hl").length).toBeGreaterThan(0);

    // Exclude dist/**
    fireEvent.click(screen.getByRole("button", { name: "Toggle file filters" }));
    fireEvent.change(screen.getByLabelText("Files to exclude"), { target: { value: "dist/**" } });
    expect(screen.queryByTitle("dist/alpha.ts")).toBeNull();
    expect(screen.getByTitle("src/alpha.ts")).toBeVisible();

    // Collapse src/alpha.ts group hides its hits
    fireEvent.click(screen.getByTitle("src/alpha.ts"));
    expect(screen.queryByTitle(/^src\/alpha\.ts:1:/)).toBeNull();
    fireEvent.click(screen.getByTitle("src/alpha.ts"));
    expect(screen.getByTitle(/^src\/alpha\.ts:1:/)).toBeVisible();

    // Whole word + Match case filters out Foo and foobar
    fireEvent.click(screen.getByRole("button", { name: "Match case" }));
    fireEvent.click(screen.getByRole("button", { name: "Match whole word" }));
    // On line 1 "const Foo = foo + foobar;", whole-word lowercase "foo" starts at col 13!
    expect(screen.getByTitle("src/alpha.ts:1:13")).toBeVisible();
  });

  it("performs safe full-file Replace and Replace All on lines longer than 512 chars while preserving CRLF", async () => {
    const session = sessionFor({ projectId: `srch-${++seq}`, worktreeId: "wt-main", revision: "rev" });
    const longLine = "prefix ".repeat(90) + "needle" + " suffix";
    expect(longLine.length).toBeGreaterThan(512);
    const fullContent = `${longLine}\r\nsecond needle\r\n`;
    mocks.read.mockImplementation(async (path: string) => makeFile(path, fullContent));
    mocks.search.mockResolvedValue({
      hits: [
        { path: "wide.ts", line: 1, text: longLine.slice(0, 512) },
        { path: "wide.ts", line: 2, text: "second needle" },
      ],
      truncated: false,
    });

    render(<SearchTool session={session} locked={false} reveal={vi.fn()} />);
    fireEvent.change(screen.getByLabelText("Find in files"), { target: { value: "needle" } });
    await screen.findByTitle("wide.ts");
    expect(screen.queryByRole("button", { name: /^Preview/ })).toBeNull();
    fireEvent.change(screen.getByLabelText("Replace with"), { target: { value: "FOUND" } });
    expect(screen.getByRole("button", { name: "Preview replacement in wide.ts line 1" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Preview replacement in wide.ts line 2" })).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "Replace all" }));
    const dialog = await screen.findByRole("dialog", { name: "Replace all matches?" });
    expect(dialog).toBeVisible();
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Replace all" }));
    });

    await waitFor(() => expect(mocks.save).toHaveBeenCalledTimes(1));
    const saved = mocks.save.mock.calls[0]![0] as { path: string; content: string; base_revision: string };
    expect(saved.path).toBe("wide.ts");
    expect(saved.content).toBe(`${"prefix ".repeat(90)}FOUND suffix\r\nsecond FOUND\r\n`);
  });

  it("extracts regex literal anchors safely across brace quantifiers and escape payloads, guards ReDoS, and counts >64 replacements", () => {
    expect(extractSearchAnchors("a{2,5}", true)).toEqual([]);
    expect(extractSearchAnchors("a{2,5}foo", true)).toEqual(["foo"]);
    expect(extractSearchAnchors("\\x41", true)).toEqual([]);
    expect(extractSearchAnchors("\\u0041", true)).toEqual([]);
    expect(extractSearchAnchors("\\u{1F600}", true)).toEqual([]);
    expect(extractSearchAnchors("\\p{Letter}", true)).toEqual([]);
    expect(extractSearchAnchors("\\P{ASCII}", true)).toEqual([]);
    expect(extractSearchAnchors("\\k<grp>", true)).toEqual([]);
    expect(extractSearchAnchors("\\cM", true)).toEqual([]);
    expect(extractSearchAnchors("\\x41hello", true)).toEqual(["hello"]);

    for (const bad of ["(a+)+", "(.+)*", "(\\w+)+", "(a{2,})+"]) {
      const built = buildSearchRegex(bad, { matchCase: false, wholeWord: false, useRegex: true });
      expect(built.regex).toBeNull();
      expect(built.error).toBe("Pattern has nested quantifiers that may be slow.");
    }

    const hugeLine = "a".repeat(MAX_REGEX_LINE_CHARS + 50) + "needle";
    const grouped = processAndGroupHits(
      [{ path: "min.js", line: 1, text: hugeLine }],
      "needle",
      { matchCase: false, wholeWord: false, useRegex: true, include: "", exclude: "" },
    );
    expect(grouped.skippedLongLines).toBe(true);
    expect(grouped.groups).toHaveLength(0);

    // Count all actual replacements on a single line (>64 display highlight cap)
    const many = "x ".repeat(80);
    const { regex } = buildSearchRegex("x", { matchCase: false, wholeWord: false, useRegex: false });
    const replaced = replaceInFullFileText(many, regex!, "y", false);
    expect(replaced.count).toBe(80);
    expect(replaced.text).toBe("y ".repeat(80));
  });
});

describe("Quick Open (FilePicker): immediate workspace files, fuzzy scoring, and path:line:col jump", () => {
  it("parses path:line and path:line:col and ranks fuzzy subsequence matches", () => {
    expect(parseQuickOpenQuery("src/app.ts:42:9")).toEqual({ fileQuery: "src/app.ts", line: 42, column: 9 });
    expect(parseQuickOpenQuery("src/app.ts:7")).toEqual({ fileQuery: "src/app.ts", line: 7, column: 1 });
    expect(parseQuickOpenQuery(":12")).toEqual({ fileQuery: "", line: 12, column: 1 });

    const exact = fuzzyMatch("wb", "src/features/ide/Workbench.tsx");
    const loose = fuzzyMatch("wb", "web/src/styles/base.css");
    expect(exact).not.toBeNull();
    expect(loose).not.toBeNull();
    expect(exact!.score).toBeGreaterThan(loose!.score);
  });

  it("populates workspace files immediately on open, highlights fuzzy matches, and jumps via path:line:col into focused editor", async () => {
    const session = sessionFor({ projectId: `qp-${++seq}`, worktreeId: "wt-main", revision: "rev" });
    mocks.tree.mockImplementation(async (folder: string) => ({
      entries: folder === ""
        ? [
          { path: "src", name: "src", kind: "directory", change: null },
          { path: "README.md", name: "README.md", kind: "file", change: null },
        ]
        : [{ path: "src/Workbench.tsx", name: "Workbench.tsx", kind: "file", change: null }],
    }));

    const onSelectFile = vi.fn();
    const close = vi.fn();
    const { container } = render(
      <FilePicker session={session} close={close} reveal={vi.fn()} onSelectFile={onSelectFile} />,
    );

    // Workspace files appear immediately even when no tabs are open yet!
    expect(await screen.findByRole("option", { name: "README.md" })).toBeVisible();
    expect(await screen.findByRole("option", { name: "Workbench.tsx src" })).toBeVisible();

    // Fuzzy query with :line:col suffix highlights matched characters and passes jump coordinates
    const input = screen.getByRole("combobox", { name: "Quick open" });
    fireEvent.change(input, { target: { value: "wb:15:4" } });
    const option = await screen.findByRole("option", { name: "Workbench.tsx src :15:4" });
    expect(option).not.toHaveAttribute("aria-label");
    expect(container.querySelector("mark.code-fuzzy-hl")).not.toBeNull();

    fireEvent.click(option);
    expect(close).toHaveBeenCalledTimes(1);
    expect(onSelectFile).toHaveBeenCalledWith("src/Workbench.tsx", { line: 15, column: 4 });
  });

  it("focuses the editor at path:line:col after Quick Open closes instead of returning focus to the opener button", async () => {
    const session = sessionFor({ projectId: `qp-focus-${++seq}`, worktreeId: "wt-main", revision: "rev" });
    mocks.tree.mockResolvedValue({
      entries: [{ path: "notes.ts", name: "notes.ts", kind: "file", change: null }],
    });
    mocks.read.mockResolvedValue(makeFile("notes.ts", "const a = 1;\nconst b = 2;\n"));

    render(<Workbench session={session} row={worktree} git={false} refreshed={0} refreshCheckout={vi.fn()} />);
    const opener = screen.getAllByRole("button", { name: "Quick open" })[0]!;
    opener.focus();
    fireEvent.click(opener);

    const input = await screen.findByRole("combobox", { name: "Quick open" });
    fireEvent.change(input, { target: { value: "notes.ts:2:7" } });
    const option = await screen.findByRole("option", { name: /notes\.ts/ });
    fireEvent.click(option);

    const editorBox = await screen.findByRole("textbox", { name: "notes.ts" });
    await waitFor(() => expect(editorBox).toHaveFocus());
    expect(screen.getByRole("button", { name: "Ln 2, Col 7" })).toBeVisible();
  });

  it("renders Quick Open with basename/dir split, keycap footer, and backdrop click dismissal", async () => {
    const session = sessionFor({ projectId: `qp-palette-${++seq}`, worktreeId: "wt-main", revision: "rev" });
    mocks.tree.mockImplementation(async (folder: string) => ({
      entries: folder === ""
        ? [{ path: "src", name: "src", kind: "directory", change: null }]
        : [{ path: "src/Workbench.tsx", name: "Workbench.tsx", kind: "file", change: null }],
    }));
    const close = vi.fn();
    const { container } = render(
      <FilePicker session={session} close={close} reveal={vi.fn()} />,
    );

    const dialog = screen.getByRole("dialog", { name: "Quick open" });
    expect(dialog).toHaveClass("code-picker");
    expect(within(dialog).getByText("Navigate")).toBeVisible();
    expect(within(dialog).getByText("Open")).toBeVisible();
    expect(within(dialog).getByText("Close")).toBeVisible();

    const opt = await screen.findByRole("option", { name: "Workbench.tsx src" });
    expect(opt).not.toHaveAttribute("aria-label");
    expect(opt.querySelector(".code-picker-name")?.textContent).toBe("Workbench.tsx");
    expect(opt.querySelector(".code-picker-dir")?.textContent).toBe("src");
    expect(container.querySelector(".code-picker-list")).not.toBeNull();

    // Clicking the backdrop (target === dialog element) dismisses Quick Open even though it contains a search input.
    fireEvent.click(dialog);
    expect(close).toHaveBeenCalledTimes(1);
  });
});
