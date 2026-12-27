import { ChevronRight, Code2, Folder, Lock } from "lucide-react";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useWaited } from "../../../../lib/motion";
import { Button } from "../../../../ui/controls";
import { highlight, type Token } from "../../../content";

/** Past this many lines or total characters syntax colouring is skipped so rendering stays instant. */
export const COLOUR_LINES = 20_000;
export const COLOUR_CHARS = 500_000;
/** Files above this line count window their DOM rows to the scroll viewport. */
const VIRTUALIZE_LINES = 1_000;
const LINE_HEIGHT_PX = 19;
const LINE_OVERSCAN = 40;
const FALLBACK_VIEWPORT_LINES = 40;

const LANGUAGES: Record<string, { label: string; grammar: string | null }> = {
  ts: { label: "TypeScript", grammar: "typescript" },
  mts: { label: "TypeScript", grammar: "typescript" },
  cts: { label: "TypeScript", grammar: "typescript" },
  tsx: { label: "TypeScript React", grammar: "tsx" },
  js: { label: "JavaScript", grammar: "javascript" },
  mjs: { label: "JavaScript", grammar: "javascript" },
  cjs: { label: "JavaScript", grammar: "javascript" },
  jsx: { label: "JavaScript React", grammar: "jsx" },
  json: { label: "JSON", grammar: "json" },
  css: { label: "CSS", grammar: "css" },
  html: { label: "HTML", grammar: "html" },
  htm: { label: "HTML", grammar: "html" },
  md: { label: "Markdown", grammar: "markdown" },
  py: { label: "Python", grammar: "python" },
  rs: { label: "Rust", grammar: "rust" },
  go: { label: "Go", grammar: "go" },
  sql: { label: "SQL", grammar: "sql" },
  toml: { label: "TOML", grammar: "toml" },
  yml: { label: "YAML", grammar: "yaml" },
  yaml: { label: "YAML", grammar: "yaml" },
  sh: { label: "Shell", grammar: "bash" },
  zsh: { label: "Shell", grammar: "bash" },
  bash: { label: "Shell", grammar: "bash" },
  csv: { label: "CSV", grammar: null },
  txt: { label: "Plain text", grammar: null },
};

export function languageOf(path: string): { label: string; grammar: string | null } {
  const name = path.split(/[\\/]/).at(-1) ?? path;
  const dot = name.lastIndexOf(".");
  const known = dot > 0 ? LANGUAGES[name.slice(dot + 1).toLowerCase()] : undefined;
  return known ?? { label: "Plain text", grammar: null };
}

function FileCrumb({ path, onEditInCode }: { path: string; onEditInCode?(): void }) {
  const folders = path.split("/").slice(0, -1).filter(Boolean);
  const name = path.split("/").at(-1) ?? path;
  const showPath = !onEditInCode || folders.length > 0;
  return (
    <div className="ed-crumb">
      {showPath ? <Folder size={14} aria-hidden /> : null}
      {folders.map((part, index) => (
        <span key={index} className="ed-part">
          {part}
          {!onEditInCode || index < folders.length - 1 ? <ChevronRight size={12} aria-hidden /> : null}
        </span>
      ))}
      {onEditInCode ? null : <b title={path}>{name}</b>}
      <span className="ed-sp" />
      {onEditInCode ? (
        <Button small onClick={onEditInCode}>
          <Code2 size={13} aria-hidden />
          Edit in Code
        </Button>
      ) : null}
    </div>
  );
}

const SKELETON_WIDTHS = [62, 48, 0, 71, 55, 66, 40, 0, 58, 44];

/** Loading skeleton shown while a panel file is being fetched. */
export function FileLoading({ path, hideHeader = false }: { path: string; hideHeader?: boolean }) {
  const slow = useWaited(true);
  return (
    <div className="ed" aria-busy="true">
      {hideHeader ? null : <FileCrumb path={path} />}
      <div className="ed-skel" role="status">
        <span className="sr-only">Loading file</span>
        {slow
          ? SKELETON_WIDTHS.map((width, at) => (
              <i key={at} aria-hidden style={{ width: `${width}%`, opacity: width === 0 ? 0 : 1 }} />
            ))
          : null}
      </div>
      <div className="ed-status">
        <span />
        <span className="ed-end">Opening…</span>
      </div>
    </div>
  );
}

