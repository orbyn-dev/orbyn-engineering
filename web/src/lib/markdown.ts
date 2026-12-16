import { fileLinkTarget, safeHref, threadLinkId } from "./links";
import {
  isHtmlBlockStart,
  parseHtmlBlockAt,
  parseInline as parseInlineHtml,
  type Align,
  type Block,
  type HtmlBlockResult,
  type InlineNode,
} from "./markdownHtml";

export type { Block, InlineNode };

const FENCE = /^ {0,3}(```+|~~~+)\s*([\w+-]*)/;
const HEADING = /^ {0,3}(#{1,6})\s+(.*?)\s*#*\s*$/;
const RULE = /^ {0,3}([-*_])(\s*\1){2,}\s*$/;
const LIST_ITEM = /^(\s*)([-*+]|\d{1,9}[.)])\s+(.*)$/;
/** A GFM task list item's box at the start of its first line. */
const TASK_BOX = /^\[([ xX])\]\s+/;
const QUOTE = /^ {0,3}>\s?(.*)$/;
const TABLE_DIVIDER = /^\s*\|?\s*:?-{1,}:?\s*(\|\s*:?-{1,}:?\s*)*\|?\s*$/;

const tableCells = (line: string) =>
  line
    .trim()
    .replace(/^\|/, "")
    .replace(/\|$/, "")
    .split("|")
    .map((cell) => cell.trim());

const columnAligns = (divider: string): Align[] =>
  tableCells(divider).map((cell) => {
    const left = cell.startsWith(":");
    const right = cell.endsWith(":");
    return left && right ? "center" : right ? "right" : left ? "left" : null;
  });

const NUMERIC = /^[-+]?[\d,.]+%?$/;

/** A column with no stated alignment reads as numbers when all its cells do. */
const resolveAligns = (aligns: Align[], rows: string[][]): Align[] =>
  aligns.map((align, column) => {
    if (align) return align;
    const cells = rows.map((row) => row[column]?.trim() ?? "").filter(Boolean);
    return cells.length > 0 && cells.every((cell) => NUMERIC.test(cell)) ? "right" : null;
  });

const isTableStart = (lines: string[], at: number): boolean => {
  const line = lines[at] ?? "";
  const next = lines[at + 1] ?? "";
  return line.includes("|") && TABLE_DIVIDER.test(next) && (next.includes("|") || tableCells(line).length === 1);
};

export function parseBlocks(
  lines: string[],
  depth = 0,
  onBoundary?: (nextLine: number, count: number) => void,
): Block[] {
  const blocks: Block[] = [];
  const htmlCache = new Map<number, HtmlBlockResult | null>();
  const getHtmlBlock = (index: number): HtmlBlockResult | null => {
    if (!isHtmlBlockStart(lines[index] ?? "")) return null;
    if (htmlCache.has(index)) return htmlCache.get(index) ?? null;
    const parsed = parseHtmlBlockAt(lines, index, parseBlocks, resolveAligns, depth);
    htmlCache.set(index, parsed);
    return parsed;
  };

  let at = 0;
  while (at < lines.length) {
    const line = lines[at] ?? "";
    if (line.trim() === "") {
      // A trailing blank alone cannot commit a list: indentation on the
      // following line may continue it. Only the outer parser reports breaks.
      if (onBoundary && lines[at + 1]?.trim()) onBoundary(at + 1, blocks.length);
      at += 1;
      continue;
    }

    const html = getHtmlBlock(at);
    if (html) {
      blocks.push(...html.blocks);
      at = html.nextAt;
      continue;
    }

    if (line.trim().startsWith("$$")) {
      const opening = line.trim().slice(2);
      if (opening.endsWith("$$") && opening.length > 2) {
        blocks.push({ type: "math", source: opening.slice(0, -2) });
        at += 1;
        continue;
      }
      const end = lines.findIndex((entry, index) => index > at && entry.trim().endsWith("$$"));
      if (end !== -1) {
        const body = [opening, ...lines.slice(at + 1, end), (lines[end] ?? "").trim().slice(0, -2)];
        blocks.push({ type: "math", source: body.join("\n").trim() });
        at = end + 1;
        continue;
      }
    }

    const fence = FENCE.exec(line);
    if (fence) {
      const marker = fence[1] ?? "```";
      const body: string[] = [];
      at += 1;
      while (at < lines.length && !(lines[at] ?? "").trimStart().startsWith(marker)) {
        body.push(lines[at] ?? "");
        at += 1;
      }
      at += 1;
      blocks.push({ type: "code", lang: fence[2] ?? "", text: body.join("\n") });
      continue;
    }

    const heading = HEADING.exec(line);
    if (heading) {
      const level = Math.min((heading[1] ?? "#").length, 4) as 1 | 2 | 3 | 4;
      blocks.push({ type: "heading", level, text: heading[2] ?? "" });
      at += 1;
      continue;
    }

    if (RULE.test(line)) {
      blocks.push({ type: "rule" });
      at += 1;
      continue;
    }

    if (QUOTE.test(line)) {
      const body: string[] = [];
      while (at < lines.length) {
        const match = QUOTE.exec(lines[at] ?? "");
        if (!match) break;
        body.push(match[1] ?? "");
        at += 1;
      }
      blocks.push({ type: "quote", blocks: parseBlocks(body, depth) });
      continue;
    }

    const item = LIST_ITEM.exec(line);
    if (item) {
      const indent = (item[1] ?? "").length;
      const marker = item[2] ?? "-";
      const ordered = /\d/.test(marker);
      const items: Block[][] = [];
      const tasks: (boolean | null)[] = [];
      while (at < lines.length) {
        const current = LIST_ITEM.exec(lines[at] ?? "");
        if (!current || (current[1] ?? "").length !== indent || /\d/.test(current[2] ?? "") !== ordered) break;
        const first = current[3] ?? "";
        const box = TASK_BOX.exec(first);
        tasks.push(box ? box[1] !== " " : null);
        const body = [box ? first.slice(box[0].length) : first];
        at += 1;
        while (at < lines.length) {
          const next = lines[at] ?? "";
          if (next.trim() === "") {
            const after = lines[at + 1] ?? "";
            if (/^\s+\S/.test(after) && after.search(/\S/) > indent) {
              body.push("");
              at += 1;
              continue;
            }
            break;
          }
          const nested = LIST_ITEM.exec(next);
          if (nested && (nested[1] ?? "").length <= indent) break;
          if (!nested && !/^\s/.test(next)) {
            body.push(next);
            at += 1;
            continue;
          }
          body.push(next.slice(Math.min(indent + 2, next.search(/\S/))));
          at += 1;
        }
        items.push(parseBlocks(body, depth));
      }
      blocks.push({ type: "list", ordered, start: ordered ? Number.parseInt(marker, 10) : 1, items, tasks });
      continue;
    }

    if (isTableStart(lines, at)) {
      const head = tableCells(line);
      const aligns = columnAligns(lines[at + 1] ?? "");
      const rows: string[][] = [];
      at += 2;
      while (at < lines.length && (lines[at] ?? "").includes("|") && (lines[at] ?? "").trim() !== "") {
        rows.push(tableCells(lines[at] ?? ""));
        at += 1;
      }
      blocks.push({ type: "table", head, rows, aligns: resolveAligns(aligns, rows) });
      continue;
    }

    const body: string[] = [];
    while (at < lines.length) {
      const next = lines[at] ?? "";
      const interrupted =
        next.trim() === "" ||
        FENCE.test(next) ||
        HEADING.test(next) ||
        RULE.test(next) ||
        QUOTE.test(next) ||
        LIST_ITEM.test(next) ||
        (body.length > 0 && (isTableStart(lines, at) || getHtmlBlock(at) !== null));
      if (interrupted && body.length > 0) break;
      body.push(next);
      at += 1;
    }
    blocks.push({ type: "paragraph", text: body.join("\n") });
  }
  return blocks;
}

