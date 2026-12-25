import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { pullNumberOf } from "./pullLink";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { Markdown, safeHref } from "./Markdown";

describe("Markdown", () => {
  it("renders the supported blocks", () => {
    const { container } = render(
      <Markdown text={"## Title\n\nSome **bold** and `code`.\n\n- one\n- two\n\n1. first\n\n```rust\nlet a = 1;\n```\n\n> quote\n\n| A | B |\n| - | - |\n| 1 | 2 |"} />,
    );
    expect(screen.getByRole("heading", { name: "Title" })).toBeInTheDocument();
    expect(container.querySelector("strong")?.textContent).toBe("bold");
    expect(container.querySelector("ul")?.children).toHaveLength(2);
    expect(container.querySelector("ol")).toBeInTheDocument();
    expect(container.querySelector("pre code")?.textContent).toBe("let a = 1;");
    expect(container.querySelector("blockquote")?.textContent).toBe("quote");
    expect(container.querySelector("td")?.textContent).toBe("1");
  });

  it("keeps raw HTML as literal text", () => {
    const { container } = render(
      <Markdown text={'<script>alert(1)</script> <img src=x onerror="alert(1)"> **<b>x</b>**'} />,
    );
    expect(container.querySelector("script")).toBeNull();
    expect(container.querySelector("img")).toBeNull();
    expect(container.querySelector("b")).toBeNull();
    expect(container.textContent).toContain("<script>alert(1)</script>");
  });

  it("does not link unsafe schemes", () => {
    const { container } = render(
      <Markdown text={"[a](javascript:alert(1)) [b](data:text/html,x) [c](https://example.com)"} />,
    );
    const links = [...container.querySelectorAll("a")];
    expect(links).toHaveLength(1);
    expect(links[0]).toHaveAttribute("href", "https://example.com/");
    expect(links[0]).toHaveAttribute("rel", "noreferrer noopener");
  });

  it("rejects schemes hidden by whitespace or control characters", () => {
    expect(safeHref("java\tscript:alert(1)")).toBeNull();
    expect(safeHref("javascript:alert(1)")).toBeNull();
    expect(safeHref("vbscript:x")).toBeNull();
    expect(safeHref("/relative")).toBeNull();
  });

  it("renders an unterminated fence while streaming", () => {
    const { container } = render(<Markdown text={"```\nlet a"} />);
    expect(container.querySelector("pre code")?.textContent).toBe("let a");
  });

  it("nests lists", () => {
    const { container } = render(<Markdown text={"- a\n  - b\n- c"} />);
    expect(container.querySelectorAll("ul ul li")).toHaveLength(1);
    expect(container.querySelectorAll(":scope > div > ul > li")).toHaveLength(2);
  });

  it("blocks XSS vectors in disallowed tags, attributes, schemes, and decoded entities", () => {
    const xss = [
      '<script>alert(1)</script> <img src=x onerror="alert(1)"> <iframe src="javascript:alert(1)"></iframe>',
      "<style>body{display:none}</style> <svg onload=\"alert(1)\"></svg> <form><input /></form>",
      '<a href="javascript:alert(1)">js1</a> <a href="JaVaScRiPt:alert(1)">js2</a>',
      '<a href="javascript&#58;alert(1)">e1</a> <a href="java&#x09;script:alert(1)">e2</a> <a href="vbscript:x">vb</a>',
      '<a href="data:text/html,x">data</a> <a href="mailto:a@b.com">mail</a>',
      '<a/href="javascript:alert(1)">slash</a> </a onclick="alert(1)"> <a href="javascript:alert(1)" href="https://good.example">dup</a>',
      '<a href="https://example.com" onclick="alert(1)" style="color:red">safe</a>',
      '<details onclick="alert(1)"><summary onmouseover="alert(1)">S</summary><p style="color:red">B</p></details>',
      "<p>&lt;script&gt;alert(1)&lt;/script&gt;</p>",
    ].join("\n\n");
    const { container } = render(<Markdown text={xss} />);
    expect(container.querySelector("script, img, iframe, style, svg:not(.chev), form, input")).toBeNull();
    expect(container.querySelector("svg[onload]")).toBeNull();
    expect(container.querySelectorAll("svg.chev")).toHaveLength(1);
    const links = [...container.querySelectorAll("a")];
    expect(links).toHaveLength(1);
    expect(links[0]).toHaveAttribute("href", "https://example.com/");
    expect(links[0]).not.toHaveAttribute("onclick");
    expect(links[0]).not.toHaveAttribute("style");
    const details = container.querySelector(".md-details");
    expect(details).not.toBeNull();
    expect(details).not.toHaveAttribute("onclick");
    expect(details?.querySelector("button")).not.toHaveAttribute("onmouseover");
    expect(container.textContent).toContain("js1 js2");
    expect(container.textContent).toContain("e1 e2 vb");
    expect(container.textContent).toContain("data mail");
    expect(container.textContent).toContain("dup");
    expect(container.textContent).toContain("<script>alert(1)</script>");
    expect(container.querySelector("[onclick]")).toBeNull();
  });

  it("never produces nested anchor tags across HTML and Markdown link combinations", () => {
    const source = [
      '<a href="https://a.example"><a href="https://b.example">in</a></a>',
      '<a href="https://a.example">[m](https://b.example)</a>',
      "[m](https://a.example <a href=\"https://b.example\">h</a>)",
      '<a href="https://a.example">https://b.example</a>',
      '<a href="javascript:alert(1)">[m](https://b.example)</a>',
    ].join("\n\n");
    const { container } = render(<Markdown text={source} />);
    expect(container.querySelector("a a")).toBeNull();
    const hrefs = [...container.querySelectorAll("a")].map((a) => a.getAttribute("href"));
    expect(hrefs).toEqual([
      "https://a.example/",
      "https://a.example/",
      "https://a.example/",
      "https://b.example/",
      "https://a.example/",
      "https://b.example/",
    ]);
  });

  it("renders a Dependabot PR body with collapsible release notes and nested HTML", () => {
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
    const { container } = render(<Markdown text={dependabot} />);
    const toggle = screen.getByRole("button", { name: "Release notes" });
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    fireEvent.click(toggle);
    expect(toggle).toHaveAttribute("aria-expanded", "true");
    const releasesLink = screen.getByRole("link", { name: "taiki-e/install-action's releases" });
    expect(releasesLink).toHaveAttribute("href", "https://github.com/taiki-e/install-action/releases");
    expect(releasesLink).toHaveAttribute("rel", "noreferrer noopener");
    expect(releasesLink).toHaveAttribute("target", "_blank");
    expect(container.querySelector("em")).toBeInTheDocument();
    expect(container.querySelector("blockquote")).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "2.90.13" })).toBeInTheDocument();
    expect(container.querySelector("ul li p code")?.textContent).toBe("wasm-tools@latest");
    for (const raw of ["<details>", "<summary>", "<ul>", "<li>", "<p>"]) {
      expect(container.textContent).not.toContain(raw);
    }
  });

  it("renders a GFM pipe table immediately following a paragraph without a blank line", () => {
    const source = [
      "**What failed**",
      "| Attempt | Engine | Result | Timing |",
      "|---|---|---|---|",
      "| Docs task | opencode / deepseek | `cancelled`, 0 attempts | 10s |",
    ].join("\n");
    const { container } = render(<Markdown text={source} />);
    expect(container.querySelector("strong")?.textContent).toBe("What failed");
    expect(container.querySelectorAll("table thead th")).toHaveLength(4);
    expect(container.querySelectorAll("table tbody tr")).toHaveLength(1);
    expect(container.querySelector("table tbody td code")?.textContent).toBe("cancelled");
  });

  it("renders headerless HTML tables, open details, ordered list start, pre/code, and inline HTML elements", () => {
    const source = [
      "<details open><summary>Open</summary><p><del>old</del> <kbd>Ctrl</kbd> x<sup>2</sup> H<sub>2</sub>O<br />next</p></details>",
      '<ol start="3"><li>Third</li></ol>',
      "<pre><code>let x = 1;</code></pre>",
      "<table><tr><td>c1</td><td>c2</td></tr></table>",
    ].join("\n");
    const { container } = render(<Markdown text={source} />);
    expect(screen.getByRole("button", { name: "Open" })).toHaveAttribute("aria-expanded", "true");
    expect(container.querySelector("del")?.textContent).toBe("old");
    expect(container.querySelector("kbd")?.textContent).toBe("Ctrl");
    expect(container.querySelector("sup")?.textContent).toBe("2");
    expect(container.querySelector("sub")?.textContent).toBe("2");
    expect(container.querySelector("ol")).toHaveAttribute("start", "3");
    expect(container.querySelector("pre code")?.textContent).toBe("let x = 1;");
    expect(container.querySelector("table thead")).toBeNull();
    expect(container.querySelectorAll("table tbody td")).toHaveLength(2);
  });

  it("renders container entities, ol start=0 fallback, table aligns, and copies stripped plain text for HTML tables", () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
    const source = [
      "<blockquote>A &amp; B <!-- hidden --></blockquote>",
      "<details open><summary>S</summary>A &amp; B</details>",
      '<ol start="0"><li>z</li></ol>',
      '<table><thead><tr><th align="center"><em>Col</em> &amp; 1</th><th align="right">N</th></tr></thead><tbody><tr><td><p>One</p><p>Two</p></td><td>42</td></tr></tbody></table>',
    ].join("\n");
    const { container } = render(<Markdown text={source} />);
    expect(container.querySelector("blockquote")?.textContent).toBe("A & B ");
    expect(container.querySelector(".md-details p")?.textContent).toBe("A & B");
    expect(container.querySelector("ol")).not.toHaveAttribute("start");
    const headers = [...container.querySelectorAll("table thead th")];
    expect(headers[0]).toHaveStyle({ textAlign: "center" });
    expect(headers[1]).toHaveStyle({ textAlign: "right" });
    fireEvent.click(screen.getByRole("button", { name: "Copy table" }));
    expect(writeText).toHaveBeenCalledWith("Col & 1\tN\nOne\nTwo\t42");
  });
});

