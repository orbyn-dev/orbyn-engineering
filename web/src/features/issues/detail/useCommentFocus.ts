import { useEffect, useLayoutEffect, useRef } from "react";
import { isWide, useLayoutWidth, WIDE_FROM } from "../../../lib/useLayout";
import { useQueuePlace } from "../../../lib/useQueueReturn";

interface Selection {
  key: string;
  start: number;
  end: number;
  direction: HTMLTextAreaElement["selectionDirection"];
}

const commentPlace = (): { current: Selection | null } => ({ current: null });

/** The replacement detail may still be loading when the user moves on. */
export function useCancelCommentFocus() {
  const place = useQueuePlace(commentPlace);
  useEffect(() => {
    const cancel = () => { place.current = null; };
    window.addEventListener("pointerdown", cancel, true);
    window.addEventListener("keydown", cancel, true);
    window.addEventListener("hashchange", cancel);
    return () => {
      cancel();
      window.removeEventListener("pointerdown", cancel, true);
      window.removeEventListener("keydown", cancel, true);
      window.removeEventListener("hashchange", cancel);
    };
  }, [place]);
}

/** Crossing the split-view breakpoint replaces the comment box, even on the same route. */
export function useCommentFocus(key: string) {
  const ref = useRef<HTMLTextAreaElement>(null);
  const place = useQueuePlace(commentPlace);
  const wide = isWide(useLayoutWidth());
  useLayoutEffect(() => {
    const field = ref.current;
    const saved = place.current;
    place.current = null;
    if (!field) return;
    const active = document.activeElement;
    // The shell moves otherwise stranded focus to the sidebar toggle when the sidebar folds.
    if (saved?.key === key && (active === document.body || active?.matches("[data-sidebar-toggle]"))) {
      field.focus();
      field.setSelectionRange(saved.start, saved.end, saved.direction);
    }
    return () => {
      if (document.activeElement !== field || wide === (window.innerWidth >= WIDE_FROM)) return;
      place.current = { key, start: field.selectionStart, end: field.selectionEnd, direction: field.selectionDirection };
    };
  }, [key, place, wide]);
  return ref;
}
