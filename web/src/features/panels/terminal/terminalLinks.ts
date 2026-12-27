import type { ILink, ILinkProvider, Terminal } from "@xterm/xterm";

const ADDRESS = /https?:\/\/[^\s<>"'`]+/g;
/** Sentence punctuation after an address belongs to the sentence. */
const TRAILING = /[.,;:!?)\]}]+$/;

export interface FoundLink {
  url: string;
  /** Zero-based, inclusive of `start` and exclusive of `end`. */
  start: number;
  end: number;
}

export function findLinks(line: string): FoundLink[] {
  return [...line.matchAll(ADDRESS)].flatMap((match) => {
    const url = match[0].replace(TRAILING, "");
    return URL.canParse(url) ? [{ url, start: match.index, end: match.index + url.length }] : [];
  });
}

export interface FoundFileLink {
  path: string;
  line: number | null;
  endLine?: number | null;
  column: number | null;
  /** Zero-based, inclusive of `start` and exclusive of `end`. */
  start: number;
  end: number;
}

export type TerminalLink =
  | ({ kind: "url" } & FoundLink)
  | ({ kind: "file" } & FoundFileLink);

// Only treat quoted drive paths as a single token, so ordinary quoted output
// can still contain multiple links. PowerShell doubles a literal single quote.
const CANDIDATE = /"([a-z]:[\\/][^"<>|\r\n]*)"|'([a-z]:[\\/](?:''|[^'"<>|\r\n])*)'|[^\s<>"'`|]+/gi;
const LEADING = /^[([{]+/;
/** Punctuation around a path belongs to the sentence. */
const AROUND = /[.,;:!?)\]}]+$/;
/** `:line`, `:line:col`, `:line-endLine`, or `#Lline[Ccol][-LendLine]`. */
const HASH_SUFFIX = /^(.*?)#L(\d+)(?:C(\d+))?(?:-L?(\d+)(?:C\d+)?)?$/i;
const COLON_RANGE = /^(.*?):(\d+)-(\d+)$/;
const SUFFIX = /^(.*?):(\d+)(?::(\d+))?$/;
const SCHEME = /^[a-z][a-z0-9+.-]*:\/\//i;
/** A bare host and port is an address, not a file. */
const HOST_PORT = /^[A-Za-z0-9.-]+:\d+(?:[\\/]|$)/;

const positiveInt = (value: string | undefined): number | null => {
  if (!value) return null;
  const parsed = Number(value);
  return Number.isSafeInteger(parsed) && parsed >= 1 ? parsed : null;
};

function parsePath(text: string): Omit<FoundFileLink, "start" | "end"> | null {
  if (!text || SCHEME.test(text)) return null;
  let path = text;
  let line: number | null = null;
  let endLine: number | null = null;
  let column: number | null = null;

  const hash = text.match(HASH_SUFFIX);
  const range = !hash ? text.match(COLON_RANGE) : null;
  const suffix = !hash && !range ? text.match(SUFFIX) : null;

  if (hash) {
    path = hash[1] ?? "";
    line = positiveInt(hash[2]);
    column = positiveInt(hash[3]);
    const endRaw = positiveInt(hash[4]);
    endLine = line !== null && endRaw !== null && endRaw >= line ? endRaw : null;
    if (line === null) return null;
  } else if (range) {
    path = range[1] ?? "";
    line = positiveInt(range[2]);
    const endRaw = positiveInt(range[3]);
    if (line === null || endRaw === null || endRaw < line) return null;
    endLine = endRaw;
  } else if (suffix) {
    path = suffix[1] ?? "";
    line = positiveInt(suffix[2]);
    column = suffix[3] ? positiveInt(suffix[3]) : null;
    if (line === null || (suffix[3] && column === null)) return null;
  }

  if (!path || !/[\\/]/.test(path) || HOST_PORT.test(path) || /[\\/]$/.test(path)) return null;
  return {
    path,
    line,
    ...(endLine !== null ? { endLine } : {}),
    column,
  };
}