describe("pull request links", () => {
  it("reads the number from a host's address and nothing else", () => {
    expect(pullNumberOf("https://github.com/o/r/pull/42")).toBe(42);
    expect(pullNumberOf("https://github.com/o/r/pull/42/files#x")).toBe(42);
    expect(pullNumberOf("https://example.com/docs")).toBeNull();
  });
});

it("renders task list items as read-only checkboxes and not as literal brackets", () => {
  const { container } = render(<Markdown text={"- [ ] write it\n- [x] test it\n- [X] ship it\n- plain\n\n1. [ ] numbered"} />);
  const boxes = [...container.querySelectorAll<HTMLInputElement>("li.md-task > input[type=checkbox]")];
  expect(boxes.map((box) => box.checked)).toEqual([false, true, true, false]);
  expect(boxes.every((box) => box.disabled)).toBe(true);
  expect(boxes[0]?.getAttribute("aria-labelledby")).toBe(boxes[0]?.closest("li")?.id);
  expect(container.textContent).not.toMatch(/\[[ xX]\] (write|test|ship)/);
  expect(container).toHaveTextContent("write it");
  expect(container.querySelectorAll("li:not(.md-task)")).toHaveLength(1);
  expect(container.querySelector("ol li.md-task")).toHaveTextContent("numbered");
});

