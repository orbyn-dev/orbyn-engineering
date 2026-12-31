import { useCallback, useLayoutEffect, useRef, useState, type RefCallback } from "react";
import { SETTINGS_WIDE_FROM, useSettingsWide } from "../../lib/useLayout";

/** The Settings shell and breadcrumb swap together below 768 local (zoom-scaled) CSS px. */
const NARROW = SETTINGS_WIDE_FROM;

/**
 * Whether `.settings-page` is narrower than the desktop rail breakpoint.
 * Uses the measured element width (which reflects root CSS `zoom`) and falls back
 * to `useSettingsWide()` when layout has not measured a width yet.
 */
export function useNarrowPage(): [RefCallback<HTMLElement>, boolean] {
  const settingsWide = useSettingsWide();
  const [measuredNarrow, setMeasuredNarrow] = useState<boolean | null>(null);
  const elementRef = useRef<HTMLElement | null>(null);
  const prevWide = useRef(settingsWide);

  useLayoutEffect(() => {
    if (prevWide.current === settingsWide) return;
    prevWide.current = settingsWide;
    const el = elementRef.current;
    if (!el || typeof ResizeObserver === "undefined") {
      setMeasuredNarrow(null);
      return;
    }
    setMeasuredNarrow(el.clientWidth > 0 ? el.clientWidth < NARROW : null);
  }, [settingsWide]);

  const ref = useCallback<RefCallback<HTMLElement>>((element) => {
    elementRef.current = element;
    if (!element || typeof ResizeObserver === "undefined") {
      setMeasuredNarrow(null);
      return;
    }
    setMeasuredNarrow(element.clientWidth > 0 ? element.clientWidth < NARROW : null);
    const watch = new ResizeObserver(([entry]) => {
      const width = entry?.contentRect.width ?? 0;
      if (width > 0) setMeasuredNarrow(width < NARROW);
    });
    watch.observe(element);
    return () => watch.disconnect();
  }, []);

  return [ref, measuredNarrow ?? !settingsWide];
}
