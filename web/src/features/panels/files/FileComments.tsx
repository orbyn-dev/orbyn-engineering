import { Info } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { useUi } from "../../../product/state/ui";
import { Button } from "../../../ui/controls";
import { captureFocusReturn } from "../../../ui/focusReturn";
import { type ReviewChip, CHIP_EXCERPT_LIMIT, charactersOver, chipId, chipLabel, promptWithChips } from "../../../product/composer/composerContext";

/** A range captures exactly the displayed lines, never a second filesystem read. */
export function fileCommentRange(text: string, start: number, end: number) {
  const rows = text.split("\n");
  if (!Number.isSafeInteger(start) || !Number.isSafeInteger(end)) return null;
  const line = Math.min(start, end);
  const endLine = Math.max(start, end);
  if (line < 1 || endLine > rows.length) return null;
  const excerpt = rows.slice(line - 1, endLine).join("\n");
  if (excerpt.length > CHIP_EXCERPT_LIMIT) return null;
  return { line, endLine, excerpt };
}

export interface FileCommentTarget {
  threadId: string;
  cwd: string;
  path: string;
  revision: string;
  /** Another repository of a multi-repository thread, whose worktree holds `path`; absent for the thread's own checkout. */
  repoId?: string;
  /** That repository's name, so the comment says where the file is. */
  repoName?: string;
}
export type LineSelection = { anchor: number; end: number };

/** The comment box for a chosen range: it only adds a chip to the next message, and leaves the source bytes alone. */
export function CommentForm({ threadId, cwd, path, revision, repoId, repoName, text, selection, onDone }: FileCommentTarget & { text: string; selection: LineSelection; onDone(): void }) {
  const [comment, setComment] = useState("");
  const [error, setError] = useState<string | null>(null);
  const range = fileCommentRange(text, selection.anchor, selection.end);
  const submit = () => {
    if (!range || !comment.trim()) return;
    const chip = { id: chipId(), kind: "review" as const, path, ...range,
      comment: comment.trim(), sourceRevision: revision, sourceCwd: cwd,
      ...(repoId === undefined ? {} : { repoId }), ...(repoName === undefined ? {} : { repoName }) };
    const chips = useComposerChips.getState().chips[threadId] ?? [];
    if (charactersOver(promptWithChips(useUi.getState().drafts[threadId] ?? "", [...chips, chip]))) {
      setError("This comment would make your message too long. Shorten it before adding it.");
      return;
    }
    useComposerChips.getState().add(threadId, chip);
    useUi.getState().pushToast("Review comment added to your message");
    onDone();
  };
  return <form
    className="file-comment-form"
    onSubmit={(event) => { event.preventDefault(); submit(); }}
    onKeyDown={(event) => {
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        onDone();
      }
    }}
  >
    <label>Comment on {path}:{Math.min(selection.anchor, selection.end)}{selection.anchor !== selection.end ? `–${Math.max(selection.anchor, selection.end)}` : ""}
      <textarea aria-label="File comment" value={comment} maxLength={20000} onChange={(event) => setComment(event.target.value)} autoFocus />
    </label>
    {!range ? <p role="alert">Select at most 4,000 characters of source for a comment.</p> : null}
    {error ? <p role="alert">{error}</p> : null}
    <div><Button onClick={onDone}>Cancel</Button><Button type="submit" disabled={!range || !comment.trim()}>Add comment</Button></div>
  </form>;
}

/** The comments already added for this file and revision, each removable before the message is sent. */
export function useFileComments({ threadId, cwd, path, revision, repoId }: FileCommentTarget) {
  const all = useComposerChips((state) => state.chips[threadId]);
  // A comment belongs to one file of one checkout, and to the repository whose file it was made on.
  return (all ?? []).filter((chip): chip is ReviewChip => chip.kind === "review" && chip.path === path
    && chip.sourceRevision === revision && chip.sourceCwd === cwd && chip.repoId === repoId);
}

