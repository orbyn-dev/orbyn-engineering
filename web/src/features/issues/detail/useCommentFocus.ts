import { useLayoutEffect, useRef, useState } from "react";
import { isWide, useLayoutWidth, WIDE_FROM } from "../../../lib/useLayout";
import { useQueuePlace } from "../../../lib/useQueueReturn";

interface Selection {
  key: string;
  start: number;
  end: number;
  direction: HTMLTextAreaElement["selectionDirection"];
}

const commentPlace = (): { current: Selection | null } => ({ current: null });

/** Crossing the split-view breakpoint replaces the comment box, even on the same route. */
export function useCommentFocus(key: string, ready: boolean) {
  const ref = useRef<HTMLTextAreaElement>(null);
  const [continuing, setContinuing] = useState(false);
  const place = useQueuePlace(commentPlace);
  const wide = isWide(useLayoutWidth());
  useLayoutEffect(() => {
    const field = ref.current;
    const saved = place.current;
    // The old field saves its selection during unmount, after the replacement's first render.
    if (!field && saved?.key === key && !continuing) {
      setContinuing(true);
      return;
    }
    place.current = null;
    if (!field) return;
    const active = document.activeElement;
    // The shell moves otherwise stranded focus to the sidebar toggle when the sidebar folds.
    if (saved?.key === key && (active === document.body || active?.matches("[data-sidebar-toggle]"))) {
      field.focus();
      field.setSelectionRange(saved.start, saved.end, saved.direction);
    }
    if (ready && continuing && document.activeElement === field) field.scrollIntoView?.({ block: "nearest" });
    return () => {
      if (document.activeElement !== field || wide === (window.innerWidth >= WIDE_FROM)) return;
      place.current = { key, start: field.selectionStart, end: field.selectionEnd, direction: field.selectionDirection };
    };
  }, [key, place, wide, continuing, ready]);
  return { ref, continuing };
}
