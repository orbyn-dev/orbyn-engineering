import type { ChangeSet, EditorState } from "@codemirror/state";

export type LineBreak = "\n" | "\r\n" | "\r";

export interface LineEndingState {
  /** Exact raw file text with original per-line line endings preserved. */
  readonly text: string;
  /** Exact separator after each line `i` (`breaks.length === doc.lines - 1`). */
  readonly breaks: readonly LineBreak[];
  /** Number of `"\r\n"` entries in `breaks` (enables O(1) offset math on uniform files). */
  readonly crlfCount: number;
  /** Dominant / detected EOL used when the user inserts new line breaks. */
  readonly defaultBreak: LineBreak;
}

/** Matches CodeMirror 6's `DefaultSplit` (`@codemirror/state`) identically. */
const LINE_BREAK_RE = /\r\n?|\n/g;

/** Normalizes any raw text to CodeMirror's default `\n`-separated representation (`DefaultSplit`). */
export function normalizeLineBreaks(text: string): string {
  return text.replace(LINE_BREAK_RE, "\n");
}

/**
 * Picks the EOL used for newly inserted newlines:
 * - Pure CR files keep `"\r"`.
 * - Majority CRLF (or a tie where CRLF appears first) uses `"\r\n"`.
 * - Otherwise `"\n"`.
 */
export function detectDefaultBreak(breaks: readonly LineBreak[]): LineBreak {
  if (breaks.length === 0) return "\n";
  let crlf = 0;
  let lf = 0;
  let cr = 0;
  for (const sep of breaks) {
    if (sep === "\r\n") crlf += 1;
    else if (sep === "\n") lf += 1;
    else cr += 1;
  }
  if (cr > 0 && lf === 0 && crlf === 0) return "\r";
  if (crlf > lf && crlf >= cr) return "\r\n";
  if (crlf > 0 && crlf === lf && breaks[0] === "\r\n") return "\r\n";
  return "\n";
}

/** Parses any raw text into a `LineEndingState` matching CodeMirror's default line splitting. */
export function createLineEndingState(text: string): LineEndingState {
  const breaks: LineBreak[] = [];
  let crlfCount = 0;
  LINE_BREAK_RE.lastIndex = 0;
  let match: RegExpExecArray | null;
  while ((match = LINE_BREAK_RE.exec(text)) !== null) {
    const sep = match[0] as LineBreak;
    breaks.push(sep);
    if (sep === "\r\n") crlfCount += 1;
  }
  return {
    text,
    breaks,
    crlfCount,
    defaultBreak: detectDefaultBreak(breaks),
  };
}

/**
 * Applies a CodeMirror 6 `ChangeSet` delta onto `previous`, preserving every untouched
 * line's original separator (`\n`, `\r\n`, or `\r`) without shifting character offsets.
 */
export function applyLineEndingChanges(
  previous: LineEndingState,
  update: { changes: ChangeSet; startState: EditorState },
): LineEndingState {
  if (update.changes.empty) return previous;

  const before = update.startState.doc;
  const { text: prevText, breaks: prevBreaks, crlfCount: prevCrlfCount, defaultBreak } = previous;
  const allLfOrCr = prevCrlfCount === 0;
  const allCrlf = prevCrlfCount === prevBreaks.length;

  // Monotonic cursor into `prevBreaks` for mixed-EOL files so offset lookup stays O(1) amortized.
  let scanIdx = 0;
  let scanCrlf = 0;
  const crlfBeforeLine = (lineNumber: number): number => {
    const target = lineNumber - 1;
    if (allLfOrCr) return 0;
    if (allCrlf) return target;
    while (scanIdx < target) {
      if (prevBreaks[scanIdx] === "\r\n") scanCrlf += 1;
      scanIdx += 1;
    }
    return scanCrlf;
  };

  let nextText = "";
  let rawCursor = 0;
  let breakCursor = 0;
  const mutable: { breaks: LineBreak[] | null } = { breaks: null };

  update.changes.iterChanges((fromA, toA, _fromB, _toB, inserted) => {
    const startLine = before.lineAt(fromA).number;
    const endLine = before.lineAt(toA).number;
    const startDelta = crlfBeforeLine(startLine);
    const rawFrom = fromA + startDelta;
    const rawTo = endLine === startLine ? toA + startDelta : toA + crlfBeforeLine(endLine);

    nextText += prevText.slice(rawCursor, rawFrom) + inserted.sliceString(0, inserted.length, defaultBreak);
    rawCursor = rawTo;

    const deletedBreaks = endLine - startLine;
    const insertedBreaks = inserted.lines - 1;
    if (deletedBreaks > 0 || insertedBreaks > 0 || mutable.breaks !== null) {
      const targetBreaks = mutable.breaks ?? (mutable.breaks = prevBreaks.slice(0, breakCursor));
      const keepEnd = startLine - 1;
      for (let i = breakCursor; i < keepEnd; i += 1) {
        targetBreaks.push(prevBreaks[i]!);
      }
      for (let i = 0; i < insertedBreaks; i += 1) {
        targetBreaks.push(defaultBreak);
      }
      breakCursor = endLine - 1;
    }
  });

  nextText += prevText.slice(rawCursor);

  const nextBreaks = mutable.breaks;
  if (nextBreaks === null) {
    return {
      text: nextText,
      breaks: prevBreaks,
      crlfCount: prevCrlfCount,
      defaultBreak,
    };
  }

  for (let i = breakCursor; i < prevBreaks.length; i += 1) {
    nextBreaks.push(prevBreaks[i]!);
  }

  let nextCrlfCount: number;
  if (allLfOrCr && defaultBreak !== "\r\n") {
    nextCrlfCount = 0;
  } else if (allCrlf && defaultBreak === "\r\n") {
    nextCrlfCount = nextBreaks.length;
  } else {
    nextCrlfCount = 0;
    for (const sep of nextBreaks) {
      if (sep === "\r\n") nextCrlfCount += 1;
    }
  }

  return {
    text: nextText,
    breaks: nextBreaks,
    crlfCount: nextCrlfCount,
    defaultBreak,
  };
}
