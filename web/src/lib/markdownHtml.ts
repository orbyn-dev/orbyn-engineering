import { safeHref } from "./links";

export type Align = "left" | "right" | "center" | null;

export type Block =
  | { type: "heading"; level: 1 | 2 | 3 | 4; text: string; fromHtml?: boolean }
  | { type: "paragraph"; text: string; fromHtml?: boolean }
  | { type: "code"; lang: string; text: string }
  | { type: "quote"; blocks: Block[] }
  | { type: "list"; ordered: boolean; start: number; items: Block[][]; tasks: (boolean | null)[] }
  | { type: "table"; head: string[]; rows: string[][]; aligns: Align[]; fromHtml?: boolean }
  | { type: "details"; summary: string; blocks: Block[]; open?: boolean; fromHtml?: boolean }
  | { type: "math"; source: string }
  | { type: "rule" };

export type InlineNode =
  | { type: "text"; text: string }
  | { type: "break" }
  | { type: "code"; text: string }
  | { type: "strong" | "em" | "del" | "sup" | "sub" | "kbd"; children: InlineNode[] }
  | { type: "link"; href: string; children: InlineNode[]; fallback: string; htmlOnly?: boolean }
  | { type: "math"; source: string }
  | { type: "image"; alt: string; src: string; fallback: string };

export interface HtmlBlockResult {
  blocks: Block[];
  nextAt: number;
}

const MAX_HTML_DEPTH = 32;
const TOP_BLOCK_TAGS = new Set(["details", "blockquote", "h1", "h2", "h3", "h4", "h5", "h6", "p", "ul", "ol", "pre", "hr", "table"]);
const INLINE_TAGS = new Set(["a", "em", "strong", "code", "br", "del", "sup", "sub", "kbd"]);
const ALL_ALLOWED_TAGS = new Set([...TOP_BLOCK_TAGS, ...INLINE_TAGS, "summary", "li", "thead", "tbody", "tr", "th", "td"]);
const NAMED_ENTITIES: Record<string, string> = { amp: "&", lt: "<", gt: ">", quot: '"', apos: "'" };

const isWs = (c: number) => c === 32 || c === 9 || c === 10 || c === 13 || c === 12;
const isHorizWs = (c: number) => c === 32 || c === 9;
const isAlpha = (c: number) => (c >= 65 && c <= 90) || (c >= 97 && c <= 122);
const isAlphaNum = (c: number) => isAlpha(c) || (c >= 48 && c <= 57);
const isDigit = (c: number) => c >= 48 && c <= 57;
const isHex = (c: number) => isDigit(c) || (c >= 65 && c <= 70) || (c >= 97 && c <= 102);
const hasEntityRef = (text: string) => text.includes("&");
const needsHtmlInline = (text: string) => text.includes("&") || text.includes("<!--");
const skipWhile = (s: string, pos: number, pred: (c: number) => boolean) => { while (pos < s.length && pred(s.charCodeAt(pos))) pos += 1; return pos; };
const skipWs = (s: string, pos: number) => skipWhile(s, pos, isWs);
const skipHorizSpaces = (s: string, pos: number) => skipWhile(s, pos, isHorizWs);
const skipComment = (s: string, lt: number) => { const end = s.indexOf("-->", lt + 4); return end === -1 ? -1 : end + 3; };

function decodeEntityBody(body: string): string | null {
  if (!body.startsWith("#")) return Object.prototype.hasOwnProperty.call(NAMED_ENTITIES, body) ? (NAMED_ENTITIES[body] ?? null) : null;
  const hex = body[1] === "x" || body[1] === "X";
  const digits = hex ? body.slice(2) : body.slice(1);
  if (digits.length < 1 || digits.length > 7) return null;
  for (let i = 0; i < digits.length; i += 1) {
    if (!(hex ? isHex(digits.charCodeAt(i)) : isDigit(digits.charCodeAt(i)))) return null;
  }
  const cp = Number.parseInt(digits, hex ? 16 : 10);
  return cp > 0 && cp <= 0x10ffff && (cp < 0xd800 || cp > 0xdfff) ? String.fromCodePoint(cp) : null;
}

