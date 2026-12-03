import { describe, expect, it } from "vitest";
import { markdownText, parseBlocks } from "./markdown";

const parse = (source: string) => parseBlocks(source.split("\n"));

describe("parseBlocks", () => {
  it("reads details with a summary and falls back to a default one", () => {
    expect(parse("<details>\n<summary>More</summary>\n\nbody\n</details>")).toEqual([
      { type: "details", summary: "More", blocks: [{ type: "paragraph", text: "body" }] },
    ]);
    expect(parse("<details>\nplain\n</details>")).toEqual([
      { type: "details", summary: "Details", blocks: [{ type: "paragraph", text: "plain" }] },
    ]);
  });

  it("keeps an unclosed details tag as literal text", () => {
    expect(parse("<details>\nstill open")).toEqual([{ type: "paragraph", text: "<details>\nstill open" }]);
  });

  it("reads one-line and multi-line display maths", () => {
    expect(parse("$$x^2$$")).toEqual([{ type: "math", source: "x^2" }]);
    expect(parse("$$\na+b\n$$")).toEqual([{ type: "math", source: "a+b" }]);
    expect(parse("$$ a\nb $$")).toEqual([{ type: "math", source: "a\nb" }]);
  });

  it("treats an unterminated $$ as a paragraph", () => {
    expect(parse("$$ never ends")).toEqual([{ type: "paragraph", text: "$$ never ends" }]);
  });

  it("reads fenced code with its language and runs an unclosed fence to the end", () => {
    expect(parse("```ts\nlet a = 1;\n```\nafter")).toEqual([
      { type: "code", lang: "ts", text: "let a = 1;" },
      { type: "paragraph", text: "after" },
    ]);
    expect(parse("~~~\nopen\nforever")).toEqual([{ type: "code", lang: "", text: "open\nforever" }]);
  });

  it("only closes a fence with its own marker", () => {
    expect(parse("````\n```\ninner\n````")).toEqual([{ type: "code", lang: "", text: "```\ninner" }]);
  });

  it("caps heading level at 4 and strips closing hashes", () => {
    expect(parse("###### Deep ##")).toEqual([{ type: "heading", level: 4, text: "Deep" }]);
    expect(parse("# One")).toEqual([{ type: "heading", level: 1, text: "One" }]);
  });

  it("reads rules in each marker style", () => {
    expect(parse("---\n***\n_ _ _")).toEqual([{ type: "rule" }, { type: "rule" }, { type: "rule" }]);
  });

  it("nests block quotes and their content", () => {
    expect(parse("> # Title\n> > inner\n> text")).toEqual([
      {
        type: "quote",
        blocks: [
          { type: "heading", level: 1, text: "Title" },
          { type: "quote", blocks: [{ type: "paragraph", text: "inner" }] },
          { type: "paragraph", text: "text" },
        ],
      },
    ]);
  });

  it("reads ordered lists from their start and tasks with their state", () => {
    const [list] = parse("3. a\n4. b");
    expect(list).toMatchObject({ type: "list", ordered: true, start: 3 });
    const [tasks] = parse("- [x] done\n- [ ] todo\n- plain");
    expect(tasks).toMatchObject({
      ordered: false,
      start: 1,
      tasks: [true, false, null],
      items: [
        [{ type: "paragraph", text: "done" }],
        [{ type: "paragraph", text: "todo" }],
        [{ type: "paragraph", text: "plain" }],
      ],
    });
  });

  it("nests an indented list and continues an item after a blank line", () => {
    const [list] = parse("- a\n  - b\n\n  more\n- c");
    expect(list).toMatchObject({ type: "list" });
    if (list?.type !== "list") throw new Error("not a list");
    expect(list.items).toHaveLength(2);
    expect(list.items[0]?.[0]).toEqual({ type: "paragraph", text: "a" });
    expect(list.items[0]?.[1]).toMatchObject({ type: "list", items: [[{ type: "paragraph", text: "b" }]] });
  });

  it("joins an unindented continuation line to its item", () => {
    const [list] = parse("- first\nlazy\n- second");
    expect(list).toMatchObject({ type: "list", items: [[{ text: "first\nlazy" }], [{ text: "second" }]] });
  });

  it("starts a new list when the marker kind changes", () => {
    const blocks = parse("- a\n1. b");
    expect(blocks.map((block) => block.type === "list" && block.ordered)).toEqual([false, true]);
  });

  it("reads tables with explicit and inferred alignment", () => {
    const [table] = parse("| Name | Qty | Note |\n| :--- | ---: | :-: |\n| a | 1 | x |\n| b | 2 | y |");
    expect(table).toEqual({
      type: "table",
      head: ["Name", "Qty", "Note"],
      rows: [["a", "1", "x"], ["b", "2", "y"]],
      aligns: ["left", "right", "center"],
    });
    const [inferred] = parse("a | b\n- | -\nx | 1.5\ny | 20%");
    expect(inferred).toMatchObject({ aligns: [null, "right"] });
  });

  it("stops a table at the first line without a pipe", () => {
    const blocks = parse("a | b\n- | -\n1 | 2\nafter");
    expect(blocks.map((block) => block.type)).toEqual(["table", "paragraph"]);
  });

  it("leaves a pipe line without a divider as a paragraph", () => {
    expect(parse("a | b\nc | d")).toEqual([{ type: "paragraph", text: "a | b\nc | d" }]);
  });

  it("ends a paragraph at a heading, fence, quote, list or rule", () => {
    const blocks = parse("text\n# h\ntext\n```\nc\n```\ntext\n> q\ntext\n- l\n\n---");
    expect(blocks.map((block) => block.type)).toEqual([
      "paragraph", "heading", "paragraph", "code", "paragraph", "quote", "paragraph", "list", "rule",
    ]);
  });

  it("skips blank lines between blocks", () => {
    expect(parse("\n\na\n\n\nb\n")).toEqual([
      { type: "paragraph", text: "a" },
      { type: "paragraph", text: "b" },
    ]);
  });
});

