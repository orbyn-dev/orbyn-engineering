import { ChevronDown, ChevronRight, ChevronUp, Folder, Hash, Lock, Search, X } from "lucide-react";
import { useEffect, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { Button, IconButton } from "../../../ui/controls";
import { isMacClient } from "../../../lib/platform";
import { formatShortcut } from "../../../product/shell/shortcuts";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { CommentForm, CommentList, type LineSelection } from "../files/FileComments";
import { CodeEditor, type CodeEditorHandle } from "./CodeEditor";
import { endingLabel, endingsOf, toLF, findMatches, indentOf, languageOf, lineCount, lineStart } from "./editorModel";

export type Standing = "saved" | "unsaved" | "read-only";

/**
 * The editor drawn in Engineer Designs v106 (editor-default and its states): the folders and name of the file with
 * Find and Go to line, a banner slot, the code, and the bar that says where the cursor is and whether the file is saved.
 * The text and what happens to it belong to the caller; a read-only caller passes no `onChange`.
 */
export function EditorSurface({
  path,
  viewKey,
  text: raw,
  eolLabel,
  standing,
  onOpenInCode,
  banner,
  reveal = null,
  comments,
  onChange,
  onSave,
}: {
  path: string;
  /** The tab that shows the text, so a moved tab keeps its place in the code; absent for a reading only surface. */
  viewKey?: string;
  text: string;
  /** The file's line ending, when `text` has already had its breaks made line feeds. */
  eolLabel?: string;
  standing: Standing;
  /** A standalone preview gets its file title from the tab and its lock reason from the banner. */
  onOpenInCode?(line: number, column: number): void;
  banner?: ReactNode;
  /** A line a link named: the cursor goes there once, when the file opens. */
  reveal?: number | null;
  /** Where the file lives, so a line comment can name it: the comments become chips on the thread's next message. */
  comments?: { threadId: string; cwd: string; revision: string; text: string; repoId?: string; repoName?: string };
  onChange?(text: string): void;
  onSave?(): void;
}) {
  const text = toLF(raw);
  const rawEnding = endingLabel(endingsOf(raw).eol, endingsOf(raw).mixed);
  const root = useRef<HTMLDivElement>(null);
  const editor = useRef<CodeEditorHandle>(null);
  const [bar, setBar] = useState<"find" | "goto" | null>(null);
  const [needle, setNeedle] = useState("");
  const [at, setAt] = useState(0);
  const [lineText, setLineText] = useState("");
  const [position, setPosition] = useState({ line: 1, col: 1 });
  const offset = useRef(0);
  const [selection, setSelection] = useState<LineSelection | null>(null);
  // Editing after the box opened: the lines it named are no longer the file's.
  useEffect(() => {
    if (standing === "unsaved") setSelection(null);
  }, [standing]);
  const chips = useComposerChips((state) => (comments ? state.chips[comments.threadId] : undefined));
  // The same chips CommentList shows for this file, as the line cards need them.
  const commentRevision = comments?.revision;
  const commentCwd = comments?.cwd;
  const commentRepoId = comments?.repoId;
  const lineComments = useMemo(
    () =>
      (chips ?? []).flatMap((chip) => {
        if (chip.kind !== "review" || chip.path !== path || chip.sourceRevision !== commentRevision
          || chip.sourceCwd !== commentCwd || chip.repoId !== commentRepoId || chip.line === null) return [];
        return [{ id: chip.id, line: chip.line, text: chip.comment, stale: chip.stale === true, was: chip.excerpt?.split("\n")[0] ?? "" }];
      }),
    [chips, path, commentRevision, commentCwd, commentRepoId],
  );
  const field = useRef<HTMLInputElement>(null);
  const folders = path.split("/").slice(0, -1);
  const name = path.split("/").at(-1) ?? path;
  const language = languageOf(path);
  const total = lineCount(text);
  const matches = useMemo(() => (bar === "find" ? findMatches(text, needle) : []), [bar, text, needle]);
  const shown = matches.length === 0 ? -1 : Math.min(at, matches.length - 1);

  useEffect(() => {
    if (bar) field.current?.focus();
  }, [bar]);
  const revealed = useRef<number | null>(null);
  useEffect(() => {
    if (reveal === null || revealed.current === reveal) return;
    revealed.current = reveal;
    const start = lineStart(text, Math.min(Math.max(reveal, 1), total));
    editor.current?.select(start, start);
  }, [reveal, text, total]);

  const jump = (index: number) => {
    const match = matches[index];
    if (!match) return;
    setAt(index);
    editor.current?.select(match.start, match.end);
  };
  const step = (direction: 1 | -1) => {
    if (matches.length === 0) return;
    jump((shown + direction + matches.length) % matches.length);
  };
  const changeNeedle = (value: string) => {
    setNeedle(value);
    const next = findMatches(text, value);
    // The first match at or after the cursor is the current one.
    const first = Math.max(0, next.findIndex((match) => match.start >= offset.current));
    setAt(first);
    const match = next[first];
    if (match) editor.current?.select(match.start, match.end);
  };
  const go = () => {
    const wanted = Number.parseInt(lineText, 10);
    if (!Number.isFinite(wanted)) return;
    // A number outside the range goes to the nearest line, and the field shows it.
    const line = Math.min(Math.max(wanted, 1), total);
    setLineText(String(line));
    const start = lineStart(text, line);
    editor.current?.select(start, start);
    editor.current?.focus();
  };
  const closeBar = () => {
    setBar(null);
    editor.current?.focus();
  };
  const open = (which: "find" | "goto") => {
    if (bar === which) field.current?.focus();
    else setBar(which);
    if (which === "goto" && lineText === "") setLineText(String(position.line));
  };
  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const accel = isMacClient() ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey;
    if (!accel || event.altKey || event.shiftKey) return;
    const key = event.key.toLowerCase();
    if (key === "f" || key === "g") {
      event.preventDefault();
      event.stopPropagation();
      open(key === "f" ? "find" : "goto");
    } else if (key === "s") {
      event.preventDefault();
      event.stopPropagation();
      onSave?.();
    }
  };
  const count = needle === "" ? "" : matches.length === 0 ? "No matches" : `${shown + 1} of ${matches.length}`;

  return (
    <div className="ed" ref={root} onKeyDown={onKeyDown}>
      <div className="ed-crumb">
        <Folder size={14} aria-hidden />
        {folders.map((part, index) => (
          <span key={index} className="ed-part">
            {part}
            <ChevronRight size={12} aria-hidden />
          </span>
        ))}
        {onOpenInCode && standing === "read-only" ? (
          <Button small onClick={() => onOpenInCode(position.line, position.col)}>Open in Code</Button>
        ) : <b title={path}>{name}</b>}
        <span className="ed-sp" />
        {onOpenInCode && standing !== "read-only" ? (
          <Button small tone="quiet" onClick={() => onOpenInCode(position.line, position.col)}>Open in Code</Button>
        ) : null}
        <IconButton label={`Find ${formatShortcut("mod+f")}`} pressed={bar === "find"} onClick={() => (bar === "find" ? closeBar() : open("find"))}>
          <Search size={14} aria-hidden />
        </IconButton>
        <IconButton label={`Go to line ${formatShortcut("mod+g")}`} pressed={bar === "goto"} onClick={() => (bar === "goto" ? closeBar() : open("goto"))}>
          <Hash size={14} aria-hidden />
        </IconButton>
      </div>
      {bar === "find" ? (
        <div className="ed-bar" role="search" aria-label="Find in file">
          <label className="ed-in">
            <Search size={14} aria-hidden />
            <input
              ref={field}
              aria-label="Find in file"
              value={needle}
              onChange={(event) => changeNeedle(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "Enter") {
                  event.preventDefault();
                  step(event.shiftKey ? -1 : 1);
                } else if (event.key === "Escape") {
                  event.preventDefault();
                  event.stopPropagation();
                  closeBar();
                }
              }}
            />
          </label>
          <span className="ed-cnt" aria-live="polite">
            {count}
          </span>
          <IconButton label="Previous match" onClick={() => step(-1)}>
            <ChevronUp size={14} aria-hidden />
          </IconButton>
          <IconButton label="Next match" onClick={() => step(1)}>
            <ChevronDown size={14} aria-hidden />
          </IconButton>
          <IconButton label="Close find" onClick={closeBar}>
            <X size={14} aria-hidden />
          </IconButton>
        </div>
      ) : null}
      {bar === "goto" ? (
        <div className="ed-bar" role="group" aria-label="Go to line">
          <span className="ed-lab">Go to line</span>
          <label className="ed-in">
            <input
              ref={field}
              aria-label="Line number"
              inputMode="numeric"
              value={lineText}
              onChange={(event) => setLineText(event.target.value.replace(/\D/g, ""))}
              onKeyDown={(event) => {
                if (event.key === "Enter") {
                  event.preventDefault();
                  go();
                } else if (event.key === "Escape") {
                  event.preventDefault();
                  event.stopPropagation();
                  closeBar();
                }
              }}
            />
          </label>
          <span className="ed-cnt">1 to {total}</span>
          <Button small tone="quiet" onClick={go}>
            Go
          </Button>
        </div>
      ) : null}
      {banner}
      <CodeEditor
        ref={editor}
        viewKey={viewKey}
        text={text}
        label={`${standing === "read-only" ? "Read" : "Edit"} ${path}`}
        grammar={language.grammar}
        readOnly={standing === "read-only" || !onChange}
        matches={matches}
        current={shown}
        {...(comments
          ? {
              // A line number refers to the text on screen, and a comment to the file on disk: with unsaved edits they differ, so nothing is built.
              ...(standing === "unsaved" ? { commentBlocked: "Save to comment" } : {}),
              onComment: (line: number, extend: boolean) => setSelection((now) => ({ anchor: extend && now ? now.anchor : line, end: line })),
              selected: selection ? { from: Math.min(selection.anchor, selection.end), to: Math.max(selection.anchor, selection.end) } : null,
              comments: standing === "unsaved" ? [] : lineComments,
              onRemoveComment: (id: string) => {
                if (comments) useComposerChips.getState().remove(comments.threadId, id);
              },
            }
          : {})}
        onChange={(next) => onChange?.(next)}
        onCursor={(next, where) => {
          setPosition(next);
          offset.current = where;
        }}
      />
      {comments ? (
        <div className="ed-comments">
          {selection ? <CommentForm {...{ path, ...comments }} selection={selection} onDone={() => setSelection(null)} /> : null}
          <CommentList {...{ path, ...comments }} />
        </div>
      ) : null}
      <div className="ed-status">
        <span>
          Ln {position.line}, Col {position.col}
        </span>
        <span className="ed-meta">
          {language.label} · UTF-8 · {eolLabel ?? rawEnding} · {indentOf(text)}
        </span>
        {onOpenInCode && standing === "read-only" ? null : <span className="ed-end" data-standing={standing}>
          {standing === "read-only" ? <Lock size={12} aria-hidden /> : null}
          {standing === "saved" ? "Saved" : standing === "unsaved" ? "Unsaved" : "Read-only"}
        </span>}
      </div>
    </div>
  );
}