/** Safe HTML entity decoder: linear-time, filters null (0), surrogates, and out-of-range code points. */
export function decodeHtmlEntities(text: string): string {
  let out = "";
  let pos = 0;
  while (pos < text.length) {
    const amp = text.indexOf("&", pos);
    if (amp === -1) return pos === 0 ? text : out + text.slice(pos);
    const semi = text.indexOf(";", amp + 1);
    const decoded = semi !== -1 && semi - amp <= 12 ? decodeEntityBody(text.slice(amp + 1, semi)) : null;
    if (decoded !== null) { out += text.slice(pos, amp) + decoded; pos = semi + 1; }
    else { out += text.slice(pos, amp + 1); pos = amp + 1; }
  }
  return out;
}

type ScannedTag =
  | { kind: "open"; name: string; attrs: Map<string, string>; selfClosing: boolean; start: number; end: number }
  | { kind: "close"; name: string; start: number; end: number };

function scanTagAt(source: string, start: number): ScannedTag | null {
  if (source[start] !== "<" || start + 2 >= source.length) return null;
  const closing = source[start + 1] === "/";
  let pos = start + (closing ? 2 : 1);
  if (pos >= source.length || !isAlpha(source.charCodeAt(pos))) return null;
  const nameStart = pos;
  pos = skipWhile(source, pos, isAlphaNum);
  const name = source.slice(nameStart, pos).toLowerCase();
  if (!ALL_ALLOWED_TAGS.has(name)) return null;

  if (closing) {
    pos = skipWs(source, pos);
    return source[pos] === ">" ? { kind: "close", name, start, end: pos + 1 } : null;
  }
  if (pos >= source.length) return null;
  const delim = source.charCodeAt(pos);
  if (!isWs(delim) && delim !== 62 && delim !== 47) return null;

  const attrs = new Map<string, string>();
  while ((pos = skipWs(source, pos)) < source.length) {
    const ch = source[pos];
    if (ch === ">") return { kind: "open", name, attrs, selfClosing: false, start, end: pos + 1 };
    if (ch === "/") return source[pos + 1] === ">" ? { kind: "open", name, attrs, selfClosing: true, start, end: pos + 2 } : null;
    const attrStart = pos;
    pos = skipWhile(source, pos, (c) => !isWs(c) && c !== 61 && c !== 62 && c !== 47 && c !== 34 && c !== 39 && c !== 60);
    if (pos === attrStart) return null;
    const attrName = source.slice(attrStart, pos).toLowerCase();
    pos = skipWs(source, pos);
    let attrVal = "";
    if (source[pos] === "=") {
      pos = skipWs(source, pos + 1);
      if (pos >= source.length) return null;
      const quote = source[pos];
      if (quote === '"' || quote === "'") {
        const closeQuote = source.indexOf(quote, pos + 1);
        if (closeQuote === -1) return null;
        attrVal = source.slice(pos + 1, closeQuote);
        pos = closeQuote + 1;
      } else {
        const valStart = pos;
        while (pos < source.length && !isWs(source.charCodeAt(pos)) && source.charCodeAt(pos) !== 62) {
          if (source.charCodeAt(pos) === 60) return null;
          pos += 1;
        }
        if (pos === valStart) return null;
        attrVal = source.slice(valStart, pos);
      }
    }
    if (!attrs.has(attrName)) attrs.set(attrName, attrVal);
  }
  return null;
}

function stripHtmlComments(input: string): string {
  let out = "";
  let pos = 0;
  while (pos < input.length) {
    const start = input.indexOf("<!--", pos);
    if (start === -1) return pos === 0 ? input : out + input.slice(pos);
    const end = skipComment(input, start);
    if (end === -1) return pos === 0 ? input : out + input.slice(pos);
    out += input.slice(pos, start);
    pos = end;
  }
  return out;
}