export const INLINE =
  /!\[([^\]\n]*)\]\(([^()\s]+)\)|(?<![\\$\w])\$(?![\s$])([^$\n]+?)(?<!\s)\$(?![\d$])|(`+)([\s\S]*?[^`])\4(?!`)|\*\*([\s\S]+?)\*\*|__([\s\S]+?)__|\*([^\s*](?:[\s\S]*?[^\s*])?)\*|(?<![\w])_([^\s_](?:[\s\S]*?[^\s_])?)_(?![\w])|~~([\s\S]+?)~~|\[([^\]\n]+)\]\(([^()\s]*(?:\([^()\s]*\)[^()\s]*)*)\)|(https?:\/\/[^\s<>()]+[^\s<>().,;:!?'"])/g;

export function parseInline(text: string, decodeEntities = false): InlineNode[] {
  return parseInlineHtml(text, INLINE, decodeEntities);
}

function nodesToText(nodes: InlineNode[]): string {
  let out = "";
  for (const node of nodes) {
    switch (node.type) {
      case "text":
      case "code":
        out += node.text;
        break;
      case "break":
        out += "\n";
        break;
      case "math":
        out += `$${node.source}$`;
        break;
      case "image":
        break;
      case "strong":
      case "em":
      case "del":
      case "sup":
      case "sub":
      case "kbd":
        out += nodesToText(node.children);
        break;
      case "link":
        if (node.htmlOnly || threadLinkId(node.href) || safeHref(node.href) || fileLinkTarget(node.href)) {
          out += nodesToText(node.children);
        } else {
          out += node.fallback;
        }
        break;
    }
  }
  return out;
}

/** Text of an inline run as the renderer shows it: link targets, code fences and markers are gone. */
export function inlineText(text: string, fromHtml = false): string {
  return nodesToText(parseInline(text, fromHtml));
}

function blockText(block: Block): string {
  switch (block.type) {
    case "heading":
    case "paragraph":
      return inlineText(block.text, Boolean(block.fromHtml));
    case "code":
      return block.text;
    case "quote":
      return block.blocks.map(blockText).join("\n");
    case "list":
      return block.items.map((item) => item.map(blockText).join("\n")).join("\n");
    case "table": {
      const fromHtml = Boolean(block.fromHtml);
      return [...block.head, ...block.rows.flat()].map((cell) => inlineText(cell, fromHtml)).join("\n");
    }
    case "details":
      return [inlineText(block.summary, Boolean(block.fromHtml)), ...block.blocks.map(blockText)].join("\n");
    case "math":
      return `$$${block.source}$$`;
    case "rule":
      return "";
  }
}

/**
 * What the renderer puts on screen for this source, as plain text, for searching rows that are
 * not mounted. Formatting markers and link targets are dropped. Maths is read as the source
 * (the default); with maths rendering on, the rendered formula text is not matched.
 */
export function markdownText(text: string): string {
  return parseBlocks(text.split(/\r\n|\n|\r/)).map(blockText).join("\n");
}
