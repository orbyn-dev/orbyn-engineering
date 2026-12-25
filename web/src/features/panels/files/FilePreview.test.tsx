import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, vi } from "vitest";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { FilePreview, parseDelimited, previewKind } from "../../../product/filePreview/FilePreview";
import { Markdown, Mermaid } from "../../content";

const renderMarkdown = (text: string, repoId?: string) => <Markdown text={text} {...(repoId === undefined ? {} : { repoId })} />;
const renderMermaid = (code: string) => <Mermaid code={code} />;

it.each([
  ["notes.md", "markdown"],
  ["NOTES.MDX", "markdown"],
  ["guide.markdown", "markdown"],
  ["table.csv", "delimited"],
  ["values.TSV", "delimited"],
  ["diagram.mmd", "mermaid"],
  ["flow.MERMAID", "mermaid"],
  ["page.html", "html"],
  ["page.htm", "html"],
  ["analysis.ipynb", "notebook"],
] as const)("names %s a %s preview", (path, kind) => {
  expect(previewKind(path)).toBe(kind);
});

it.each(["notes.txt", "README", "diagram.mmd.bak", "notebook.ipynb.txt", "page.xhtml"])(
  "leaves %s without a preview kind",
  (path) => {
    expect(previewKind(path)).toBeNull();
    expect(previewKind(`/repo/a/b/${path}`)).toBeNull();
  },
);

it("parses comma fields with quotes, doubled quotes and a newline inside a quote", () => {
  expect(parseDelimited("name,note\r\n\"Doe, Jane\",\"said \"\"hi\"\"\r\nnext line\"\r\nBob,")).toEqual([
    ["name", "note"],
    ["Doe, Jane", 'said "hi"\r\nnext line'],
    ["Bob", ""],
  ]);
});

it("uses tabs when the header has more tabs than commas, and keeps a quote inside an unquoted field", () => {
  expect(parseDelimited("a,b\tc\td\n1,2\t3\t4")).toEqual([
    ["a,b", "c", "d"],
    ["1,2", "3", "4"],
  ]);
  expect(parseDelimited('a"b,c')).toEqual([['a"b', "c"]]);
});

it("drops a final empty row and returns no rows for empty text", () => {
  expect(parseDelimited("a,b\n1,2\n")).toEqual([
    ["a", "b"],
    ["1", "2"],
  ]);
  expect(parseDelimited("")).toEqual([]);
});

it("draws a delimited file as a table with a header and fills cells the row does not name", () => {
  render(<FilePreview kind="delimited" text={"name,note\nDoe,Hello\nBob"} />);
  expect(screen.getAllByRole("columnheader").map((cell) => cell.textContent)).toEqual(["name", "note"]);
  expect(screen.getAllByRole("cell").map((cell) => cell.textContent)).toEqual(["Doe", "Hello", "Bob", ""]);
  expect(screen.getAllByRole("row")).toHaveLength(3);
  expect(screen.getByRole("table")).toBeVisible();
  expect(screen.getByRole("table").closest(".file-table")).toHaveAttribute("tabindex", "0");
});

it("says a delimited file is empty instead of drawing a web of nothing", () => {
  render(<FilePreview kind="delimited" text="" />);
  expect(screen.getByText("This file is empty.")).toBeVisible();
});

it("stops a delimited file at two thousand rows and says so", () => {
  const text = ["n", ...Array.from({ length: 2_001 }, (_, at) => String(at))].join("\n");
  render(<FilePreview kind="delimited" text={text} />);
  expect(screen.getByText("Showing the first 2000 rows.")).toBeVisible();
  expect(screen.getAllByRole("row")).toHaveLength(2_001);
});

it("draws Markdown and gives a relative file link the repository the preview was opened for", async () => {
  const user = userEvent.setup();
  window.location.hash = "#/threads/t";
  useWorkspace.setState({ threads: { t: { id: "t", cwd: "/repo" } as never } });
  const first = render(<FilePreview kind="markdown" text={"# Plan\n\nSee [open](src/a.ts:3)."} repoId="planner" renderMarkdown={renderMarkdown} />);
  expect(screen.getByRole("heading", { name: "Plan" })).toBeVisible();
  await user.click(screen.getByRole("button", { name: "open" }));
  expect(useUi.getState().fileReveal).toMatchObject({ path: "src/a.ts", line: 3, threadId: "t", cwd: "/repo", repoId: "planner" });

  first.unmount();
  render(<FilePreview kind="markdown" text="Plain text" renderMarkdown={renderMarkdown} />);
  expect(screen.getByText("Plain text")).toBeVisible();
});

it("draws Mermaid source until the diagram has settled", () => {
  vi.useFakeTimers();
  try {
    const { container } = render(<FilePreview kind="mermaid" text="graph TD; A-->B" renderMermaid={renderMermaid} />);
    expect(container.querySelector(".md-diagram")).toBeNull();
    expect(screen.getByText("graph TD; A-->B")).toBeVisible();
    expect(screen.getByText("mermaid")).toBeVisible();
  } finally {
    vi.useRealTimers();
  }
});

it("draws HTML in a scriptless iframe", () => {
  render(<FilePreview kind="html" text="<h1>checkout page</h1>" />);
  const frame = screen.getByTitle("HTML preview");
  expect(frame.tagName).toBe("IFRAME");
  expect(frame).toHaveAttribute("sandbox");
  expect(frame).toHaveAttribute("srcdoc", "<h1>checkout page</h1>");
});

it("draws Markdown and code notebook cells with their outputs, joining array sources", () => {
  const notebook = JSON.stringify({
    cells: [
      { cell_type: "markdown", source: ["# Note", "book"] },
      { cell_type: "code", source: ["print('hi')", "\n"], outputs: [{ text: ["h", "i"] }, { text: "" }, {}] },
      { source: "no kind" },
      { cell_type: "code" },
    ],
  });
  const { container } = render(<FilePreview kind="notebook" text={notebook} repoId="planner" renderMarkdown={renderMarkdown} />);
  expect(screen.getByRole("heading", { name: "Notebook" })).toBeVisible();
  expect(screen.getByText(/print\('hi'\)/)).toBeVisible();
  expect(container.querySelectorAll("pre.tool-output")).toHaveLength(1);
  expect(container.querySelector("pre.tool-output")).toHaveTextContent("hi");
  expect(screen.getByText("no kind")).toBeVisible();
});

it("says a notebook can't be read when its JSON or cells are missing", () => {
  const first = render(<FilePreview kind="notebook" text="not json" />);
  expect(screen.getByText("This notebook can't be read.")).toBeVisible();
  first.unmount();
  render(<FilePreview kind="notebook" text="{}" />);
  expect(screen.getByText("This notebook can't be read.")).toBeVisible();
});

it("draws an empty notebook as an empty notebook, not as an unreadable one", () => {
  const { container } = render(<FilePreview kind="notebook" text={JSON.stringify({ cells: [] })} />);
  expect(container.querySelector(".file-notebook")).toBeEmptyDOMElement();
  expect(screen.queryByText("This notebook can't be read.")).toBeNull();
});

it.each([
  JSON.stringify({ cells: {} }),
  JSON.stringify({ cells: "bad" }),
  JSON.stringify({ cells: 1 }),
  JSON.stringify({ cells: [null] }),
  "null",
])("shows an unreadable notebook message instead of crashing for malformed notebook JSON: %s", (text) => {
  render(<FilePreview kind="notebook" text={text} />);
  expect(screen.getByText("This notebook can't be read.")).toBeVisible();
});