function normalizeInlineHtml(input: string): string {
  const trimmed = input.trim();
  return !trimmed.includes("\n") && !trimmed.includes("\r") ? trimmed : trimmed.replace(/[ \t]*(?:\r\n|\n|\r)[ \t]*/g, " ");
}

function findCommentEndLines(lines: string[], startLine: number, startCol: number) {
  for (let lineIdx = startLine, col = startCol; lineIdx < lines.length; lineIdx += 1, col = 0) {
    const close = (lines[lineIdx] ?? "").indexOf("-->", col);
    if (close !== -1) return { endLine: lineIdx, endCol: close + 3 };
  }
  return null;
}

function findMatchingCloseLines(lines: string[], startLine: number, openEndCol: number, tagName: string) {
  let depth = 1;
  let lineIdx = startLine;
  let col = openEndCol;
  while (lineIdx < lines.length) {
    const line = lines[lineIdx] ?? "";
    const lt = line.indexOf("<", col);
    if (lt === -1) { lineIdx += 1; col = 0; continue; }
    if (line.startsWith("<!--", lt)) {
      const found = findCommentEndLines(lines, lineIdx, lt + 4);
      if (!found) { col = lt + 4; continue; }
      lineIdx = found.endLine; col = found.endCol; continue;
    }
    const tag = scanTagAt(line, lt);
    if (!tag) { col = lt + 1; continue; }
    if (tag.name === tagName) {
      if (tag.kind === "open" && !tag.selfClosing) depth += 1;
      else if (tag.kind === "close" && --depth === 0) return { endLine: lineIdx, closeStartCol: tag.start, closeEndCol: tag.end };
    }
    col = tag.end;
  }
  return null;
}

const findMatchingCloseString = (source: string, openEnd: number, tagName: string) =>
  findMatchingCloseLines([source], 0, openEnd, tagName);

function sanitizeHref(rawHref: string | undefined): string | null {
  if (rawHref === undefined) return null;
  const safe = safeHref(decodeHtmlEntities(rawHref));
  return safe && /^https?:/i.test(safe) ? safe : null;
}

function parsePositiveStart(raw: string | undefined): number {
  const trimmed = raw?.trim() ?? "";
  if (!/^\d{1,9}$/.test(trimmed)) return 1;
  const n = Number.parseInt(trimmed, 10);
  return n >= 1 ? n : 1;
}

function parseAlignAttr(raw: string | undefined): Align {
  const v = raw?.trim().toLowerCase();
  return v === "left" || v === "center" || v === "right" ? v : null;
}

function unwrapPreCode(rawInner: string): string {
  let text = rawInner;
  const trimmed = rawInner.trim();
  if (trimmed.slice(0, 5).toLowerCase() === "<code") {
    const open = scanTagAt(trimmed, 0);
    const close = open?.kind === "open" && open.name === "code" && !open.selfClosing ? findMatchingCloseString(trimmed, open.end, "code") : null;
    if (open && close && close.closeEndCol === trimmed.length) text = trimmed.slice(open.end, close.closeStartCol);
  }
  text = text.replace(/^(?:\r\n|\n)/, "").replace(/(?:\r\n|\n)$/, "");
  return decodeHtmlEntities(text);
}

