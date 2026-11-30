import { Info } from "lucide-react";
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type RefObject } from "react";
import { Button } from "../../../ui/controls";
import { PEEK_GUTTER, peekBox, peekPlacement } from "./commentPeekModel";

/** One review comment as the editor shows it: never anything but the chip's own words. */
export interface PeekComment {
  id: string;
  /** The first line the comment was made on; a range keeps this line. */
  line: number;
  text: string;
  stale: boolean;
  /** The first line of the excerpt the comment was made from, for a stale comment. */
  was: string;
}

/**
 * The peek card a commented line's gutter dot opens. It is not modal: the code keeps its place,
 * the card overlays the lines below (or above, when there is no room below), capped to the editor
 * body so it never leaves it, and the editor stays the page. Esc returns to the dot; Remove
 * returns to the text, as the list under the editor does.
 */
export function CommentPeek({
  line,
  lineTop,
  lineHeight,
  body,
  comments,
  onClose,
  onRemove,
}: {
  line: number;
  /** The line's top inside the editor body, after the text's scroll. */
  lineTop: number;
  lineHeight: number;
  body: RefObject<HTMLDivElement | null>;
  comments: readonly PeekComment[];
  /** Closes the card; true puts focus back on the dot that opened it. */
  onClose(returnFocus: boolean): void;
  onRemove(id: string): void;
}) {
  const card = useRef<HTMLDivElement>(null);
  const [size, setSize] = useState({ bodyWidth: 0, bodyHeight: Number.POSITIVE_INFINITY, cardHeight: 0 });
  const measure = useCallback(() => {
    const host = body.current;
    const element = card.current;
    if (!host || !element) return;
    const next = {
      bodyWidth: host.clientWidth,
      bodyHeight: host.clientHeight,
      cardHeight: element.getBoundingClientRect().height,
    };
    setSize((current) =>
      current.bodyWidth === next.bodyWidth && current.bodyHeight === next.bodyHeight && current.cardHeight === next.cardHeight
        ? current
        : next,
    );
  }, [body]);

  // The browser measures before paint; jsdom has no layout, so the pure functions are tested with numbers.
  useLayoutEffect(() => {
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const host = body.current;
    const element = card.current;
    if (!host || !element) return;
    const watch = new ResizeObserver(measure);
    watch.observe(host);
    watch.observe(element);
    return () => watch.disconnect();
  }, [body, measure]);

  useLayoutEffect(() => {
    card.current?.focus();
  }, [line]);

  // A click outside the card, including on the dialogs of another line, closes it. The dots keep
  // their own click so opening another line is one click, not a close and a reopen.
  useEffect(() => {
    const outside = (event: Event) => {
      const target = event.target;
      if (!(target instanceof Node)) return;
      if (card.current?.contains(target)) return;
      if (target instanceof Element && target.closest(".ed-dot")) return;
      onClose(false);
    };
    document.addEventListener("mousedown", outside, true);
    document.addEventListener("pointerdown", outside, true);
    document.addEventListener("click", outside, true);
    return () => {
      document.removeEventListener("mousedown", outside, true);
      document.removeEventListener("pointerdown", outside, true);
      document.removeEventListener("click", outside, true);
    };
  }, [onClose]);

  const onKeyDown = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      onClose(true);
      return;
    }
    if (event.key !== "Tab") return;
    // A small trap: the card holds the only actions on screen until it closes.
    const focusable = [...(card.current?.querySelectorAll<HTMLElement>("button:not(:disabled), [href], input:not(:disabled), select:not(:disabled), textarea:not(:disabled)") ?? [])];
    const first = focusable[0];
    const last = focusable.at(-1);
    if (!first || !last) {
      event.preventDefault();
      card.current?.focus();
      return;
    }
    const active = document.activeElement;
    if (event.shiftKey && (active === first || active === card.current)) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && active === last) {
      event.preventDefault();
      first.focus();
    }
  };

  const place = peekPlacement({ lineTop, lineHeight, cardHeight: size.cardHeight, bodyHeight: size.bodyHeight });
  const box = peekBox({ bodyWidth: size.bodyWidth, gutterWidth: PEEK_GUTTER });
  // A card taller than the body is capped to it and scrolls, so it fits after the cap is measured.
  const cap = place.maxHeight === undefined ? {} : { maxHeight: place.maxHeight, overflowY: "auto" as const };

  return (
    <div
      ref={card}
      className="ed-peek"
      role="dialog"
      aria-label={`Comment on line ${line}`}
      tabIndex={-1}
      style={{
        transform: `translateY(${place.top}px)`,
        ...(box.width > 0 ? { left: box.left, width: box.width } : {}),
        ...cap,
      }}
      onKeyDown={onKeyDown}
    >
      {comments.map((comment) => (
        <div key={comment.id} className="ed-peek-comment" data-stale={comment.stale || undefined}>
          <strong className="ed-peek-author">You</strong>
          <p className="ed-peek-text">{comment.text}</p>
          {comment.stale ? (
            <>
              <span className="ed-peek-stale">
                <Info size={12} aria-hidden />
                Out of date: the file was edited
              </span>
              <span className="ed-peek-was">Was: {comment.was}</span>
            </>
          ) : null}
          <Button small tone="quiet" onClick={() => onRemove(comment.id)}>
            Remove comment
          </Button>
        </div>
      ))}
    </div>
  );
}