export function CommentList(target: FileCommentTarget & { fallbackFocus?: (chip: ReviewChip) => HTMLElement | null }) {
  const { threadId, fallbackFocus } = target;
  const comments = useFileComments(target);
  const listRef = useRef<HTMLUListElement>(null);
  const removeWithFocus = (chip: ReviewChip, index: number) => {
    const active = document.activeElement;
    const shouldRestore = !active || active === document.body || Boolean(listRef.current?.contains(active));
    const buttons = listRef.current ? [...listRef.current.querySelectorAll<HTMLButtonElement>("li button")] : [];
    const next = buttons[index + 1] ?? buttons[index - 1] ?? fallbackFocus?.(chip) ?? null;
    const back = shouldRestore ? captureFocusReturn(next) : null;
    flushSync(() => useComposerChips.getState().remove(threadId, chip.id));
    back?.restore();
  };
  return comments.length ? <ul ref={listRef} className="file-comment-list" aria-label="File comments">
    {comments.map((chip, index) => {
      const stale = chip.stale === true;
      const was = chip.excerpt?.split("\n")[0] ?? "";
      const label = chipLabel(chip);
      return <li key={chip.id} data-stale={stale || undefined}>
        <strong>{label}</strong><p>{chip.comment}</p>
        {stale ? <span className="file-comment-stale"><Info size={12} aria-hidden />Out of date: the file was edited</span> : null}
        {stale && was ? <span className="file-comment-was">Was: {was}</span> : null}
        <Button small tone="quiet" aria-label={`Remove comment on ${label}`} onClick={() => removeWithFocus(chip, index)}>Remove comment</Button>
      </li>;
    })}
  </ul> : null;
}

/** Closes a comment form synchronously and returns focus to `target` when focus was inside the form (or `<body>`). */
export function closeCommentForm(clear: () => void, target: () => HTMLElement | null) {
  const active = document.activeElement;
  const inForm = Boolean(active instanceof Element && active.closest(".file-comment-form"));
  const back = !active || active === document.body || inForm ? captureFocusReturn(target()) : null;
  flushSync(clear);
  back?.restore();
}

/** Line annotations only change composer context; source bytes remain untouched. */
export function FileComments({ threadId, cwd, path, revision, repoId, repoName, text, revealedLine }: FileCommentTarget & { text: string; revealedLine: number | null }) {
  const [selection, setSelection] = useState<LineSelection | null>(null);
  const source = useRef<HTMLPreElement>(null);
  const lineButton = (line: number | null | undefined) =>
    (line != null ? source.current?.querySelector<HTMLElement>(`button[aria-label="Comment on line ${line}"]`) : null) ?? source.current;
  const doneForm = () => closeCommentForm(() => setSelection(null), () => lineButton(selection?.anchor));
  // Scroll only when the reveal or the source changes, never on a selection or keystroke.
  useEffect(() => {
    source.current?.querySelector("[data-line]")?.scrollIntoView?.({ block: "center" });
  }, [revealedLine, text]);
  return <>
    <p className="file-comment-hint">Select a line to comment. Shift-select another line for a range.</p>
    <pre className="file-source file-comment-source" tabIndex={0} ref={source}>
      {text.split("\n").map((row, index) => {
        const line = index + 1;
        const selected = selection && line >= Math.min(selection.anchor, selection.end) && line <= Math.max(selection.anchor, selection.end);
        return <span key={line} data-line={line === revealedLine || undefined} data-selected={selected || undefined}>
          <button type="button" aria-label={`Comment on line ${line}`} aria-pressed={Boolean(selected)} onClick={(event) => {
            setSelection((current) => ({ anchor: event.shiftKey && current ? current.anchor : line, end: line }));
          }}>{line}</button>{row}{"\n"}
        </span>;
      })}
    </pre>
    {selection ? <CommentForm {...{ threadId, cwd, path, revision, repoId, repoName, text }} selection={selection} onDone={doneForm} /> : null}
    <CommentList {...{ threadId, cwd, path, revision, repoId }} fallbackFocus={(chip) => lineButton(chip.line)} />
  </>;
}