function unwrapCellParagraphs(rawCell: string): string {
  const cleaned = stripHtmlComments(rawCell).trim();
  if (!cleaned.includes("<")) return normalizeInlineHtml(cleaned);
  let pos = 0;
  const parts: string[] = [];
  while ((pos = skipWs(cleaned, pos)) < cleaned.length) {
    const tag = cleaned[pos] === "<" ? scanTagAt(cleaned, pos) : null;
    const close = tag?.kind === "open" && tag.name === "p" && !tag.selfClosing ? findMatchingCloseString(cleaned, tag.end, "p") : null;
    if (tag && close) { parts.push(normalizeInlineHtml(cleaned.slice(tag.end, close.closeStartCol))); pos = close.closeEndCol; continue; }
    if (parts.length === 0) return normalizeInlineHtml(cleaned);
    let nextP = cleaned[pos] === "<" ? pos + 1 : pos;
    while ((nextP = cleaned.indexOf("<", nextP)) !== -1) {
      const t = scanTagAt(cleaned, nextP);
      if (t?.kind === "open" && t.name === "p" && !t.selfClosing && findMatchingCloseString(cleaned, t.end, "p")) break;
      nextP += 1;
    }
    const tail = normalizeInlineHtml(nextP === -1 ? cleaned.slice(pos) : cleaned.slice(pos, nextP));
    if (tail) parts.push(tail);
    pos = nextP === -1 ? cleaned.length : nextP;
  }
  return parts.join("<br />");
}

function forEachChildElement(source: string, allowed: Set<string>, onElement: (tag: Extract<ScannedTag, { kind: "open" }>, inner: string) => void) {
  let pos = 0;
  while (pos < source.length) {
    const lt = source.indexOf("<", pos);
    if (lt === -1) break;
    if (source.startsWith("<!--", lt)) { const end = skipComment(source, lt); pos = end === -1 ? source.length : end; continue; }
    const tag = scanTagAt(source, lt);
    if (!tag || tag.kind !== "open" || tag.selfClosing || !allowed.has(tag.name)) { pos = lt + 1; continue; }
    const close = findMatchingCloseString(source, tag.end, tag.name);
    if (!close) { pos = tag.end; continue; }
    onElement(tag, source.slice(tag.end, close.closeStartCol));
    pos = close.closeEndCol;
  }
}

interface ParsedCell { text: string; isTh: boolean; align: Align }
const TABLE_CELL_TAGS = new Set(["th", "td"]);
const TABLE_ROW_TAGS = new Set(["tr"]);
const TABLE_SECTION_TAGS = new Set(["thead", "tbody", "tr"]);

function parseRowCells(rowInner: string): ParsedCell[] {
  const cells: ParsedCell[] = [];
  forEachChildElement(rowInner, TABLE_CELL_TAGS, (cellTag, cellInner) => {
    cells.push({ text: unwrapCellParagraphs(cellInner), isTh: cellTag.name === "th", align: parseAlignAttr(cellTag.attrs.get("align")) });
  });
  return cells;
}

function parseHtmlTable(rawInner: string, resolveAligns: (aligns: Align[], rows: string[][]) => Align[]): Extract<Block, { type: "table" }> {
  const theadRows: ParsedCell[][] = [];
  const bodyRows: ParsedCell[][] = [];
  forEachChildElement(rawInner, TABLE_SECTION_TAGS, (tag, inner) => {
    if (tag.name === "tr") bodyRows.push(parseRowCells(inner));
    else forEachChildElement(inner, TABLE_ROW_TAGS, (_, rowInner) => (tag.name === "thead" ? theadRows : bodyRows).push(parseRowCells(rowInner)));
  });
  const headFromBody = theadRows.length === 0 && bodyRows.length > 0 && (bodyRows[0] ?? []).some((c) => c.isTh);
  const headCells = theadRows.length > 0 ? (theadRows[0] ?? []) : headFromBody ? (bodyRows[0] ?? []) : [];
  const dataCellRows = theadRows.length > 0 ? [...theadRows.slice(1), ...bodyRows] : headFromBody ? bodyRows.slice(1) : bodyRows;
  const head = headCells.map((c) => c.text);
  const rows = dataCellRows.map((r) => r.map((c) => c.text));
  const columnCount = Math.max(head.length, ...rows.map((r) => r.length));
  const rawAligns: Align[] = Array.from({ length: columnCount }, (_, col) => headCells[col]?.align ?? dataCellRows.find((r) => r[col]?.align)?.[col]?.align ?? null);
  const aligns = resolveAligns(rawAligns, rows);
  const needsEntities = head.some(hasEntityRef) || rows.some((r) => r.some(hasEntityRef));
  return { type: "table", head, rows, aligns, ...(needsEntities ? { fromHtml: true } : {}) };
}

