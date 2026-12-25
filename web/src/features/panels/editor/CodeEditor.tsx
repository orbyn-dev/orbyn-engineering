import { forwardRef, useCallback, useEffect, useImperativeHandle, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { highlight, type Token } from "../../content";
import { CommentPeek, type PeekComment } from "./CommentPeek";
import { indentOf, piecesOf, positionOf } from "./editorModel";
import { rememberTabScroll, tabScrollOf } from "../../../product/state/fileTabMoves";

/** Past this many lines the colour is off, so typing stays quick. */
const COLOUR_LINES = 20_000;
/** Files above this line count window their gutter and highlight DOM rows to the scroll viewport. */
const VIRTUALIZE_LINES = 200;
/** Extra lines mounted above and below the viewport so scrolling stays seamless. */
const LINE_OVERSCAN = 30;
/** Fallback viewport height (px) when layout has not measured `clientHeight` (e.g. jsdom). */
const FALLBACK_VIEWPORT_HEIGHT = 600;
const DEFAULT_LINE = 19;
const DEFAULT_TOP = 4;
const DEFAULT_CHAR = 7.8;

interface EditorMetrics {
  lineHeight: number;
  paddingTop: number;
  charWidth: number;
}

function measureMetrics(element: HTMLTextAreaElement): EditorMetrics {
  const style = getComputedStyle(element);
  const parsedLine = parseFloat(style.lineHeight);
  const hasComputedLine = Number.isFinite(parsedLine) && parsedLine > 0;
  const lineHeight = hasComputedLine ? parsedLine : DEFAULT_LINE;
  const parsedTop = parseFloat(style.paddingTop);
  const paddingTop =
    Number.isFinite(parsedTop) && parsedTop > 0
      ? parsedTop
      : hasComputedLine && style.paddingTop === "0px"
        ? 0
        : DEFAULT_TOP;
  const parsedFont = parseFloat(style.fontSize);
  let charWidth =
    hasComputedLine && Number.isFinite(parsedFont) && parsedFont > 0 ? parsedFont * 0.6 : DEFAULT_CHAR;
  if (typeof document !== "undefined" && hasComputedLine) {
    try {
      const canvas = document.createElement("canvas");
      const ctx = canvas.getContext("2d");
      if (ctx) {
        const fontSize = style.fontSize || "11.5px";
        const fontFamily = style.fontFamily || "monospace";
        ctx.font = `${fontSize} ${fontFamily}`;
        const measured = ctx.measureText("0").width;
        if (Number.isFinite(measured) && measured > 0) charWidth = measured;
      }
    } catch {
      // Headless environments without 2D canvas fall back to proportional char width.
    }
  }
  return { lineHeight, paddingTop, charWidth };
}

function indentUnit(text: string): string {
  const kind = indentOf(text);
  if (kind === "Tabs") return "\t";
  if (kind === "4 spaces") return "    ";
  return "  ";
}

export function applyTabIndent(
  value: string,
  start: number,
  end: number,
  shift: boolean,
): { next: string; start: number; end: number } | null {
  const unit = indentUnit(value);
  if (!shift) {
    if (start === end) {
      return {
        next: value.slice(0, start) + unit + value.slice(end),
        start: start + unit.length,
        end: start + unit.length,
      };
    }
    const lineStart = start === 0 ? 0 : value.lastIndexOf("\n", start - 1) + 1;
    const blockEnd = end > start && value[end - 1] === "\n" ? end - 1 : end;
    const segment = value.slice(lineStart, blockEnd);
    const lines = segment.split("\n");
    const indented = lines.map((line) => unit + line).join("\n");
    return {
      next: value.slice(0, lineStart) + indented + value.slice(blockEnd),
      start: start + unit.length,
      end: end + unit.length * lines.length,
    };
  }
  // Outdent selected line(s) only if leading indentation actually exists; otherwise allow Shift+Tab focus traversal.
  const lineStart = start === 0 ? 0 : value.lastIndexOf("\n", start - 1) + 1;
  const blockEnd = end > start && value[end - 1] === "\n" ? end - 1 : end;
  const lineEndIndex = value.indexOf("\n", blockEnd);
  const sliceEnd = lineEndIndex < 0 ? value.length : lineEndIndex;
  const lines = value.slice(lineStart, sliceEnd).split("\n");
  let removedTotal = 0;
  let removedFirst = 0;
  const outdented = lines.map((line, index) => {
    let removed: number;
    if (line.startsWith(unit)) removed = unit.length;
    else if (line.startsWith("\t")) removed = 1;
    else {
      const spaces = /^ +/.exec(line)?.[0].length ?? 0;
      removed = Math.min(spaces, unit === "\t" ? 2 : unit.length);
    }
    if (index === 0) removedFirst = removed;
    removedTotal += removed;
    return line.slice(removed);
  });
  if (removedTotal === 0) return null;
  const nextStart = Math.max(lineStart, start - removedFirst);
  const nextEnd = Math.max(nextStart, end - removedTotal);
  return {
    next: value.slice(0, lineStart) + outdented.join("\n") + value.slice(sliceEnd),
    start: nextStart,
    end: nextEnd,
  };
}

export interface CodeEditorHandle {
  /** Selects a range and scrolls its line into view, without taking focus. */
  select(start: number, end: number): void;
  focus(): void;
}

export interface Mark {
  start: number;
  end: number;
}

/**
 * The text of a file with line numbers, colour, the current line and, optionally, find marks. One textarea
 * takes the typing; the coloured copy sits under it and follows its scroll. Saving and reading are the caller's.
 */
export const CodeEditor = forwardRef<
  CodeEditorHandle,
  {
    /** The tab that shows this text: a moved tab restores the scroll its old tab had. */
    viewKey?: string;
    text: string;
    label: string;
    grammar: string | null;
    readOnly: boolean;
    matches?: readonly Mark[];
    current?: number;
    /** Lines may be commented on: a "+" beside the line number under the pointer, or the cursor's line while the code has focus. */
    onComment?(line: number, extend: boolean): void;
    /** Why commenting is off for now; the + shows, disabled, with this as its hint. */
    commentBlocked?: string;
    /** The lines a comment is being written for, and the lines that already have one. */
    selected?: { from: number; to: number } | null;
    commented?: readonly number[];
    /** The comments on the file, grouped here by line; a line with several opens one stacked card. */
    comments?: readonly PeekComment[];
    /** Removes one of those comments, exactly as the list under the editor does. */
    onRemoveComment?(id: string): void;
    onChange(text: string): void;
    onCursor(position: { line: number; col: number }, offset: number): void;
  }
>(function CodeEditor({ viewKey, text, label, grammar, readOnly, matches = [], current = -1, onComment, commentBlocked, selected = null, commented = [], comments, onRemoveComment, onChange, onCursor }, ref) {
  const area = useRef<HTMLTextAreaElement>(null);
  const body = useRef<HTMLDivElement>(null);
  const [metrics, setMetrics] = useState<EditorMetrics>({
    lineHeight: DEFAULT_LINE,
    paddingTop: DEFAULT_TOP,
    charWidth: DEFAULT_CHAR,
  });
  const [viewportHeight, setViewportHeight] = useState(0);
  const metricsRef = useRef(metrics);
  metricsRef.current = metrics;
  useLayoutEffect(() => {
    const element = area.current;
    if (!element) return;
    const sync = () => {
      const next = measureMetrics(element);
      setMetrics((current) =>
        current.lineHeight === next.lineHeight &&
        current.paddingTop === next.paddingTop &&
        current.charWidth === next.charWidth
          ? current
          : next,
      );
      const nextHeight = element.clientHeight;
      setViewportHeight((prev) => (prev === nextHeight ? prev : nextHeight));
    };
    sync();
    const resizeObserver = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(sync);
    resizeObserver?.observe(element);
    const styleObserver =
      typeof MutationObserver === "undefined"
        ? null
        : new MutationObserver(sync);
    styleObserver?.observe(document.documentElement, { attributes: true, attributeFilter: ["style", "data-theme"] });
    window.addEventListener("resize", sync);
    return () => {
      window.removeEventListener("resize", sync);
      resizeObserver?.disconnect();
      styleObserver?.disconnect();
    };
  }, []);
  const lineHeight = metrics.lineHeight;
  const topOffset = metrics.paddingTop;
  const [scroll, setScroll] = useState({ top: 0, left: 0 });
  const latestScroll = useRef(scroll);
  latestScroll.current = scroll;
  // A moved or renamed file's new tab opens where the old tab was scrolled.
  const restored = useRef(false);
  useLayoutEffect(() => {
    if (!viewKey || restored.current) return;
    restored.current = true;
    const kept = tabScrollOf(viewKey);
    const element = area.current;
    if (!kept || !element) return;
    element.scrollTop = kept.top;
    element.scrollLeft = kept.left;
    setScroll(kept);
  }, [viewKey]);
  useEffect(() => {
    if (!viewKey) return;
    return () => rememberTabScroll(viewKey, latestScroll.current);
  }, [viewKey]);
  const [cursor, setCursor] = useState(0);
  const [hover, setHover] = useState<number | null>(null);
  const [focused, setFocused] = useState(false);
  const [open, setOpen] = useState<number | null>(null);
  const lines = useMemo(() => text.split("\n"), [text]);
  const commentsByLine = useMemo(() => {
    const out = new Map<number, PeekComment[]>();
    for (const comment of comments ?? []) {
      const list = out.get(comment.line);
      if (list) list.push(comment);
      else out.set(comment.line, [comment]);
    }
    return out;
  }, [comments]);
  const commentedLines = useMemo(
    () => (comments ? [...commentsByLine.keys()].sort((a, b) => a - b) : [...new Set(commented)].sort((a, b) => a - b)),
    [comments, commentsByLine, commented],
  );
  const coloured = grammar !== null && lines.length <= COLOUR_LINES;
  // Tokens follow the text a moment late; a line whose text changed shows plain until they catch up.
  const [tokens, setTokens] = useState<Token[][] | null>(null);
  useEffect(() => {
    if (!coloured || !grammar) return;
    let live = true;
    const timer = setTimeout(() => {
      highlight(text, grammar).then(
        (result) => live && setTokens(result),
        () => live && setTokens(null),
      );
    }, 120);
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [text, grammar, coloured]);

  const report = useCallback(
    (element: HTMLTextAreaElement) => {
      setCursor(element.selectionStart);
      onCursor(positionOf(element.value, element.selectionStart), element.selectionStart);
    },
    [onCursor],
  );
  // A card whose line stops being commented (a removal, or an edit that hides comments) goes with it.
  useEffect(() => {
    if (open !== null && !commentsByLine.has(open)) setOpen(null);
  }, [commentsByLine, open]);
  const closePeek = useCallback(
    (returnFocus: boolean) => {
      if (returnFocus && open !== null) body.current?.querySelector<HTMLButtonElement>(`.ed-dot[data-line="${open}"]`)?.focus();
      setOpen(null);
    },
    [open],
  );
  const removePeek = (id: string) => {
    onRemoveComment?.(id);
    setOpen(null);
    area.current?.focus();
  };
  useImperativeHandle(
    ref,
    () => ({
      focus: () => area.current?.focus(),
      select: (start, end) => {
        const element = area.current;
        if (!element) return;
        element.setSelectionRange(start, end);
        const { lineHeight: lh, charWidth: cw } = metricsRef.current;
        const startPos = positionOf(element.value, start);
        const endPos = positionOf(element.value, end);
        const row = startPos.line - 1;
        const top = row * lh;
        if (top < element.scrollTop || top + lh * 2 > element.scrollTop + element.clientHeight) {
          element.scrollTop = Math.max(0, top - element.clientHeight / 2);
        }
        if (element.clientWidth > 0) {
          const matchStartX = (startPos.col - 1) * cw;
          const matchEndX = Math.max(
            matchStartX + cw,
            (endPos.line === startPos.line ? endPos.col - 1 : startPos.col) * cw,
          );
          if (matchStartX < element.scrollLeft || matchEndX > element.scrollLeft + element.clientWidth) {
            element.scrollLeft = Math.max(0, Math.floor(matchStartX - element.clientWidth / 3));
          }
        }
        setScroll({ top: element.scrollTop, left: element.scrollLeft });
        if (viewKey) rememberTabScroll(viewKey, { top: element.scrollTop, left: element.scrollLeft });
        report(element);
      },
    }),
    [report, viewKey],
  );

  const offsets = useMemo(() => {
    const out: number[] = [];
    let at = 0;
    for (const line of lines) {
      out.push(at);
      at += line.length + 1;
    }
    return out;
  }, [lines]);
  // Each match belongs to the line it starts on (a find text holds no line break).
  const byLine = useMemo(() => {
    const out = new Map<number, { start: number; end: number; id: number }[]>();
    matches.forEach((match, id) => {
      let low = 0;
      let high = offsets.length - 1;
      while (low < high) {
        const mid = (low + high + 1) >> 1;
        if ((offsets[mid] ?? 0) <= match.start) low = mid;
        else high = mid - 1;
      }
      out.set(low, [...(out.get(low) ?? []), { ...match, id }]);
    });
    return out;
  }, [matches, offsets]);
  const row = useMemo(() => positionOf(text, cursor).line, [text, cursor]);
  const total = lines.length;
  const { startLine, endLine } = useMemo(() => {
    if (total <= VIRTUALIZE_LINES) return { startLine: 0, endLine: total };
    const effectiveHeight = viewportHeight > 0 ? viewportHeight : FALLBACK_VIEWPORT_HEIGHT;
    const visibleTop = Math.max(0, scroll.top - topOffset);
    const visibleStart = Math.floor(visibleTop / lineHeight);
    const visibleEnd = Math.ceil((visibleTop + effectiveHeight) / lineHeight);
    const clampedStart = Math.max(0, Math.min(total - 1, visibleStart));
    return {
      startLine: Math.max(0, clampedStart - LINE_OVERSCAN),
      endLine: Math.min(total, visibleEnd + LINE_OVERSCAN),
    };
  }, [total, viewportHeight, scroll.top, topOffset, lineHeight]);
  const windowOffsetY = startLine * lineHeight - scroll.top;
  const gutterText = useMemo(() => {
    const numbers: number[] = [];
    for (let at = startLine; at < endLine; at += 1) numbers.push(at + 1);
    return numbers.join("\n");
  }, [startLine, endLine]);

  return (
    <div
      ref={body}
      className="ed-body"
      onFocusCapture={() => setFocused(true)}
      onBlurCapture={(event) => {
        // Focus moving to the + (or back) stays inside the editor.
        if (!event.currentTarget.contains(event.relatedTarget as Node | null)) setFocused(false);
      }}
    >
      <div
        className="ed-gutw"
        onMouseMove={(event) => {
          // Over the + or a dot the line stays the one it marks.
          if (!onComment || (event.target as HTMLElement).closest(".ed-plus, .ed-dot")) return;
          const box = event.currentTarget.getBoundingClientRect();
          setHover(Math.min(Math.max(1, Math.floor((event.clientY - box.top - topOffset + scroll.top) / lineHeight) + 1), total));
        }}
        onMouseLeave={() => setHover(null)}
      >
        <pre className="ed-gut" aria-hidden>
          <span style={{ transform: `translateY(${windowOffsetY}px)` }}>{gutterText}</span>
        </pre>
        {commentedLines.map((line) => (
          <button
            key={line}
            type="button"
            className="ed-dot"
            data-line={line}
            aria-label={`Comment on line ${line}`}
            aria-haspopup="dialog"
            aria-expanded={open === line}
            style={{ transform: `translateY(${topOffset + (line - 1) * lineHeight - scroll.top}px)` }}
            onClick={() => setOpen(line)}
            onKeyDown={(event) => {
              if (event.key !== "Enter" && event.key !== " ") return;
              event.preventDefault();
              setOpen(line);
            }}
          />
        ))}
        {onComment && (hover ?? (focused ? row : null)) !== null ? (
          <button
            type="button"
            className="ed-plus"
            aria-label={`Comment on line ${hover ?? row}`}
            disabled={commentBlocked !== undefined}
            title={commentBlocked}
            style={{ transform: `translateY(${topOffset + ((hover ?? row) - 1) * lineHeight - scroll.top}px)` }}
            onClick={(event) => onComment(hover ?? row, event.shiftKey)}
          >
            +
          </button>
        ) : null}
      </div>
      <div className="ed-main">
        {selected ? (
          <div className="ed-sel" aria-hidden style={{ transform: `translateY(${topOffset + (selected.from - 1) * lineHeight - scroll.top}px)`, height: (selected.to - selected.from + 1) * lineHeight }} />
        ) : null}
        <div className="ed-cur" aria-hidden style={{ transform: `translateY(${topOffset + (row - 1) * lineHeight - scroll.top}px)` }} />
        <pre className="ed-hl" aria-hidden>
          <span style={{ transform: `translate(${-scroll.left}px, ${windowOffsetY}px)` }}>
            {lines.slice(startLine, endLine).map((line, index) => {
              const at = startLine + index;
              const from = offsets[at] ?? 0;
              const own = byLine.get(at) ?? [];
              const colours = coloured ? tokens?.[at] : undefined;
              const fresh = colours && colours.map((token) => token.content).join("") === line ? colours : null;
              const pieces = piecesOf(fresh ?? [{ content: line }], from, own);
              return (
                <span key={at}>
                  {pieces.map((piece, pieceIndex) => (
                    <span
                      key={pieceIndex}
                      style={piece.color ? { color: piece.color } : undefined}
                      data-mark={piece.match === undefined ? undefined : piece.match === current ? "current" : "match"}
                    >
                      {piece.text}
                    </span>
                  ))}
                  {"\n"}
                </span>
              );
            })}
          </span>
        </pre>
        <textarea
          ref={area}
          className="ed-ta"
          aria-label={label}
          aria-multiline="true"
          wrap="off"
          spellCheck={false}
          autoCapitalize="off"
          autoCorrect="off"
          readOnly={readOnly}
          value={text}
          data-lines={total}
          onChange={(event) => {
            onChange(event.target.value);
            report(event.target);
          }}
          onKeyDown={(event: KeyboardEvent<HTMLTextAreaElement>) => {
            if (readOnly || event.key !== "Tab" || event.altKey || event.ctrlKey || event.metaKey || event.nativeEvent.isComposing) return;
            const element = event.currentTarget;
            const edit = applyTabIndent(element.value, element.selectionStart, element.selectionEnd, event.shiftKey);
            if (!edit) return;
            event.preventDefault();
            onChange(edit.next);
            requestAnimationFrame(() => {
              if (area.current === element && element.isConnected) {
                element.setSelectionRange(edit.start, edit.end);
                report(element);
              }
            });
          }}
          onScroll={(event) => {
            const next = { top: event.currentTarget.scrollTop, left: event.currentTarget.scrollLeft };
            setScroll(next);
            if (viewKey) rememberTabScroll(viewKey, next);
          }}
          onSelect={(event) => report(event.currentTarget)}
          onKeyUp={(event) => report(event.currentTarget)}
          onClick={(event) => report(event.currentTarget)}
        />
      </div>
      {open !== null && commentsByLine.has(open) ? (
        <CommentPeek
          key={open}
          line={open}
          lineTop={topOffset + (open - 1) * lineHeight - scroll.top}
          lineHeight={lineHeight}
          body={body}
          comments={commentsByLine.get(open) ?? []}
          onClose={closePeek}
          onRemove={removePeek}
        />
      ) : null}
    </div>
  );
});
