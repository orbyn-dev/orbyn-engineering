import { useCallback, useLayoutEffect, useRef, type RefObject } from "react";

/**
 * Scrolls the selected model option into view once when its row mounts into the listbox,
 * unless the user has already navigated with the keyboard, scrolled manually, or searched.
 */
export function useSelectedModelReveal(
  listRef: RefObject<HTMLDivElement | null>,
  listId: string,
  selectedIndex: number,
  searching: boolean,
  closing: boolean | undefined,
  onMeasure: () => void,
) {
  const revealed = useRef(false);
  const userNavigated = useRef(false);
  const userScrolled = useRef(false);
  const userSearched = useRef(false);

  const markNavigated = useCallback(() => { userNavigated.current = true; }, []);
  const markScrolled = useCallback(() => { userScrolled.current = true; }, []);
  const markSearched = useCallback(() => { userSearched.current = true; }, []);

  useLayoutEffect(() => {
    if (closing || revealed.current || selectedIndex < 0) return;
    if (userNavigated.current || userScrolled.current || userSearched.current || searching) return;
    const target = listRef.current?.querySelector<HTMLElement>(`[id="${listId}-${selectedIndex}"]`);
    if (!target || target.getAttribute("aria-selected") !== "true") return;
    revealed.current = true;
    target.scrollIntoView?.({ block: "nearest" });
    onMeasure();
  }, [closing, selectedIndex, listId, searching, listRef, onMeasure]);

  return { markNavigated, markScrolled, markSearched };
}