function findNextTopLevelLi(source: string, start: number): number {
  let listDepth = 0;
  for (let pos = start, lt: number; (lt = source.indexOf("<", pos)) !== -1; ) {
    if (source.startsWith("<!--", lt)) { const end = skipComment(source, lt); pos = end === -1 ? lt + 4 : end; continue; }
    const tag = scanTagAt(source, lt);
    if (!tag) { pos = lt + 1; continue; }
    if (tag.name === "ul" || tag.name === "ol") listDepth += tag.kind === "open" && !tag.selfClosing ? 1 : tag.kind === "close" && listDepth > 0 ? -1 : 0;
    else if (tag.kind === "open" && tag.name === "li" && listDepth === 0) return lt;
    pos = tag.end;
  }
  return source.length;
}

function splitInlineBlockTags(source: string): string {
  if (!source.includes("<")) return source;
  let out = "";
  let last = 0;
  let pos = 0;
  let hasNonWs = false;
  while (pos < source.length) {
    const ch = source.charCodeAt(pos);
    if (ch === 10 || ch === 13) { hasNonWs = false; pos += 1; continue; }
    if (!hasNonWs && (source.startsWith("```", pos) || source.startsWith("~~~", pos))) {
      const marker = source.slice(pos, pos + 3);
      let nl = source.indexOf("\n", pos + 3);
      while (nl !== -1) {
        const trimmed = skipHorizSpaces(source, nl + 1);
        const endNl = source.indexOf("\n", trimmed);
        if (source.startsWith(marker, trimmed)) { pos = endNl === -1 ? source.length : endNl + 1; break; }
        nl = endNl;
      }
      if (nl === -1) pos = source.length;
      hasNonWs = false;
      continue;
    }
    if (ch === 96) {
      let ticks = 1;
      while (source.charCodeAt(pos + ticks) === 96) ticks += 1;
      const close = source.indexOf("`".repeat(ticks), pos + ticks);
      pos = close !== -1 && source.charCodeAt(close + ticks) !== 96 ? close + ticks : pos + ticks;
      hasNonWs = true;
      continue;
    }
    if (ch === 60) {
      if (source.startsWith("<!--", pos)) {
        const end = source.indexOf("-->", pos + 4);
        if (end !== -1) { pos = end + 3; continue; }
      }
      const tag = scanTagAt(source, pos);
      if (tag?.kind === "open") {
        const isInlineCode = !tag.selfClosing && (tag.name === "code" || tag.name === "pre");
        const isBlock = TOP_BLOCK_TAGS.has(tag.name);
        if (isInlineCode || isBlock) {
          const close = tag.name === "hr" ? { closeEndCol: tag.end } : tag.selfClosing ? null : findMatchingCloseString(source, tag.end, tag.name);
          if (close) {
            if (hasNonWs && isBlock) { out += source.slice(last, pos) + "\n"; last = pos; }
            pos = close.closeEndCol;
            hasNonWs = true;
            continue;
          }
        }
      }
      hasNonWs = true;
      pos += 1;
      continue;
    }
    if (!isWs(ch)) hasNonWs = true;
    pos += 1;
  }
  return last === 0 ? source : out + source.slice(last);
}

const markHtmlParagraphs = (blocks: Block[]): Block[] =>
  blocks.map((b) => (b.type === "paragraph" && !b.fromHtml && needsHtmlInline(b.text) ? { ...b, fromHtml: true } : b));

const parseHtmlContainer = (rawInner: string, parseNestedBlocks: (lines: string[], depth?: number) => Block[], depth: number) =>
  markHtmlParagraphs(parseNestedBlocks(splitInlineBlockTags(rawInner).split(/\r\n|\n|\r/), depth));

