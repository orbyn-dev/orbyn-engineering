// @vitest-environment node
import { describe, expect, it } from "vitest";
import { markdownText, parseBlocks, parseInline } from "./markdown";
import { decodeHtmlEntities } from "./markdownHtml";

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

  it("interrupts a paragraph without a blank line when a pipe table follows", () => {
    const blocks = parse(
      "**What failed**\n| Attempt | Engine | Result | Timing |\n|---|---|---|---|\n| Docs task | opencode / deepseek | `cancelled`, 0 attempts | 10s |",
    );
    expect(blocks).toEqual([
      { type: "paragraph", text: "**What failed**" },
      {
        type: "table",
        head: ["Attempt", "Engine", "Result", "Timing"],
        rows: [["Docs task", "opencode / deepseek", "`cancelled`, 0 attempts", "10s"]],
        aligns: [null, null, null, null],
      },
    ]);
  });

  it("does not parse a multi-cell pipe line followed by --- as a table", () => {
    expect(parse("a | b\n---")).toEqual([
      { type: "paragraph", text: "a | b" },
      { type: "rule" },
    ]);
  });

  it("parses a full Dependabot PR body with nested HTML blocks", () => {
    const dependabot = [
      "Bumps [taiki-e/install-action](https://github.com/taiki-e/install-action) from 2.89.0 to 2.90.13.",
      "<details>",
      "<summary>Release notes</summary>",
      '<p><em>Sourced from <a href="https://github.com/taiki-e/install-action/releases">taiki-e/install-action\'s releases</a>.</em></p>',
      "<blockquote>",
      "<h2>2.90.13</h2>",
      "<ul>",
      "<li><p>Update <code>wasm-tools@latest</code> to 1.246.1.</p></li>",
      "</ul>",
      "</blockquote>",
      "</details>",
    ].join("\n");
    const blocks = parse(dependabot);
    expect(blocks).toHaveLength(2);
    expect(blocks[0]).toEqual({
      type: "paragraph",
      text: "Bumps [taiki-e/install-action](https://github.com/taiki-e/install-action) from 2.89.0 to 2.90.13.",
    });
    expect(blocks[1]).toMatchObject({
      type: "details",
      summary: "Release notes",
      blocks: [
        {
          type: "paragraph",
          text: '<em>Sourced from <a href="https://github.com/taiki-e/install-action/releases">taiki-e/install-action\'s releases</a>.</em>',
        },
        {
          type: "quote",
          blocks: [
            { type: "heading", level: 2, text: "2.90.13" },
            {
              type: "list",
              ordered: false,
              start: 1,
              tasks: [null],
              items: [[{ type: "paragraph", text: "Update <code>wasm-tools@latest</code> to 1.246.1." }]],
            },
          ],
        },
      ],
    });
  });

  it("handles nested details, details open, comments, and consecutive same-line blocks", () => {
    const source = [
      "<!-- leading comment -->",
      "<details open>",
      "<summary>Outer</summary>",
      "<details>",
      "<summary>Inner</summary>",
      "<p>One</p><p>Two</p>",
      "</details>",
      "</details>",
      "<!-- unclosed comment",
      "stays literal",
    ].join("\n");
    const blocks = parse(source);
    expect(blocks).toEqual([
      {
        type: "details",
        summary: "Outer",
        open: true,
        blocks: [
          {
            type: "details",
            summary: "Inner",
            blocks: [
              { type: "paragraph", text: "One" },
              { type: "paragraph", text: "Two" },
            ],
          },
        ],
      },
      { type: "paragraph", text: "<!-- unclosed comment\nstays literal" },
    ]);
  });

  it("parses HTML headings, rules, ordered lists with start, pre/code, and HTML tables", () => {
    const source = [
      "<h1>H1</h1><h6>H6</h6>",
      "<hr />",
      '<ol start="3"><li>First</li><li>Second<ul><li>Sub</li></ul></li></ol>',
      "<pre><code>const x = 1 &lt; 2;\n  const y = 3;</code></pre>",
      '<table><thead><tr><th align="center">Name</th><th>Qty</th></tr></thead><tbody><tr><td>a</td><td>42</td></tr></tbody></table>',
      "<table><tr><td>x</td><td>y</td></tr></table>",
    ].join("\n");
    const blocks = parse(source);
    expect(blocks).toEqual([
      { type: "heading", level: 1, text: "H1" },
      { type: "heading", level: 4, text: "H6" },
      { type: "rule" },
      {
        type: "list",
        ordered: true,
        start: 3,
        tasks: [null, null],
        items: [
          [{ type: "paragraph", text: "First" }],
          [
            { type: "paragraph", text: "Second" },
            { type: "list", ordered: false, start: 1, tasks: [null], items: [[{ type: "paragraph", text: "Sub" }]] },
          ],
        ],
      },
      { type: "code", lang: "", text: "const x = 1 < 2;\n  const y = 3;" },
      { type: "table", head: ["Name", "Qty"], rows: [["a", "42"]], aligns: ["center", "right"] },
      { type: "table", head: [], rows: [["x", "y"]], aligns: [null, null] },
    ]);
  });

  it("parses allowlisted inline HTML tags and leaves disallowed tags or unclosed inline tags literal", () => {
    expect(parseInline("<del>old</del> H<sub>2</sub>O x<sup>2</sup> <kbd>Esc</kbd> a<br />b")).toEqual([
      { type: "del", children: [{ type: "text", text: "old" }] },
      { type: "text", text: " H" },
      { type: "sub", children: [{ type: "text", text: "2" }] },
      { type: "text", text: "O x" },
      { type: "sup", children: [{ type: "text", text: "2" }] },
      { type: "text", text: " " },
      { type: "kbd", children: [{ type: "text", text: "Esc" }] },
      { type: "text", text: " a" },
      { type: "break" },
      { type: "text", text: "b" },
    ]);
    expect(parseInline("<strong>unclosed *em*")).toEqual([
      { type: "text", text: "<strong>unclosed " },
      { type: "em", children: [{ type: "text", text: "em" }] },
    ]);
    expect(parseInline("<script>x</script> <b>y</b>")).toEqual([
      { type: "text", text: "<script>x</script> <b>y</b>" },
    ]);
  });

  it("decodes HTML entities safely without re-parsing or decoding plain Markdown", () => {
    expect(decodeHtmlEntities("&amp;&lt;&gt;&quot;&#39;&apos;&#65;&#x42;&#0;&#xD800;&#9999999;")).toBe(
      "&<>\"''AB&#0;&#xD800;&#9999999;",
    );
    expect(parseInline("&lt;script&gt;alert(1)&lt;/script&gt;", true)).toEqual([
      { type: "text", text: "<script>alert(1)</script>" },
    ]);
    expect(parseInline("`&amp;` &amp;", true)).toEqual([
      { type: "code", text: "&amp;" },
      { type: "text", text: " &" },
    ]);
    expect(parseInline("plain &amp; text", false)).toEqual([{ type: "text", text: "plain &amp; text" }]);
  });

  it("caps HTML nesting depth at 32", () => {
    const deep = "<blockquote>".repeat(40) + "leaf" + "</blockquote>".repeat(40);
    const blocks = parse(deep);
    let cur = blocks[0];
    let depth = 0;
    while (cur && cur.type === "quote") {
      depth += 1;
      cur = cur.blocks[0];
    }
    expect(depth).toBe(32);

    const deepInline = "<em>".repeat(33) + "x" + "</em>".repeat(33);
    let nodes = parseInline(deepInline);
    let inlineDepth = 0;
    while (nodes[0]?.type === "em") {
      inlineDepth += 1;
      nodes = nodes[0].children;
    }
    expect(inlineDepth).toBe(32);
    expect(nodes).toEqual([{ type: "text", text: "<em>x</em>" }]);
  });

  it("handles unwrapCellParagraphs edge cases, table aligns, ol start=0, unclosed li, and container entities", () => {
    expect(parse("<table><tr><td><p>a</p><pre>b</pre></td><td><p>a</p><p unclosed</td></tr></table>")).toEqual([
      { type: "table", head: [], rows: [["a<br /><pre>b</pre>", "a<br /><p unclosed"]], aligns: [null, null] },
    ]);
    expect(parse("<table><tr><td><p>One</p><p>Two</p></td></tr></table>")).toEqual([
      { type: "table", head: [], rows: [["One<br />Two"]], aligns: [null] },
    ]);
    expect(parse('<table><tr><th align="center">A</th><th align="right">B</th></tr><tr><td>x</td><td>y</td></tr></table>')).toEqual([
      { type: "table", head: ["A", "B"], rows: [["x", "y"]], aligns: ["center", "right"] },
    ]);
    expect(parse("<ol start=\"0\"><li>z</li></ol>")).toEqual([
      { type: "list", ordered: true, start: 1, tasks: [null], items: [[{ type: "paragraph", text: "z" }]] },
    ]);
    expect(parse("<ul><li>a<li>b</ul>")).toEqual([
      {
        type: "list",
        ordered: false,
        start: 1,
        tasks: [null, null],
        items: [[{ type: "paragraph", text: "a" }], [{ type: "paragraph", text: "b" }]],
      },
    ]);
    expect(markdownText("<blockquote>A &amp; B <!-- hidden --></blockquote>").trim()).toBe("A & B");
    expect(markdownText("<details><summary>S</summary>A &amp; B</details>")).toBe("S\nA & B");
  });

  it("prevents nested links in parseInline while flattening invalid outer links", () => {
    expect(parseInline('<a href="https://a.example"><a href="https://b.example">in</a></a>')).toEqual([
      { type: "link", href: "https://a.example/", children: [{ type: "text", text: "in" }], fallback: '<a href="https://b.example">in</a>', htmlOnly: true },
    ]);
    expect(parseInline('<a href="https://a.example">[m](https://b.example)</a>')).toEqual([
      { type: "link", href: "https://a.example/", children: [{ type: "text", text: "m" }], fallback: "[m](https://b.example)", htmlOnly: true },
    ]);
    expect(parseInline('<a href="https://a.example">https://b.example</a>')).toEqual([
      { type: "link", href: "https://a.example/", children: [{ type: "text", text: "https://b.example" }], fallback: "https://b.example", htmlOnly: true },
    ]);
    expect(parseInline('<a href="javascript:alert(1)">[m](https://b.example)</a>')).toEqual([
      { type: "link", href: "https://b.example", children: [{ type: "text", text: "m" }], fallback: "[m](https://b.example)" },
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

  it("extracts visible text from Dependabot HTML and no-blank-line tables", () => {
    const dependabot = [
      "Bumps [taiki-e/install-action](https://github.com/taiki-e/install-action) from 2.89.0 to 2.90.13.",
      "<details>",
      "<summary>Release notes</summary>",
      '<p><em>Sourced from <a href="https://github.com/taiki-e/install-action/releases">taiki-e/install-action\'s releases</a>.</em></p>',
      "<blockquote>",
      "<h2>2.90.13</h2>",
      "<ul>",
      "<li><p>Update <code>wasm-tools@latest</code> to 1.246.1.</p></li>",
      "</ul>",
      "</blockquote>",
      "</details>",
    ].join("\n");
    expect(markdownText(dependabot)).toBe(
      [
        "Bumps taiki-e/install-action from 2.89.0 to 2.90.13.",
        "Release notes",
        "Sourced from taiki-e/install-action's releases.",
        "2.90.13",
        "Update wasm-tools@latest to 1.246.1.",
      ].join("\n"),
    );

    const table = "**What failed**\n| Attempt | Engine | Result |\n|---|---|---|\n| Docs | opencode | `cancelled` |";
    expect(markdownText(table)).toBe("What failed\nAttempt\nEngine\nResult\nDocs\nopencode\ncancelled");
  });
});
