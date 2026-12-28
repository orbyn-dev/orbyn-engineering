// @vitest-environment node
import { Terminal, type ILink } from "@xterm/xterm";
import { describe, expect, it, vi } from "vitest";
import { findFileLinks, findLinks, findTerminalLinks, linkProvider } from "./terminalLinks";

describe("findLinks", () => {
  it("finds each address and leaves the sentence's punctuation out", () => {
    expect(findLinks("Local: http://localhost:5173/, then https://a.test/b?c=1.")).toEqual([
      { url: "http://localhost:5173/", start: 7, end: 29 },
      { url: "https://a.test/b?c=1", start: 36, end: 56 },
    ]);
  });

  it("ignores text with no address", () => {
    expect(findLinks("build finished in 3s")).toEqual([]);
  });
});

describe("findFileLinks", () => {
  it("finds relative, explicit relative, absolute and Windows paths", () => {
    const line = "src/app.ts ./index.html ../up.ts /Users/me/repo/a.css C:\\repo\\src\\b.ts";
    expect(findFileLinks(line).map(({ path, line: at, column }) => [path, at, column])).toEqual([
      ["src/app.ts", null, null],
      ["./index.html", null, null],
      ["../up.ts", null, null],
      ["/Users/me/repo/a.css", null, null],
      ["C:\\repo\\src\\b.ts", null, null],
    ]);
  });

  it("keeps quoted Windows paths whole without linking the quotes or adjacent text", () => {
    const path = "D:\\Team Tools\\O'Brien\\read me.ts";
    const text = `"${path}:12:5" '${path.replace("'", "''")}' src/next.ts`;
    const second = text.indexOf("D:", 2);
    expect(findFileLinks(text)).toEqual([
      { path, line: 12, column: 5, start: 1, end: text.indexOf('"', 1) },
      { path, line: null, column: null, start: second, end: text.lastIndexOf("'") },
      { path: "src/next.ts", line: null, column: null, start: text.indexOf("src/"), end: text.length },
    ]);
  });

  it("keeps a line and column suffix off the path", () => {
    expect(findFileLinks("src/app.ts:12:5 and src/b.ts:7.").map(({ path, line, column }) => [path, line, column])).toEqual([
      ["src/app.ts", 12, 5],
      ["src/b.ts", 7, null],
    ]);
  });

  it("parses #L start-end and :start-end line ranges", () => {
    expect(
      findFileLinks("check src/app.ts#L10-L20 and src/b.ts:4-8").map(({ path, line, endLine, column }) => [
        path,
        line,
        endLine ?? null,
        column,
      ]),
    ).toEqual([
      ["src/app.ts", 10, 20, null],
      ["src/b.ts", 4, 8, null],
    ]);
  });

  it("keeps offsets on the path and leaves the sentence's punctuation out", () => {
    expect(findFileLinks("See (src/app.ts:12), then done.")).toEqual([
      { path: "src/app.ts", line: 12, column: null, start: 5, end: 18 },
    ]);
  });

  it("ignores bare words, hosts and folders", () => {
    expect(findFileLinks("build finished in 3s; see README.md at localhost:5173 and src/")).toEqual([]);
  });

  it("does not take a path out of an address", () => {
    expect(findFileLinks("open http://localhost:5173/src/app.ts now")).toEqual([]);
  });
});

describe("findTerminalLinks", () => {
  it("returns addresses and files left to right without overlap", () => {
    expect(findTerminalLinks("open http://localhost:5173/x and src/app.ts")).toEqual([
      { kind: "url", url: "http://localhost:5173/x", start: 5, end: 28 },
      { kind: "file", path: "src/app.ts", line: null, column: null, start: 33, end: 43 },
    ]);
  });
});

describe("linkProvider", () => {
  async function output(text: string, cols = 8) {
    const terminal = new Terminal({ cols, rows: 10 });
    await new Promise<void>((resolve) => terminal.write(text, resolve));
    const activate = vi.fn();
    const provider = linkProvider(terminal, activate);
    const links = (row: number) => {
      let result: ILink[] = [];
      provider.provideLinks(row, (found) => { result = found ?? []; });
      return result;
    };
    return { links, activate, terminal };
  }

  it("opens the same complete path from either row with cell-correct coordinates", async () => {
    const { links, activate, terminal } = await output("界 e\u0301 /a/b:3:2");
    for (const row of [1, 2]) {
      const [link] = links(row);
      if (!link) throw new Error("Expected a wrapped file link");
      expect(link.range).toEqual({ start: { x: 6, y: 1 }, end: { x: 5, y: 2 } });
      link.activate({} as MouseEvent, link.text);
      expect(activate).toHaveBeenLastCalledWith(expect.objectContaining({ path: "/a/b", line: 3, column: 2 }));
    }
    terminal.dispose();
  });

  it("activates a wrapped PowerShell path with the literal apostrophe and source location", async () => {
    const { links, activate, terminal } = await output("'C:\\A B\\O''Brien.ts:7'");
    for (const row of [1, 2, 3]) {
      const found = links(row);
      expect(found).toHaveLength(1);
      const link = found[0]!;
      expect(link.range).toEqual({ start: { x: 2, y: 1 }, end: { x: 5, y: 3 } });
      link.activate({} as MouseEvent, link.text);
      expect(activate).toHaveBeenLastCalledWith(expect.objectContaining({ path: "C:\\A B\\O'Brien.ts", line: 7 }));
    }
    terminal.dispose();
  });

  it("keeps URL continuations separate from files and respects hard breaks and spaces", async () => {
    const { links, terminal } = await output("https://a.co/b\r\n./a.txt ./b.txt");
    expect(links(2).map((link) => link.text)).toEqual(["https://a.co/b"]);
    expect(links(3).map((link) => link.text)).toEqual(["./a.txt"]);
    expect(links(4).map((link) => link.text)).toEqual(["./b.txt"]);
    terminal.dispose();
  });

  it("skips wrap padding and covers both columns of a wide final character", async () => {
    const { links, terminal } = await output("/123456界");
    expect(links(2)[0]).toMatchObject({
      text: "/123456界",
      range: { start: { x: 1, y: 1 }, end: { x: 2, y: 2 } },
    });
    terminal.dispose();
  });

  it("never offers fragments from oversized logical lines", async () => {
    const { links, terminal } = await output("/foo/bar".repeat(600));
    expect(links(1)).toEqual([]);
    expect(links(600)).toEqual([]);
    terminal.dispose();
  });
});