function parseHtmlListItems(rawInner: string, parseNestedBlocks: (lines: string[], depth?: number) => Block[], depth: number): Block[][] {
  const items: Block[][] = [];
  let pos = 0;
  while (pos < rawInner.length) {
    const lt = rawInner.indexOf("<", pos);
    if (lt === -1) break;
    if (rawInner.startsWith("<!--", lt)) { const end = skipComment(rawInner, lt); pos = end === -1 ? rawInner.length : end; continue; }
    const tag = scanTagAt(rawInner, lt);
    if (!tag || tag.kind !== "open" || tag.selfClosing || tag.name !== "li") { pos = lt + 1; continue; }
    const close = findMatchingCloseString(rawInner, tag.end, "li");
    const end = close ? close.closeStartCol : findNextTopLevelLi(rawInner, tag.end);
    pos = close ? close.closeEndCol : end;
    items.push(parseHtmlContainer(rawInner.slice(tag.end, end), parseNestedBlocks, depth));
  }
  return items;
}

export function isHtmlBlockStart(line: string): boolean {
  const trimmed = line.trimStart();
  if (trimmed.startsWith("<!--")) return true;
  if (!trimmed.startsWith("<")) return false;
  const tag = scanTagAt(trimmed, 0);
  return tag !== null && tag.kind === "open" && TOP_BLOCK_TAGS.has(tag.name);
}

function skipWsAndComments(source: string, pos: number): number {
  while ((pos = skipWs(source, pos)) < source.length && source.startsWith("<!--", pos)) {
    const end = skipComment(source, pos);
    if (end === -1) break;
    pos = end;
  }
  return pos;
}

function parseSingleHtmlAt(
  lines: string[], startLine: number, startCol: number,
  parseNestedBlocks: (lines: string[], depth?: number) => Block[],
  resolveAligns: (aligns: Align[], rows: string[][]) => Align[], depth: number,
) {
  const line = lines[startLine] ?? "";
  const col = skipHorizSpaces(line, startCol);
  if (col >= line.length) return null;
  if (line.startsWith("<!--", col)) {
    const end = findCommentEndLines(lines, startLine, col + 4);
    return end ? { blocks: [] as Block[], endLine: end.endLine, endCol: end.endCol } : null;
  }
  const tag = scanTagAt(line, col);
  if (!tag || tag.kind !== "open" || !TOP_BLOCK_TAGS.has(tag.name)) return null;
  if (tag.name === "hr") return { blocks: [{ type: "rule" }] as Block[], endLine: startLine, endCol: tag.end };
  if (tag.selfClosing) return null;
  const close = findMatchingCloseLines(lines, startLine, tag.end, tag.name);
  if (!close) return null;

  const rawInner = startLine === close.endLine
    ? line.slice(tag.end, close.closeStartCol)
    : [line.slice(tag.end), ...lines.slice(startLine + 1, close.endLine), (lines[close.endLine] ?? "").slice(0, close.closeStartCol)].join("\n");

  let blocks: Block[];
  if (tag.name === "pre") {
    blocks = [{ type: "code", lang: "", text: unwrapPreCode(rawInner) }];
  } else if (tag.name.startsWith("h")) {
    const text = normalizeInlineHtml(stripHtmlComments(rawInner));
    blocks = [{ type: "heading", level: Math.min(Number.parseInt(tag.name.slice(1), 10), 4) as 1 | 2 | 3 | 4, text, ...(hasEntityRef(text) ? { fromHtml: true } : {}) }];
  } else if (tag.name === "p") {
    const text = normalizeInlineHtml(stripHtmlComments(rawInner));
    blocks = [{ type: "paragraph", text, ...(hasEntityRef(text) ? { fromHtml: true } : {}) }];
  } else if (tag.name === "blockquote") {
    blocks = [{ type: "quote", blocks: parseHtmlContainer(rawInner, parseNestedBlocks, depth + 1) }];
  } else if (tag.name === "details") {
    let summary = "Details";
    let rest = rawInner;
    const lead = skipWsAndComments(rawInner, 0);
    const sumTag = rawInner[lead] === "<" ? scanTagAt(rawInner, lead) : null;
    const sumClose = sumTag?.kind === "open" && sumTag.name === "summary" && !sumTag.selfClosing ? findMatchingCloseString(rawInner, sumTag.end, "summary") : null;
    if (sumTag && sumClose) {
      summary = normalizeInlineHtml(stripHtmlComments(rawInner.slice(sumTag.end, sumClose.closeStartCol))) || "Details";
      rest = rawInner.slice(sumClose.closeEndCol);
    }
    blocks = [{
      type: "details", summary, blocks: parseHtmlContainer(rest, parseNestedBlocks, depth + 1),
      ...(tag.attrs.has("open") ? { open: true } : {}), ...(hasEntityRef(summary) ? { fromHtml: true } : {}),
    }];
  } else if (tag.name === "ul" || tag.name === "ol") {
    const ordered = tag.name === "ol";
    const items = parseHtmlListItems(rawInner, parseNestedBlocks, depth + 1);
    blocks = [{ type: "list", ordered, start: ordered ? parsePositiveStart(tag.attrs.get("start")) : 1, items, tasks: items.map(() => null) }];
  } else {
    blocks = [parseHtmlTable(rawInner, resolveAligns)];
  }
  return { blocks, endLine: close.endLine, endCol: close.closeEndCol };
}

