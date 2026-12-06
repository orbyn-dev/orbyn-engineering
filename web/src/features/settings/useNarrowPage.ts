import { useCallback, useState, type RefCallback } from "react";

/** The Settings shell and breadcrumb swap together below 600 px, matching `@media (max-width: 599px)` and `layout-phone`. */
const NARROW = 600;

/** Whether the element is narrower than that. Unmeasured (no layout) reads as wide. */
export function useNarrowPage(): [RefCallback<HTMLElement>, boolean] {
  const [narrow, setNarrow] = useState(false);
  const ref = useCallback<RefCallback<HTMLElement>>((element) => {
    if (!element || typeof ResizeObserver === "undefined") return;
    const watch = new ResizeObserver(([entry]) => {
      const width = entry?.contentRect.width ?? 0;
      if (width > 0) setNarrow(width < NARROW);
    });
    watch.observe(element);
    return () => watch.disconnect();
  }, []);
  return [ref, narrow];
}