/** Workspace files named in a line. Paths need a separator, so bare words stay text. */
export function findFileLinks(line: string): FoundFileLink[] {
  const urls = findLinks(line);
  return [...line.matchAll(CANDIDATE)].flatMap((match) => {
    const quoted = match[1] ?? match[2];
    const token = match[0];
    const offset = quoted !== undefined ? 1 : (token.match(LEADING)?.[0].length ?? 0);
    const trimmed = quoted ?? token.slice(offset).replace(AROUND, "");
    if (!trimmed) return [];
    const start = match.index + offset;
    // Measure the displayed span before decoding PowerShell's doubled quotes.
    const end = start + trimmed.length;
    if (urls.some((url) => start < url.end && end > url.start)) return [];
    const parsed = parsePath(match[2] ? trimmed.replaceAll("''", "'") : trimmed);
    return parsed ? [{ ...parsed, start, end }] : [];
  });
}

/** Addresses and files in a line, left to right. */
export function findTerminalLinks(line: string): TerminalLink[] {
  const urls = findLinks(line).map<TerminalLink>((url) => ({ kind: "url", ...url }));
  const files = findFileLinks(line).map<TerminalLink>((file) => ({ kind: "file", ...file }));
  return [...urls, ...files].sort((a, b) => a.start - b.start);
}

function label(link: TerminalLink): string {
  if (link.kind === "url") return link.url;
  const suffix =
    link.line === null
      ? ""
      : link.endLine
        ? `:${link.line}-${link.endLine}`
        : `:${link.line}${link.column === null ? "" : `:${link.column}`}`;
  return `${link.path}${suffix}`;
}

// A hover should never scan arbitrary scrollback or offer a truncated path.
const MAX_LINK_CELLS = 4096;

function logicalLine(terminal: Terminal, row: number) {
  const buffer = terminal.buffer.active;
  const cols = terminal.cols;
  let first = row - 1;
  while (buffer.getLine(first)?.isWrapped) {
    if (first === 0 || (row - first) * cols >= MAX_LINK_CELLS) return;
    first--;
  }

  // Regex offsets count UTF-16 units. A single cell can contain several of
  // those, and a wide character also occupies the cell to its right.
  let text = "";
  const cells: { x: number; y: number; width: number }[] = [];
  for (let index = first; ; index++) {
    const line = buffer.getLine(index);
    if (!line || (index - first + 1) * cols > MAX_LINK_CELLS) return;
    const next = buffer.getLine(index + 1);
    for (let x = 0; x < cols; x++) {
      const cell = line.getCell(x);
      if (!cell || !cell.getWidth()) continue;
      const chars = cell.getChars();
      // xterm pads the last column when a wide character wraps before it fits.
      if (!chars && x === cols - 1 && next?.isWrapped && next.getCell(0)?.getWidth() === 2) continue;
      const value = chars || " ";
      if (text.length + value.length > MAX_LINK_CELLS) return;
      text += value;
      const position = { x: x + 1, y: index + 1, width: cell.getWidth() };
      while (cells.length < text.length) cells.push(position);
    }
    if (!next?.isWrapped) return { text, cells };
  }
}

/** Addresses and files in the terminal open on click. */
export function linkProvider(terminal: Terminal, activate: (link: TerminalLink) => void): ILinkProvider {
  return {
    provideLinks(row, callback) {
      const line = logicalLine(terminal, row);
      if (!line) return callback(undefined);
      const links = findTerminalLinks(line.text).flatMap<ILink>((link) => {
        const start = line.cells[link.start];
        const end = line.cells[link.end - 1];
        if (!start || !end || start.y > row || end.y < row) return [];
        return [{
          text: label(link),
          range: { start: { x: start.x, y: start.y }, end: { x: end.x + end.width - 1, y: end.y } },
          activate: () => activate(link),
        }];
      });
      callback(links.length > 0 ? links : undefined);
    },
  };
}