/** Empty-state frame for binary or non-text files. */
export function FileEmpty({
  path,
  icon,
  title,
  children,
  actions,
}: {
  path: string;
  icon: ReactNode;
  title: string;
  children: ReactNode;
  actions?: ReactNode;
}) {
  return (
    <div className="ed">
      <FileCrumb path={path} />
      <div className="ed-empty">
        {icon}
        <h4>{title}</h4>
        <span>{children}</span>
        {actions ? <div className="ed-chips">{actions}</div> : null}
      </div>
    </div>
  );
}

/** Held-state frame for large files paused before full read. */
export function FileHeld({ path, banner, children }: { path: string; banner: ReactNode; children: ReactNode }) {
  return (
    <div className="ed">
      <FileCrumb path={path} />
      {banner}
      <div className="ed-empty">
        <span>{children}</span>
      </div>
      <div className="ed-status">
        <span className="ed-meta">{languageOf(path).label} · UTF-8</span>
      </div>
    </div>
  );
}

/**
 * Lightweight, strictly read-only code/text viewer for panel file tabs and attachments.
 * No `<textarea>`, no editing state, no dirty tracking; file edits hand off to Code mode.
 */
export function ReadOnlyCodeView({
  path,
  text: raw,
  reveal = null,
  banner,
  hideHeader = false,
  onLineSelect,
  renderGutter,
  onEditInCode,
}: {
  path: string;
  text: string;
  reveal?: number | null;
  banner?: ReactNode;
  hideHeader?: boolean;
  onLineSelect?(line: number): void;
  renderGutter?(line: number, tabStop: boolean): ReactNode;
  onEditInCode?(line: number, column: number): void;
}) {
  const text = useMemo(() => raw.replace(/\r\n?/g, "\n"), [raw]);
  const lines = useMemo(() => text.split("\n"), [text]);
  const language = languageOf(path);
  const [tokens, setTokens] = useState<Token[][] | null>(null);
  const [selection, setSelection] = useState<{ path: string; line: number }>(() => ({
    path,
    line: reveal && reveal >= 1 ? Math.min(reveal, lines.length) : 1,
  }));
  const [scrollTop, setScrollTop] = useState(0);
  const [viewportHeight, setViewportHeight] = useState(0);
  const codeRef = useRef<HTMLDivElement>(null);

  const activeLine = useMemo(() => {
    const rawLine = selection.path === path ? selection.line : (reveal && reveal >= 1 ? reveal : 1);
    return Math.min(Math.max(rawLine, 1), lines.length);
  }, [selection, path, reveal, lines.length]);

  useEffect(() => {
    if (reveal && reveal >= 1) {
      const clamped = Math.min(reveal, lines.length);
      setSelection({ path, line: clamped });
      if (lines.length > VIRTUALIZE_LINES && codeRef.current) {
        codeRef.current.scrollTop = Math.max(0, (clamped - 5) * LINE_HEIGHT_PX);
        setScrollTop(codeRef.current.scrollTop);
      } else {
        const row = codeRef.current?.querySelector<HTMLElement>(`[data-line-number="${clamped}"]`);
        row?.scrollIntoView?.({ block: "center" });
      }
    }
  }, [path, reveal, lines.length]);

  useEffect(() => {
    if (!language.grammar || lines.length > COLOUR_LINES || text.length > COLOUR_CHARS) {
      setTokens(null);
      return;
    }
    let alive = true;
    void highlight(text, language.grammar).then((result) => {
      if (alive) setTokens(result);
    });
    return () => {
      alive = false;
    };
  }, [text, language.grammar, lines.length]);

  const virtualized = lines.length > VIRTUALIZE_LINES;
  const visibleLines = viewportHeight > 0 ? Math.ceil(viewportHeight / LINE_HEIGHT_PX) : FALLBACK_VIEWPORT_LINES;
  const startIndex = virtualized ? Math.max(0, Math.floor(scrollTop / LINE_HEIGHT_PX) - LINE_OVERSCAN) : 0;
  const endIndex = virtualized ? Math.min(lines.length, startIndex + visibleLines + LINE_OVERSCAN * 2) : lines.length;
  const gutterStop = activeLine > startIndex && activeLine <= endIndex ? activeLine : Math.floor(scrollTop / LINE_HEIGHT_PX) + 1;
  const topPad = virtualized ? startIndex * LINE_HEIGHT_PX : 0;
  const bottomPad = virtualized ? Math.max(0, (lines.length - endIndex) * LINE_HEIGHT_PX) : 0;

  return (
    <div className="ed">
      {hideHeader ? null : (
        <FileCrumb
          path={path}
          {...(onEditInCode ? { onEditInCode: () => onEditInCode(activeLine, 1) } : {})}
        />
      )}
      {banner}
      <div
        ref={codeRef}
        className="fv-code"
        role="region"
        aria-label={`Read ${path}`}
        tabIndex={0}
        data-readonly="true"
        onKeyDown={(event) => {
          if (event.defaultPrevented || event.target !== event.currentTarget || event.metaKey || event.ctrlKey || event.altKey) return;
          const next =
            event.key === "ArrowDown" ? Math.min(activeLine + 1, lines.length)
            : event.key === "ArrowUp" ? Math.max(activeLine - 1, 1)
            : event.key === "Home" ? 1
            : event.key === "End" ? lines.length
            : null;
          if (next === null) return;
          event.preventDefault();
          setSelection({ path, line: next });
          onLineSelect?.(next);
          if (virtualized && codeRef.current) {
            const top = (next - 1) * LINE_HEIGHT_PX;
            const viewTop = codeRef.current.scrollTop;
            const viewHeight = codeRef.current.clientHeight || FALLBACK_VIEWPORT_LINES * LINE_HEIGHT_PX;
            if (top < viewTop || top + LINE_HEIGHT_PX > viewTop + viewHeight) {
              codeRef.current.scrollTop = Math.max(0, (next - 5) * LINE_HEIGHT_PX);
              setScrollTop(codeRef.current.scrollTop);
            }
          } else {
            codeRef.current?.querySelector<HTMLElement>(`[data-line-number="${next}"]`)?.scrollIntoView?.({ block: "nearest" });
          }
        }}
        onScroll={
          virtualized
            ? (event) => {
                setScrollTop(event.currentTarget.scrollTop);
                if (event.currentTarget.clientHeight !== viewportHeight) {
                  setViewportHeight(event.currentTarget.clientHeight);
                }
              }
            : undefined
        }
      >
        <pre className="fv-pre" style={virtualized ? { paddingTop: 4 + topPad, paddingBottom: 4 + bottomPad } : undefined}>
          <code>
            {lines.slice(startIndex, endIndex).map((lineText, offset) => {
              const index = startIndex + offset;
              const lineNumber = index + 1;
              const lineTokens = tokens?.[index];
              const isActive = lineNumber === activeLine;
              const isLast = index === lines.length - 1;
              return (
                <span
                  key={lineNumber}
                  className="fv-line"
                  data-line-number={lineNumber}
                  data-active={isActive || undefined}
                  onFocus={renderGutter ? () => setSelection({ path, line: lineNumber }) : undefined}
                  onClick={() => {
                    setSelection({ path, line: lineNumber });
                    onLineSelect?.(lineNumber);
                  }}
                >
                  {renderGutter ? renderGutter(lineNumber, lineNumber === gutterStop) : <span className="fv-ln" aria-hidden="true">{lineNumber}</span>}
                  <span className="fv-txt">
                    {lineTokens && lineTokens.length > 0
                      ? lineTokens.map((tok, ti) => (
                          <span key={ti} style={tok.color ? { color: tok.color } : undefined}>
                            {tok.content}
                          </span>
                        ))
                      : lineText}
                    {isLast ? "" : "\n"}
                  </span>
                </span>
              );
            })}
          </code>
        </pre>
      </div>
      <div className="ed-status">
        <span>Ln {activeLine}</span>
        <span className="ed-meta">
          {language.label} · UTF-8 · {lines.length} {lines.length === 1 ? "line" : "lines"}
        </span>
        {onEditInCode ? null : (
          <span className="ed-end" data-standing="read-only">
            <Lock size={12} aria-hidden />
            Read-only
          </span>
        )}
      </div>
    </div>
  );
}