describe("markdownText", () => {
  it("drops formatting markers and keeps the words", () => {
    expect(markdownText("**bold** and *em* and __b2__ and _e2_ and ~~gone~~")).toBe("bold and em and b2 and e2 and gone");
  });

  it("keeps code text, inline maths source and bare links", () => {
    expect(markdownText("run `npm test` for $x+1$ at https://example.com/a.")).toBe(
      "run npm test for $x+1$ at https://example.com/a.",
    );
  });

  it("drops an image and shows a link by its label only when its target is usable", () => {
    expect(markdownText("see ![alt](pic.png) here")).toBe("see  here");
    expect(markdownText("[site](https://example.com)")).toBe("site");
    expect(markdownText("[chat](orbyn://thread/abc-1)")).toBe("chat");
    expect(markdownText("[file](src/a.ts:12)")).toBe("file");
    expect(markdownText("[bad](javascript:alert(1))")).toBe("[bad](javascript:alert(1))");
  });

  it("reads every block kind as the text on screen", () => {
    const source = [
      "# Title",
      "",
      "```",
      "code line",
      "```",
      "",
      "> quoted **text**",
      "",
      "- one",
      "- two",
      "",
      "| H1 | H2 |",
      "| -- | -- |",
      "| *c1* | c2 |",
      "",
      "<details>",
      "<summary>Sum</summary>",
      "inside",
      "</details>",
      "",
      "$$e=mc^2$$",
      "",
      "---",
    ].join("\n");
    expect(markdownText(source)).toBe(
      ["Title", "code line", "quoted text", "one\ntwo", "H1\nH2\nc1\nc2", "Sum\ninside", "$$e=mc^2$$", ""].join("\n"),
    );
  });

  it("splits lines on every newline style", () => {
    expect(markdownText("a\r\n\r\nb\r\rc")).toBe("a\nb\nc");
  });

  it("answers an empty string for empty source", () => {
    expect(markdownText("")).toBe("");
  });
});
