import { useRef, useState, type ComponentProps } from "react";
import { useComposerChips } from "../../../../product/state/composerChipStore";
import { closeCommentForm, CommentForm, CommentList, useFileComments, type FileCommentTarget, type LineSelection } from "../FileComments";
import { CommentPeek } from "./CommentPeek";
import { ReadOnlyCodeView } from "./ReadOnlyCodeView";
import "./reviewGutter.css";

type ReaderProps = ComponentProps<typeof ReadOnlyCodeView>;

export function ReviewableCodeView({ target, ...reader }: ReaderProps & { target?: FileCommentTarget }) {
  return target ? <AnnotatedReader target={target} reader={reader} /> : <ReadOnlyCodeView {...reader} />;
}

function AnnotatedReader({ target, reader }: { target: FileCommentTarget; reader: ReaderProps }) {
  const body = useRef<HTMLDivElement>(null);
  const [range, setRange] = useState<LineSelection | null>(null);
  const [peek, setPeek] = useState<{ line: number; top: number; height: number; dot: HTMLButtonElement } | null>(null);
  const comments = useFileComments(target);
  const marked = new Set(comments.map((comment) => comment.line));
  const visible = peek ? comments.filter((comment) => comment.line === peek.line) : [];
  const close = (restore: boolean) => {
    if (restore) peek?.dot.focus();
    setPeek(null);
  };
  const gutter = (line: number, tabStop: boolean) => (
    <span className="fv-review-gutter">
      {marked.has(line) ? (
        <button type="button" className="ed-dot" data-line={line} aria-label={`Show comments on line ${line}`}
          aria-expanded={peek?.line === line} aria-haspopup="dialog"
          onClick={(event) => {
            event.stopPropagation();
            const dot = event.currentTarget;
            const row = dot.getBoundingClientRect();
            const top = row.top - body.current!.getBoundingClientRect().top;
            setPeek(peek?.line === line ? null : { line, top, height: row.height, dot });
          }} />
      ) : null}
      <button type="button" className="fv-ln" aria-label={`Comment on line ${line}`} title="Comment on this line. Shift-click another line for a range."
        tabIndex={tabStop ? 0 : -1}
        onKeyDown={(event) => {
          if (event.key !== "ArrowUp" && event.key !== "ArrowDown") return;
          event.preventDefault();
          const row = event.currentTarget.closest(".fv-line");
          const next = event.key === "ArrowDown" ? row?.nextElementSibling : row?.previousElementSibling;
          next?.querySelector<HTMLButtonElement>(".fv-ln")?.focus();
        }}
        aria-pressed={!!range && line >= Math.min(range.anchor, range.end) && line <= Math.max(range.anchor, range.end)}
        onClick={(event) => {
          const extend = event.shiftKey;
          setPeek(null);
          setRange((previous) => ({ anchor: extend && previous ? previous.anchor : line, end: line }));
        }}>{line}</button>
    </span>
  );
  const lineTarget = (line: number | null | undefined) =>
    (line != null ? body.current?.querySelector<HTMLElement>(`button.fv-ln[aria-label="Comment on line ${line}"]`) : null)
    ?? body.current?.querySelector<HTMLElement>(".fv-code") ?? null;
  return <>
    <div className="fv-review-body" ref={body} onScrollCapture={(event) => {
      if (peek && event.target instanceof Element && event.target.classList.contains("fv-code")) close(false);
    }}>
      <ReadOnlyCodeView {...reader} renderGutter={gutter} />
      {peek && visible.length > 0 ? (
        <CommentPeek body={body} line={peek.line} lineTop={peek.top} lineHeight={peek.height}
          comments={visible.map((chip) => ({
            id: chip.id, line: peek.line, text: chip.comment, stale: !!chip.stale, was: chip.excerpt?.split("\n")[0] ?? "",
          }))}
          onClose={close}
          onRemove={(id) => {
            useComposerChips.getState().remove(target.threadId, id);
            if (visible.length === 1) {
              close(false);
              body.current?.querySelector<HTMLElement>(".fv-code")?.focus();
            }
          }} />
      ) : null}
    </div>
    {range ? <CommentForm {...target} text={reader.text.replace(/\r\n?/g, "\n")} selection={range} onDone={() => closeCommentForm(() => setRange(null), () => lineTarget(range.anchor))} /> : null}
    <CommentList {...target} fallbackFocus={(chip) => lineTarget(chip.line)} />
  </>;
}