export function parseHtmlBlockAt(
  lines: string[],
  at: number,
  parseNestedBlocks: (lines: string[], depth?: number) => Block[],
  resolveAligns: (aligns: Align[], rows: string[][]) => Align[],
  depth = 0,
): HtmlBlockResult | null {
  if (depth >= MAX_HTML_DEPTH) return null;
  const first = parseSingleHtmlAt(lines, at, 0, parseNestedBlocks, resolveAligns, depth);
  if (!first) return null;

  const blocks = [...first.blocks];
  let curLine = first.endLine;
  let curCol = first.endCol;
  while (true) {
    const line = lines[curLine] ?? "";
    curCol = skipHorizSpaces(line, curCol);
    if (curCol >= line.length) return { blocks, nextAt: curLine + 1 };
    const next = parseSingleHtmlAt(lines, curLine, curCol, parseNestedBlocks, resolveAligns, depth);
    if (next) {
      blocks.push(...next.blocks);
      curLine = next.endLine;
      curCol = next.endCol;
      continue;
    }
    const trailing = line.slice(curCol).trimStart();
    if (trailing) blocks.push(...parseNestedBlocks([trailing], depth));
    return { blocks, nextAt: curLine + 1 };
  }
}

function findNextInlineHtmlTag(text: string, from: number, allowComments: boolean) {
  let pos = from;
  while (pos < text.length) {
    const lt = text.indexOf("<", pos);
    if (lt === -1) return null;
    if (allowComments && text.startsWith("<!--", lt)) {
      const end = text.indexOf("-->", lt + 4);
      if (end !== -1) return { kind: "comment" as const, start: lt, end: end + 3 };
      pos = lt + 4;
      continue;
    }
    const scanned = scanTagAt(text, lt);
    if (scanned?.kind === "open" && INLINE_TAGS.has(scanned.name)) return { kind: "tag" as const, tag: scanned };
    pos = lt + 1;
  }
  return null;
}

