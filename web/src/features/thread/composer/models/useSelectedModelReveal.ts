import { useCallback, useEffect, useLayoutEffect, useRef, type RefObject } from "react";

/**
 * Scrolls the selected model option into view when its row mounts or shifts index
 * (for example, when an earlier provider arrives above it), unless the user has
 * already navigated with the keyboard, scrolled manually, or started a search.
 */
export function useSelectedModelReveal(
  listRef: RefObject<HTMLDivElement | null>,
  listId: string,
  selectedIndex: number,
  searching: boolean,
  closing: boolean | undefined,
  onMeasure: () => void,
) {
  const lastRevealedIndex = useRef<number | null>(null);
  const userNavigated = useRef(false);
  const userScrolled = useRef(false);
  const userSearched = useRef(false);
  const programmaticScroll = useRef(false);
  const clearHandle = useRef<number | null>(null);

  const cancelClear = useCallback(() => {
    if (clearHandle.current === null) return;
    if (typeof cancelAnimationFrame === "function") cancelAnimationFrame(clearHandle.current);
    else clearTimeout(clearHandle.current);
    clearHandle.current = null;
  }, []);

  useEffect(() => cancelClear, [cancelClear]);

  const markNavigated = useCallback(() => { userNavigated.current = true; }, []);
  const markScrolled = useCallback(() => {
    if (programmaticScroll.current) {
      programmaticScroll.current = false;
      cancelClear();
      return;
    }
    userScrolled.current = true;
  }, [cancelClear]);
  const markSearched = useCallback(() => { userSearched.current = true; }, []);

  useLayoutEffect(() => {
    if (closing || selectedIndex < 0 || lastRevealedIndex.current === selectedIndex) return;
    if (userNavigated.current || userScrolled.current || userSearched.current || searching) return;
    const listEl = listRef.current;
    const target = listEl?.querySelector<HTMLElement>(`[id="${listId}-${selectedIndex}"]`);
    if (!target || target.getAttribute("aria-selected") !== "true") return;
    lastRevealedIndex.current = selectedIndex;
    const beforeTop = listEl?.scrollTop ?? 0;
    cancelClear();
    programmaticScroll.current = true;
    target.scrollIntoView?.({ block: "nearest" });
    const afterTop = listEl?.scrollTop ?? 0;
    if (!programmaticScroll.current || afterTop === beforeTop) {
      programmaticScroll.current = false;
    } else if (typeof requestAnimationFrame === "function") {
      clearHandle.current = requestAnimationFrame(() => {
        clearHandle.current = requestAnimationFrame(() => {
          programmaticScroll.current = false;
          clearHandle.current = null;
        });
      });
    } else {
      clearHandle.current = window.setTimeout(() => {
        programmaticScroll.current = false;
        clearHandle.current = null;
      }, 0);
    }
    onMeasure();
  }, [closing, selectedIndex, listId, searching, listRef, onMeasure, cancelClear]);

  return { markNavigated, markScrolled, markSearched };
}