function cssRuleBlock(css: string, selector: string): string {
  const clean = css.replace(/\/\*[\s\S]*?\*\//g, "");
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&").replace(/,\s*/g, ",\\s*");
  const match = clean.match(new RegExp(`(?:^|\\n)\\s*${escaped}\\s*\\{([^}]*)\\}`));
  return match?.[1] ?? "";
}

describe("Markdown table CSS contract", () => {
  it("prevents narrow table headers from wrapping mid-word while keeping table cells and inline code bounded", () => {
    const richCss = readFileSync(resolve(import.meta.dirname, "../../../styles/rich-content.css"), "utf8");
    const threadCss = readFileSync(resolve(import.meta.dirname, "../../thread/styles/thread-markdown.css"), "utf8");

    const wrapRule = cssRuleBlock(richCss, ".md-table-wrap");
    expect(wrapRule).toMatch(/\bmin-width:\s*0\b/);
    expect(wrapRule).toMatch(/\bmax-width:\s*100%/);

    const tableWrapRule = cssRuleBlock(threadCss, ".md-table");
    expect(tableWrapRule).toMatch(/\bmax-width:\s*100%/);
    expect(tableWrapRule).toMatch(/\boverflow-x:\s*auto\b/);

    const thRule = cssRuleBlock(threadCss, ".md th");
    expect(thRule).toMatch(/\bwhite-space:\s*nowrap\b/);
    expect(thRule).toMatch(/\bword-break:\s*normal\b/);
    expect(thRule).toMatch(/\boverflow-wrap:\s*normal\b/);

    const cellRule = cssRuleBlock(threadCss, ".md th, .md td");
    expect(cellRule).toMatch(/\bvertical-align:\s*top\b/);
    expect(cellRule).toMatch(/\bword-break:\s*normal\b/);
    expect(cellRule).toMatch(/\boverflow-wrap:\s*break-word\b/);
    expect(cellRule).not.toMatch(/\b(anywhere|break-all)\b/);

    const tableCodeRule = cssRuleBlock(threadCss, ".md table :not(pre) > code");
    expect(tableCodeRule).toMatch(/\bword-break:\s*normal\b/);
    expect(tableCodeRule).toMatch(/\boverflow-wrap:\s*break-word\b/);
  });
});

describe("Markdown streaming incremental parse and throttle", () => {
  it("preserves completed block DOM nodes while streaming trailing tokens, throttles bursts, and flushes synchronously on completion", () => {
    vi.useFakeTimers();
    try {
      const tailPrefix = `${"word ".repeat(105)}Second`;
      const initial = `First completed paragraph.\n\n${tailPrefix}`;
      const { container, rerender } = render(<Markdown text={initial} streaming />);
      const firstParagraph = container.querySelector("p");
      expect(firstParagraph?.textContent).toBe("First completed paragraph.");
      expect(container.querySelectorAll("p")[1]?.textContent).toBe(tailPrefix);

      rerender(<Markdown text={`${initial} token-1`} streaming />);
      rerender(<Markdown text={`${initial} token-1 token-2`} streaming />);
      expect(container.querySelectorAll("p")[1]?.textContent).toBe(tailPrefix);

      act(() => { vi.advanceTimersByTime(60); });
      expect(container.querySelectorAll("p")[1]?.textContent).toBe(`${tailPrefix} token-1 token-2`);
      expect(container.querySelector("p")).toBe(firstParagraph);

      const finalText = `${initial} token-1 token-2 final.`;
      rerender(<Markdown text={finalText} streaming={false} />);
      expect(container.querySelectorAll("p")[1]?.textContent).toBe(`${tailPrefix} token-1 token-2 final.`);
      expect(container.querySelector("p")).toBe(firstParagraph);
      expect(container.innerHTML).toBe(render(<Markdown text={finalText} />).container.innerHTML);
    } finally { vi.useRealTimers(); }
  });

  it("never flashes backwards or remounts earlier blocks when streaming crosses 512 chars", () => {
    const start = "First completed paragraph.\n\nHi";
    const { container, rerender } = render(<Markdown text={start} streaming />);
    const firstParagraph = container.querySelector("p");
    const startLen = container.textContent?.length ?? 0;
    const medium = `${start} ${"word ".repeat(30)}`;
    rerender(<Markdown text={medium} streaming />);
    const mediumLen = container.textContent?.length ?? 0;
    expect(mediumLen).toBeGreaterThan(startLen);
    const pastThreshold = `${medium}${"tail ".repeat(110)}`;
    rerender(<Markdown text={pastThreshold} streaming />);
    expect(container.textContent?.length).toBeGreaterThan(mediumLen);
    expect(container.querySelector("p")).toBe(firstParagraph);
  });
});