export function parseInline(text: string, markdownRegex: RegExp, decodeEntities = false, depth = 0, inLink = false): InlineNode[] {
  if (!text) return [];
  if (depth >= MAX_HTML_DEPTH) return [{ type: "text", text: decodeEntities ? decodeHtmlEntities(text) : text }];
  const out: InlineNode[] = [];
  const pushText = (raw: string) => {
    if (!raw) return;
    const value = decodeEntities ? decodeHtmlEntities(raw) : raw;
    const prev = out[out.length - 1];
    if (prev && prev.type === "text") prev.text += value;
    else out.push({ type: "text", text: value });
  };
  const rx = new RegExp(markdownRegex.source, markdownRegex.flags);
  let pos = 0;
  while (pos < text.length) {
    rx.lastIndex = pos;
    const mdMatch = rx.exec(text);
    const htmlNext = findNextInlineHtmlTag(text, pos, decodeEntities);
    const mdIndex = mdMatch ? mdMatch.index : Number.POSITIVE_INFINITY;
    const htmlIndex = htmlNext ? (htmlNext.kind === "comment" ? htmlNext.start : htmlNext.tag.start) : Number.POSITIVE_INFINITY;
    if (mdIndex === Number.POSITIVE_INFINITY && htmlIndex === Number.POSITIVE_INFINITY) { pushText(text.slice(pos)); break; }

    if (htmlIndex < mdIndex && htmlNext) {
      if (htmlIndex > pos) pushText(text.slice(pos, htmlIndex));
      if (htmlNext.kind === "comment") { pos = htmlNext.end; continue; }
      const tag = htmlNext.tag;
      if (tag.name === "br") { out.push({ type: "break" }); pos = tag.end; continue; }
      const close = tag.selfClosing ? null : findMatchingCloseString(text, tag.end, tag.name);
      if (!close) { pushText(text.slice(tag.start, tag.end)); pos = tag.end; continue; }
      const inner = text.slice(tag.end, close.closeStartCol);
      if (tag.name === "code") out.push({ type: "code", text: decodeHtmlEntities(inner) });
      else if (tag.name === "a") {
        const href = inLink ? null : sanitizeHref(tag.attrs.get("href"));
        const children = parseInline(inner, markdownRegex, true, depth + 1, inLink || href !== null);
        if (href) out.push({ type: "link", href, children, fallback: inner, htmlOnly: true });
        else out.push(...children);
      } else {
        out.push({ type: tag.name as "em" | "strong" | "del" | "sup" | "sub" | "kbd", children: parseInline(inner, markdownRegex, true, depth + 1, inLink) });
      }
      pos = close.closeEndCol;
      continue;
    }

    if (mdMatch) {
      if (mdMatch.index > pos) pushText(text.slice(pos, mdMatch.index));
      const [whole, imageAlt, imageSrc, math, , code, bold1, bold2, em1, em2, strike, linkText, linkHref, bare] = mdMatch;
      if (imageSrc !== undefined) out.push({ type: "image", alt: imageAlt ?? "", src: imageSrc, fallback: whole });
      else if (math !== undefined) out.push({ type: "math", source: math });
      else if (code !== undefined) out.push({ type: "code", text: code });
      else if (bold1 !== undefined || bold2 !== undefined) out.push({ type: "strong", children: parseInline(bold1 ?? bold2 ?? "", markdownRegex, decodeEntities, depth + 1, inLink) });
      else if (em1 !== undefined || em2 !== undefined) out.push({ type: "em", children: parseInline(em1 ?? em2 ?? "", markdownRegex, decodeEntities, depth + 1, inLink) });
      else if (strike !== undefined) out.push({ type: "del", children: parseInline(strike, markdownRegex, decodeEntities, depth + 1, inLink) });
      else if (linkText !== undefined) {
        const children = parseInline(linkText, markdownRegex, decodeEntities, depth + 1, true);
        if (inLink) out.push(...children);
        else out.push({ type: "link", href: linkHref ?? "", children, fallback: whole });
      } else if (bare !== undefined) {
        if (inLink) pushText(bare);
        else out.push({ type: "link", href: bare, children: [{ type: "text", text: bare }], fallback: bare });
      }
      pos = mdMatch.index + whole.length;
    }
  }
  return out;
}
