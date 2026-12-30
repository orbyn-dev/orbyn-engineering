import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from "react";
import type { BoardStage } from "./liveBoardModel";

export const NARROW_BOARD_MAX_WIDTH = 767;
const NARROW_MEDIA_QUERY = `(max-width: ${NARROW_BOARD_MAX_WIDTH}px)`;

function readViewportNarrow(): boolean {
  if (typeof window === "undefined") return false;
  if (typeof window.matchMedia === "function") {
    return window.matchMedia(NARROW_MEDIA_QUERY).matches;
  }
  return window.innerWidth <= NARROW_BOARD_MAX_WIDTH;
}

/**
 * Tracks the Crew board's narrow layout breakpoints (`@container (max-width: 767px)`
 * and `@media (max-width: 767px)`). When the narrow stage-tabs bar hides as the
 * container or viewport widens past 767px, restores all stages (`"all"`) and moves
 * focus out of the hiding tabs bar onto a visible board control without stealing
 * focus from elsewhere.
 */
export function useNarrowBoardReset(shellRef: RefObject<HTMLDivElement | null>) {
  const [narrowStageFilter, setNarrowStageFilter] = useState<BoardStage | "all">("all");
  const [viewportNarrow, setViewportNarrow] = useState<boolean>(() => readViewportNarrow());
  const [containerNarrow, setContainerNarrow] = useState<boolean>(false);

  const isNarrow = viewportNarrow || containerNarrow;
  const wasNarrowRef = useRef(isNarrow);
  const focusInsideNarrowRef = useRef(false);

  useLayoutEffect(() => {
    if (typeof window === "undefined") return;
    const syncViewport = () => {
      setViewportNarrow(readViewportNarrow());
    };
    syncViewport();
    const mql = typeof window.matchMedia === "function" ? window.matchMedia(NARROW_MEDIA_QUERY) : null;
    mql?.addEventListener?.("change", syncViewport);
    window.addEventListener("resize", syncViewport);
    return () => {
      mql?.removeEventListener?.("change", syncViewport);
      window.removeEventListener("resize", syncViewport);
    };
  }, []);

  useLayoutEffect(() => {
    const shell = shellRef.current;
    if (!shell) return;
    if (shell.clientWidth > 0) {
      setContainerNarrow(shell.clientWidth <= NARROW_BOARD_MAX_WIDTH);
    }
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver((entries) => {
      const entry = entries.find((item) => item.target === shell) ?? entries[0];
      const width = entry?.contentBoxSize?.[0]?.inlineSize ?? entry?.contentRect?.width ?? shell.clientWidth;
      if (width > 0) {
        setContainerNarrow(width <= NARROW_BOARD_MAX_WIDTH);
      }
    });
    observer.observe(shell);
    return () => observer.disconnect();
  }, [shellRef]);

  useEffect(() => {
    if (typeof document === "undefined") return;
    const onFocusIn = (event: FocusEvent) => {
      const narrowBar = shellRef.current?.querySelector(".lcb-narrow-stages") ?? null;
      const target = event.target instanceof Node ? event.target : null;
      focusInsideNarrowRef.current = Boolean(narrowBar && target && narrowBar.contains(target));
    };
    const onMouseDown = (event: MouseEvent) => {
      const narrowBar = shellRef.current?.querySelector(".lcb-narrow-stages") ?? null;
      const target = event.target instanceof Node ? event.target : null;
      if (!narrowBar || !target || !narrowBar.contains(target)) {
        focusInsideNarrowRef.current = false;
      }
    };
    document.addEventListener("focusin", onFocusIn);
    document.addEventListener("mousedown", onMouseDown);
    return () => {
      document.removeEventListener("focusin", onFocusIn);
      document.removeEventListener("mousedown", onMouseDown);
    };
  }, [shellRef]);

  useLayoutEffect(() => {
    const wasNarrow = wasNarrowRef.current;
    wasNarrowRef.current = isNarrow;
    if (!wasNarrow || isNarrow) return;

    setNarrowStageFilter((prev) => (prev === "all" ? prev : "all"));

    const shell = shellRef.current;
    const narrowBar = shell?.querySelector(".lcb-narrow-stages") ?? null;
    const active = typeof document !== "undefined" ? document.activeElement : null;
    const activeInNarrowBar = Boolean(narrowBar && active && narrowBar.contains(active));
    const droppedFromNarrowBar = focusInsideNarrowRef.current && (active === null || active === document.body);
    if (activeInNarrowBar || droppedFromNarrowBar) {
      focusInsideNarrowRef.current = false;
      const fallbackTarget = shell?.querySelector<HTMLButtonElement>('[data-lead-chat-toggle="true"]') ?? null;
      fallbackTarget?.focus({ preventScroll: true });
    }
  }, [isNarrow, shellRef]);

  return [narrowStageFilter, setNarrowStageFilter] as const;
}
